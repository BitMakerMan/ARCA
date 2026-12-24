use crate::archive::{safe_relative, FileEntry, Lock};
use crate::metainfo::canonical::{canonical_layout, normalize_path};
use crate::trust::content_root::{
    from_entries, normalize_entry_sha256, validate_normalized_path, ContentRoot,
};
use crate::trust::TrustError;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const READ_BUFFER_BYTES: usize = 64 * 1024;

pub fn resolve_item_root(archive_root: &Path, target: &str) -> Result<PathBuf, TrustError> {
    let raw = target.replace('\\', "/");
    let relative = Path::new(&raw);
    if !safe_relative(relative) {
        return Err(TrustError::UnsafeTarget(target.to_string()));
    }
    Ok(archive_root.join(relative))
}

fn hash_file_streaming_inner<F: FnMut(usize)>(
    path: &Path,
    mut on_chunk: F,
) -> Result<(u64, String), TrustError> {
    let mut handle = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; READ_BUFFER_BYTES];
    let mut total = 0u64;
    loop {
        let read = handle.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        on_chunk(read);
        total = total
            .checked_add(read as u64)
            .ok_or_else(|| TrustError::InvalidContentRoot("file size overflow".to_string()))?;
        hasher.update(&buffer[..read]);
    }
    Ok((total, hex::encode(hasher.finalize())))
}

pub fn hash_file_streaming(path: &Path) -> Result<(u64, String), TrustError> {
    hash_file_streaming_inner(path, |_| {})
}

pub fn verify_item_files(
    item_root: &Path,
    entries: &[FileEntry],
) -> Result<ContentRoot, TrustError> {
    let layout = canonical_layout(entries)?;
    let mut hashes = BTreeMap::new();
    for entry in entries {
        let normalized = normalize_path(&entry.path)?;
        validate_normalized_path(&normalized, &entry.path)?;
        let expected = normalize_entry_sha256(&entry.sha256, &entry.path)?;
        hashes.insert(normalized, expected);
    }

    let mut observed = Vec::with_capacity(layout.files.len());
    for file in &layout.files {
        let expected = hashes.get(&file.path).ok_or_else(|| {
            TrustError::InvalidContentRoot("canonical layout and entry list disagree".to_string())
        })?;
        let path = item_root.join(&file.path);
        let (actual_size, actual_sha256) = hash_file_streaming(&path)?;
        if actual_size != file.size {
            return Err(TrustError::SizeMismatch {
                path: file.path.clone(),
                declared: file.size,
                actual: actual_size,
            });
        }
        if actual_sha256 != *expected {
            return Err(TrustError::Sha256Mismatch {
                path: file.path.clone(),
                expected: expected.clone(),
                actual: actual_sha256,
            });
        }
        observed.push(FileEntry {
            path: file.path.clone(),
            size: actual_size,
            sha256: actual_sha256,
        });
    }
    from_entries(&observed)
}

pub fn verify_item_content_root(
    archive_root: &Path,
    lock: &Lock,
) -> Result<ContentRoot, TrustError> {
    let item_root = resolve_item_root(archive_root, &lock.target)?;
    verify_item_files(&item_root, &lock.files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{FileEntry, Lock};
    use crate::trust::content_root::from_entries;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "arca-trust-verify-test-{}-{name}-{id}",
            std::process::id()
        ));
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

    fn demo_lock(entries: Vec<FileEntry>) -> Lock {
        Lock {
            id: "demo".to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/demo".to_string(),
            total_bytes: entries.iter().map(|entry| entry.size).sum(),
            files: entries,
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        }
    }

    #[test]
    fn streaming_helper_matches_entry_derived_root_and_bounds_buffer() {
        assert_eq!(READ_BUFFER_BYTES, 64 * 1024);
        let root = temp_root("stream");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        write_file(&root, "01_modelli/demo/dir/b.bin", b"hello");
        let entries = vec![entry("a.txt", b"abc"), entry("dir/b.bin", b"hello")];
        let lock = demo_lock(entries.clone());
        let expected = from_entries(&entries).unwrap();
        assert_eq!(verify_item_content_root(&root, &lock).unwrap(), expected);
        assert_eq!(
            verify_item_files(&root.join("01_modelli/demo"), &entries).unwrap(),
            expected
        );
    }

    #[test]
    fn streaming_helper_detects_tampered_bytes_size_and_missing_files() {
        let root = temp_root("tamper");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let entries = vec![entry("a.txt", b"abc")];
        let lock = demo_lock(entries);

        write_file(&root, "01_modelli/demo/a.txt", b"abd");
        assert!(matches!(
            verify_item_content_root(&root, &lock),
            Err(TrustError::Sha256Mismatch { .. })
        ));

        write_file(&root, "01_modelli/demo/a.txt", b"abcd");
        assert!(matches!(
            verify_item_content_root(&root, &lock),
            Err(TrustError::SizeMismatch { .. })
        ));

        fs::remove_file(root.join("01_modelli/demo/a.txt")).unwrap();
        assert!(matches!(
            verify_item_content_root(&root, &lock),
            Err(TrustError::Io(_))
        ));
    }

    #[test]
    fn large_file_streaming_verification_is_bounded_to_64k_chunks() {
        assert_eq!(READ_BUFFER_BYTES, 64 * 1024);
        let root = temp_root("large-stream");
        let size: usize = 3 * 1024 * 1024 + 17;
        let bytes: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
        write_file(&root, "01_modelli/demo/big.bin", &bytes);
        let entries = vec![entry("big.bin", &bytes)];
        let lock = demo_lock(entries.clone());
        let expected = from_entries(&entries).unwrap();

        let path = root.join("01_modelli/demo/big.bin");
        let mut chunks = 0usize;
        let mut max_chunk = 0usize;
        let mut total = 0u64;
        let (observed_size, observed_sha) = hash_file_streaming_inner(&path, |read| {
            chunks += 1;
            max_chunk = max_chunk.max(read);
            total += read as u64;
        })
        .unwrap();
        assert_eq!(observed_size, size as u64);
        assert_eq!(total, size as u64);
        assert!(max_chunk <= READ_BUFFER_BYTES);
        assert_eq!(max_chunk, READ_BUFFER_BYTES);
        assert_eq!(chunks, size.div_ceil(READ_BUFFER_BYTES));
        assert_eq!(observed_sha, entries[0].sha256);
        assert_eq!(verify_item_content_root(&root, &lock).unwrap(), expected);

        let mut tampered = bytes.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xff;
        write_file(&root, "01_modelli/demo/big.bin", &tampered);
        assert!(matches!(
            verify_item_content_root(&root, &lock),
            Err(TrustError::Sha256Mismatch { .. })
        ));
    }

    #[test]
    fn rejects_unsafe_target_and_path_before_hashing() {
        let root = temp_root("unsafe");
        let mut lock = demo_lock(vec![]);
        lock.target = "../escape".to_string();
        assert!(matches!(
            verify_item_content_root(&root, &lock),
            Err(TrustError::UnsafeTarget(_))
        ));

        assert!(matches!(
            resolve_item_root(&root, "C:/escape"),
            Err(TrustError::UnsafeTarget(_))
        ));
        assert!(matches!(
            verify_item_files(&root, &[entry("../a.txt", b"x")]),
            Err(TrustError::Metainfo(_))
        ));
    }

    #[test]
    fn empty_git_item_verifies_to_header_only_root() {
        let root = temp_root("empty-git");
        let lock = demo_lock(vec![]);
        let content = verify_item_content_root(&root, &lock).unwrap();
        assert_eq!(content, ContentRoot::empty());
    }

    #[test]
    fn old_lock_fixture_loads_and_derives_content_root_without_schema_changes() {
        let root = temp_root("old-lock");
        write_file(&root, "01_modelli/demo/README.md", b"abc");
        fs::create_dir_all(root.join("00_meta/locks")).unwrap();
        let raw = r#"{
            "id": "demo",
            "repo": "demo/legacy",
            "repo_type": "model",
            "commit": "abc123",
            "revision_requested": "main",
            "downloaded_at": "2025-01-01T00:00:00Z",
            "target": "01_modelli/demo",
            "total_bytes": 3,
            "files": [{"path": "README.md", "size": 3, "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}]
        }"#;
        fs::write(root.join("00_meta/locks/demo.json"), raw).unwrap();
        let lock = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(lock.id, "demo");
        assert!(lock.piece_size.is_none());
        assert!(lock.pieces.is_none());
        assert!(lock.piece_protocol.is_none());
        assert!(lock.repo_meta.is_none());
        let content = verify_item_content_root(&root, &lock).unwrap();
        assert_eq!(
            content.as_hex(),
            "39a80649e54aad09a7f647d2185862feafc0b6e12ec664c052c8dc64b6967803"
        );
        assert!(!root.join("00_meta/trust").exists());
    }
}
