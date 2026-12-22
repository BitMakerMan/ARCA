use super::canonical::{canonical_layout, normalize_path};
use super::pieces::{hash_files, piece_count, piece_size_for};
use super::{MetainfoError, Result};
use crate::archive::{FileEntry, Lock};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const PROTOCOL_V1: &str = "v1";
const READ_BUFFER: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metainfo {
    pub piece_size: u32,
    pub pieces: Vec<String>,
    pub protocol: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetainfoStatus {
    Missing,
    Partial,
    Complete(Metainfo),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EnsureOptions {
    pub reverify: bool,
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnsureOutcome {
    Reused,
    Derived,
    Conflict { stored: Metainfo, derived: Metainfo },
}

pub fn lock_status(lock: &Lock) -> Result<MetainfoStatus> {
    if let Some(protocol) = lock.piece_protocol.as_deref() {
        if protocol != PROTOCOL_V1 {
            return Err(MetainfoError::UnsupportedProtocol(protocol.to_string()));
        }
    }
    match (&lock.piece_protocol, lock.piece_size, &lock.pieces) {
        (Some(_), Some(piece_size), Some(pieces)) => {
            if piece_size == 0 {
                return Err(MetainfoError::InvalidMetainfo(
                    "piece size is zero".to_string(),
                ));
            }
            let total = total_bytes(&lock.files)?;
            let expected = piece_count(total, piece_size);
            if pieces.len() as u64 != expected {
                return Err(MetainfoError::InvalidMetainfo(format!(
                    "piece count {} does not match expected {expected}",
                    pieces.len()
                )));
            }
            for root in pieces {
                if !is_lower_hex_root(root) {
                    return Err(MetainfoError::InvalidPieceRoot(root.clone()));
                }
            }
            Ok(MetainfoStatus::Complete(Metainfo {
                piece_size,
                pieces: pieces.clone(),
                protocol: PROTOCOL_V1.to_string(),
            }))
        }
        (None, None, None) => Ok(MetainfoStatus::Missing),
        _ => Ok(MetainfoStatus::Partial),
    }
}

pub fn derive_metainfo(root: &Path, lock: &Lock) -> Result<Metainfo> {
    let item_root = item_root(root, lock)?;
    verify_file_entries(&item_root, &lock.files)?;
    let layout = canonical_layout(&lock.files)?;
    // Re-verification must hash with the piece size recorded in the lock, not
    // with the heuristic default, or a torrent created with a different size
    // would be reported as a conflict.
    let piece_size = match (lock.pieces.as_ref(), lock.piece_size) {
        (Some(_), Some(size)) if size > 0 => size,
        _ => piece_size_for(layout.total_bytes)?,
    };
    let pieces = hash_files(&item_root, &layout.files, piece_size)?;
    Ok(Metainfo {
        piece_size,
        pieces,
        protocol: PROTOCOL_V1.to_string(),
    })
}

pub fn verify_files(root: &Path, lock: &Lock) -> Result<()> {
    let item_root = item_root(root, lock)?;
    verify_file_entries(&item_root, &lock.files)
}

pub fn verify_pieces(root: &Path, lock: &Lock) -> Result<()> {
    let metainfo = complete_metainfo(lock)?;
    let item_root = item_root(root, lock)?;
    verify_piece_roots(&item_root, lock, &metainfo)
}

pub fn verify_item(root: &Path, lock: &Lock) -> Result<Metainfo> {
    let metainfo = complete_metainfo(lock)?;
    let item_root = item_root(root, lock)?;
    verify_file_entries(&item_root, &lock.files)?;
    verify_piece_roots(&item_root, lock, &metainfo)?;
    Ok(metainfo)
}

pub fn ensure_metainfo(
    root: &Path,
    lock: &mut Lock,
    options: &EnsureOptions,
) -> Result<EnsureOutcome> {
    match lock_status(lock)? {
        MetainfoStatus::Complete(_) if !options.reverify => Ok(EnsureOutcome::Reused),
        MetainfoStatus::Complete(stored) => {
            let derived = derive_metainfo(root, lock)?;
            if derived == stored {
                return Ok(EnsureOutcome::Reused);
            }
            if options.force {
                persist(root, lock, &derived)?;
                Ok(EnsureOutcome::Derived)
            } else {
                Ok(EnsureOutcome::Conflict { stored, derived })
            }
        }
        MetainfoStatus::Missing | MetainfoStatus::Partial => {
            let derived = derive_metainfo(root, lock)?;
            persist(root, lock, &derived)?;
            Ok(EnsureOutcome::Derived)
        }
    }
}

fn persist(root: &Path, lock: &mut Lock, metainfo: &Metainfo) -> Result<()> {
    let mut updated = lock.clone();
    updated.piece_size = Some(metainfo.piece_size);
    updated.pieces = Some(metainfo.pieces.clone());
    updated.piece_protocol = Some(metainfo.protocol.clone());
    updated
        .write_lock_only(root)
        .map_err(|error| MetainfoError::LockWrite(error.to_string()))?;
    *lock = updated;
    Ok(())
}

fn complete_metainfo(lock: &Lock) -> Result<Metainfo> {
    match lock_status(lock)? {
        MetainfoStatus::Complete(metainfo) => Ok(metainfo),
        MetainfoStatus::Missing | MetainfoStatus::Partial => Err(MetainfoError::MissingMetainfo),
    }
}

fn verify_piece_roots(item_root: &Path, lock: &Lock, metainfo: &Metainfo) -> Result<()> {
    let layout = canonical_layout(&lock.files)?;
    let computed = hash_files(item_root, &layout.files, metainfo.piece_size)?;
    compare_roots(&metainfo.pieces, &computed)
}

fn compare_roots(stored: &[String], computed: &[String]) -> Result<()> {
    if stored.len() != computed.len() {
        return Err(MetainfoError::PieceCountMismatch {
            stored: stored.len(),
            computed: computed.len(),
        });
    }
    for (index, (expected, actual)) in stored.iter().zip(computed).enumerate() {
        if !expected.eq_ignore_ascii_case(actual) {
            return Err(MetainfoError::PieceMismatch {
                index,
                expected: expected.clone(),
                actual: actual.clone(),
            });
        }
    }
    Ok(())
}

fn item_root(root: &Path, lock: &Lock) -> Result<PathBuf> {
    let raw = lock.target.replace('\\', "/");
    let relative = Path::new(&raw);
    if !crate::archive::safe_relative(relative) {
        return Err(MetainfoError::UnsafeTarget(lock.target.clone()));
    }
    Ok(root.join(relative))
}

fn verify_file_entries(item_root: &Path, entries: &[FileEntry]) -> Result<()> {
    for entry in entries {
        let expected = entry.sha256.trim();
        if expected.is_empty() {
            return Err(MetainfoError::MissingSha256(entry.path.clone()));
        }
        let normalized = normalize_path(&entry.path)?;
        let path = item_root.join(&normalized);
        let mut handle = File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; READ_BUFFER];
        let mut actual = 0u64;
        loop {
            let read = handle.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            actual += read as u64;
            hasher.update(&buffer[..read]);
        }
        if actual != entry.size {
            return Err(MetainfoError::SizeMismatch {
                path: entry.path.clone(),
                declared: entry.size,
                actual,
            });
        }
        let actual = format!("{:x}", hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(MetainfoError::Sha256Mismatch {
                path: entry.path.clone(),
                expected: expected.to_ascii_lowercase(),
                actual,
            });
        }
    }
    Ok(())
}

fn total_bytes(entries: &[FileEntry]) -> Result<u64> {
    entries.iter().try_fold(0u64, |total, entry| {
        total
            .checked_add(entry.size)
            .ok_or(MetainfoError::SizeOverflow)
    })
}

fn is_lower_hex_root(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Manifest;
    use serde_json::json;
    use sha2::{Digest as _, Sha256};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-persist-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_file(root: &Path, path: &str, bytes: &[u8]) {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(target, bytes).unwrap();
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn entry(path: &str, bytes: &[u8]) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        }
    }

    fn demo_lock(id: &str, target: &str, files: Vec<FileEntry>) -> Lock {
        Lock {
            id: id.to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: target.to_string(),
            total_bytes: files.iter().map(|file| file.size).sum(),
            files,
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        }
    }

    fn lock_path(root: &Path, id: &str) -> PathBuf {
        root.join("00_meta")
            .join("locks")
            .join(format!("{id}.json"))
    }

    #[test]
    fn legacy_lock_without_metainfo_loads_and_manifest_is_untouched() {
        let root = temp_root("legacy");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut manifest = Manifest::empty(&root, "Test");
        manifest.save(&root).unwrap();
        let manifest_before = fs::read(root.join("manifest.json")).unwrap();
        let lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        lock.write_lock_only(&root).unwrap();

        let loaded = Lock::load(&root, "demo").unwrap().unwrap();
        assert!(loaded.piece_size.is_none());
        assert!(loaded.pieces.is_none());
        assert!(loaded.piece_protocol.is_none());
        assert_eq!(lock_status(&loaded).unwrap(), MetainfoStatus::Missing);
        assert_eq!(
            fs::read(root.join("manifest.json")).unwrap(),
            manifest_before
        );
    }

    #[test]
    fn derive_populates_fields_and_reloads() {
        let root = temp_root("derive");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        let derived = derive_metainfo(&root, &lock).unwrap();
        assert_eq!(derived.piece_size, 262_144);
        assert_eq!(derived.pieces, ["a9993e364706816aba3e25717850c26c9cd0d89d"]);
        assert_eq!(derived.protocol, "v1");

        let outcome = ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        assert_eq!(outcome, EnsureOutcome::Derived);
        assert_eq!(lock.piece_size, Some(262_144));
        assert_eq!(lock.piece_protocol.as_deref(), Some(PROTOCOL_V1));

        let loaded = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(loaded.piece_size, Some(262_144));
        assert_eq!(loaded.pieces.as_deref(), Some(&derived.pieces[..]));
        assert_eq!(loaded.piece_protocol.as_deref(), Some(PROTOCOL_V1));
        assert_eq!(
            lock_status(&loaded).unwrap(),
            MetainfoStatus::Complete(derived)
        );
    }

    #[test]
    fn second_ensure_is_reused_without_rewriting_lock_or_provenance() {
        let root = temp_root("idempotent");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        let path = lock_path(&root, "demo");
        let bytes_before = fs::read(&path).unwrap();
        fs::write(root.join("00_meta/provenance.jsonl"), b"seed\n").unwrap();

        let outcome = ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        assert_eq!(outcome, EnsureOutcome::Reused);
        assert_eq!(fs::read(&path).unwrap(), bytes_before);
        assert_eq!(
            fs::read(root.join("00_meta/provenance.jsonl")).unwrap(),
            b"seed\n"
        );
    }

    #[test]
    fn verify_on_unchanged_data_is_reused() {
        let root = temp_root("reverify");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        let bytes_before = fs::read(lock_path(&root, "demo")).unwrap();

        let outcome = ensure_metainfo(
            &root,
            &mut lock,
            &EnsureOptions {
                reverify: true,
                force: false,
            },
        )
        .unwrap();
        assert_eq!(outcome, EnsureOutcome::Reused);
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), bytes_before);
    }

    #[test]
    fn reverify_uses_the_stored_piece_size() {
        let root = temp_root("stored-piece-size");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        lock.piece_size = Some(2);
        lock.pieces = Some(vec![
            format!("{:x}", sha1::Sha1::digest(b"ab")),
            format!("{:x}", sha1::Sha1::digest(b"c")),
        ]);
        lock.piece_protocol = Some(PROTOCOL_V1.to_string());

        let derived = derive_metainfo(&root, &lock).unwrap();
        assert_eq!(derived.piece_size, 2);
        assert_eq!(
            Some(derived.pieces.clone()),
            lock.pieces,
            "reverification must hash with the stored piece size"
        );

        let outcome = ensure_metainfo(
            &root,
            &mut lock,
            &EnsureOptions {
                reverify: true,
                force: false,
            },
        )
        .unwrap();
        assert_eq!(outcome, EnsureOutcome::Reused);
    }

    #[test]
    fn tampered_file_fails_and_leaves_lock_unchanged() {
        let root = temp_root("tampered");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        let bytes_before = fs::read(lock_path(&root, "demo")).unwrap();
        write_file(&root, "01_modelli/demo/a.txt", b"abd");

        let result = ensure_metainfo(
            &root,
            &mut lock,
            &EnsureOptions {
                reverify: true,
                force: false,
            },
        );
        assert!(matches!(result, Err(MetainfoError::Sha256Mismatch { .. })));
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), bytes_before);
        assert_eq!(
            lock.pieces.as_ref().unwrap(),
            &vec!["a9993e364706816aba3e25717850c26c9cd0d89d".to_string()]
        );
    }

    #[test]
    fn changed_bytes_with_stored_metainfo_conflict_then_force_overwrites() {
        let root = temp_root("conflict");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        let stored_pieces = lock.pieces.clone().unwrap();
        let bytes_before = fs::read(lock_path(&root, "demo")).unwrap();

        write_file(&root, "01_modelli/demo/a.txt", b"abd");
        lock.files[0] = entry("a.txt", b"abd");

        let outcome = ensure_metainfo(
            &root,
            &mut lock,
            &EnsureOptions {
                reverify: true,
                force: false,
            },
        )
        .unwrap();
        let EnsureOutcome::Conflict { stored, derived } = outcome else {
            panic!("expected conflict, got {outcome:?}");
        };
        assert_eq!(stored.pieces, stored_pieces);
        assert_ne!(derived.pieces, stored.pieces);
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), bytes_before);
        assert_eq!(lock.pieces.as_ref().unwrap(), &stored_pieces);

        let outcome = ensure_metainfo(
            &root,
            &mut lock,
            &EnsureOptions {
                reverify: true,
                force: true,
            },
        )
        .unwrap();
        assert_eq!(outcome, EnsureOutcome::Derived);
        let loaded = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(loaded.pieces.as_deref(), Some(&derived.pieces[..]));
        assert_ne!(loaded.pieces.as_ref().unwrap(), &stored_pieces);
    }

    #[test]
    fn partial_metainfo_is_treated_as_missing_and_repopulated() {
        let root = temp_root("partial");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        lock.piece_size = Some(1_234);
        assert_eq!(lock_status(&lock).unwrap(), MetainfoStatus::Partial);

        let outcome = ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        assert_eq!(outcome, EnsureOutcome::Derived);
        assert_eq!(
            lock_status(&lock).unwrap(),
            MetainfoStatus::Complete(Metainfo {
                piece_size: 262_144,
                pieces: vec!["a9993e364706816aba3e25717850c26c9cd0d89d".to_string()],
                protocol: PROTOCOL_V1.to_string(),
            })
        );
        let loaded = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(loaded.piece_size, Some(262_144));
        assert_eq!(loaded.piece_protocol.as_deref(), Some(PROTOCOL_V1));
    }

    #[test]
    fn missing_sha256_and_zero_byte_item_are_errors() {
        let root = temp_root("strict");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut no_sha = demo_lock(
            "demo",
            "01_modelli/demo",
            vec![FileEntry {
                path: "a.txt".to_string(),
                size: 3,
                sha256: String::new(),
            }],
        );
        assert!(matches!(
            derive_metainfo(&root, &no_sha),
            Err(MetainfoError::MissingSha256(_))
        ));
        assert!(matches!(
            ensure_metainfo(&root, &mut no_sha, &EnsureOptions::default()),
            Err(MetainfoError::MissingSha256(_))
        ));

        let empty = temp_root("zero");
        write_file(&empty, "01_modelli/demo/empty.bin", b"");
        let empty_lock = demo_lock("empty", "01_modelli/demo", vec![entry("empty.bin", b"")]);
        assert!(matches!(
            derive_metainfo(&empty, &empty_lock),
            Err(MetainfoError::EmptyItem)
        ));
    }

    #[test]
    fn narrow_writer_has_no_checksum_selection_or_provenance_side_effects() {
        let root = temp_root("narrow");
        let lock = Lock {
            selection: Some(json!({"pattern": "*"})),
            ..demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")])
        };
        lock.write_lock_only(&root).unwrap();
        assert!(lock_path(&root, "demo").exists());
        assert!(!root.join("00_meta/provenance.jsonl").exists());
        assert!(!root.join("00_meta/checksums/demo.sha256").exists());
        assert!(!root.join("00_meta/selections/demo.txt").exists());
    }

    #[test]
    fn unsupported_protocol_is_refused() {
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![]);
        lock.piece_protocol = Some("v2".to_string());
        assert!(matches!(
            lock_status(&lock),
            Err(MetainfoError::UnsupportedProtocol(_))
        ));
    }

    #[test]
    fn blocked_write_surfaces_error_and_leaves_lock_intact() {
        let root = temp_root("blocked");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        let path = lock_path(&root, "demo");
        let bytes_before = fs::read(&path).unwrap();

        let mut tampered = Lock::load(&root, "demo").unwrap().unwrap();
        tampered.pieces.as_mut().unwrap()[0] = "0".repeat(40);
        fs::create_dir_all(path.with_extension("tmp")).unwrap();

        let result = ensure_metainfo(
            &root,
            &mut tampered,
            &EnsureOptions {
                reverify: true,
                force: true,
            },
        );
        assert!(matches!(result, Err(MetainfoError::LockWrite(_))));
        assert_eq!(fs::read(&path).unwrap(), bytes_before);
        assert_eq!(tampered.pieces.as_ref().unwrap()[0], "0".repeat(40));
    }

    #[test]
    fn verify_item_detects_file_tampering() {
        let root = temp_root("verify-file-tamper");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        write_file(&root, "01_modelli/demo/a.txt", b"abd");

        assert!(matches!(
            verify_item(&root, &lock),
            Err(MetainfoError::Sha256Mismatch { .. })
        ));
        assert!(matches!(
            verify_files(&root, &lock),
            Err(MetainfoError::Sha256Mismatch { .. })
        ));

        fs::remove_file(root.join("01_modelli/demo/a.txt")).unwrap();
        assert!(matches!(
            verify_item(&root, &lock),
            Err(MetainfoError::Io(_))
        ));
    }

    #[test]
    fn verify_pieces_detects_root_tampering() {
        let root = temp_root("verify-piece-tamper");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        verify_pieces(&root, &lock).unwrap();
        verify_item(&root, &lock).unwrap();

        let mut tampered = lock.clone();
        tampered.pieces.as_mut().unwrap()[0] = "0".repeat(40);
        assert!(matches!(
            verify_pieces(&root, &tampered),
            Err(MetainfoError::PieceMismatch { index: 0, .. })
        ));
        assert!(matches!(
            verify_item(&root, &tampered),
            Err(MetainfoError::PieceMismatch { index: 0, .. })
        ));
    }

    #[test]
    fn verify_item_requires_complete_metainfo() {
        let root = temp_root("verify-missing");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        assert!(matches!(
            verify_item(&root, &lock),
            Err(MetainfoError::MissingMetainfo)
        ));
        assert!(matches!(
            verify_pieces(&root, &lock),
            Err(MetainfoError::MissingMetainfo)
        ));

        lock.piece_size = Some(262_144);
        assert!(matches!(
            verify_item(&root, &lock),
            Err(MetainfoError::MissingMetainfo)
        ));

        lock.piece_protocol = Some("v2".to_string());
        lock.pieces = Some(vec!["0".repeat(40)]);
        assert!(matches!(
            verify_item(&root, &lock),
            Err(MetainfoError::UnsupportedProtocol(_))
        ));
    }

    #[test]
    fn verify_item_is_read_only() {
        let root = temp_root("verify-readonly");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        ensure_metainfo(&root, &mut lock, &EnsureOptions::default()).unwrap();
        let path = lock_path(&root, "demo");
        let lock_bytes = fs::read(&path).unwrap();
        let provenance = root.join("00_meta/provenance.jsonl");
        fs::write(&provenance, b"seed\n").unwrap();
        let pieces_before = lock.pieces.clone();

        let metainfo = verify_item(&root, &lock).unwrap();
        assert_eq!(metainfo.pieces, lock.pieces.clone().unwrap());
        assert_eq!(fs::read(&path).unwrap(), lock_bytes);
        assert_eq!(fs::read(&provenance).unwrap(), b"seed\n");
        assert_eq!(lock.pieces, pieces_before);
        assert_eq!(lock.piece_protocol.as_deref(), Some(PROTOCOL_V1));
    }
}
