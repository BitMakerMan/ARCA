use super::persist::{
    derive_metainfo, ensure_metainfo, lock_status, EnsureOptions, EnsureOutcome, Metainfo,
    MetainfoStatus, PROTOCOL_V1,
};
use super::pieces::piece_layout;
use super::stats::MetainfoStats;
use super::swarm_key::{derive_swarm_key, SwarmKey};
use super::{MetainfoError, Result};
use crate::archive::Lock;
use std::path::Path;
use std::time::{Duration, Instant};
use tracing::info;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrepareOptions {
    pub opted_in: bool,
    pub reverify: bool,
    pub force: bool,
    pub persist: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareOutcome {
    Derived,
    Reused,
    InMemory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareResult {
    NotEligible,
    Ready {
        key: SwarmKey,
        metainfo: Metainfo,
        outcome: PrepareOutcome,
    },
    Conflict {
        stored: Metainfo,
        derived: Metainfo,
    },
}

pub fn prepare_for_sharing(
    root: &Path,
    lock: &mut Lock,
    options: &PrepareOptions,
    stats: &MetainfoStats,
) -> Result<PrepareResult> {
    stats.record_prepare_attempt();
    let result = prepare(root, lock, options, stats);
    stats.log();
    result
}

fn prepare(
    root: &Path,
    lock: &mut Lock,
    options: &PrepareOptions,
    stats: &MetainfoStats,
) -> Result<PrepareResult> {
    if !options.opted_in {
        stats.record_eligibility_rejection();
        return Ok(PrepareResult::NotEligible);
    }
    let status = match lock_status(lock) {
        Ok(status) => status,
        Err(error) => {
            record_failure(stats, &error);
            return Err(error);
        }
    };
    let total = match total_bytes(lock) {
        Ok(total) => total,
        Err(error) => {
            stats.record_error();
            return Err(error);
        }
    };
    if total == 0 {
        stats.record_eligibility_rejection();
        return Ok(PrepareResult::NotEligible);
    }
    if options.persist {
        prepare_persisted(root, lock, options, stats, &status, total)
    } else {
        prepare_in_memory(root, lock, options, stats, &status, total)
    }
}

fn prepare_persisted(
    root: &Path,
    lock: &mut Lock,
    options: &PrepareOptions,
    stats: &MetainfoStats,
    status: &MetainfoStatus,
    total: u64,
) -> Result<PrepareResult> {
    let hashed = options.reverify || !matches!(status, MetainfoStatus::Complete(_));
    let started = Instant::now();
    let outcome = match ensure_metainfo(
        root,
        lock,
        &EnsureOptions {
            reverify: options.reverify,
            force: options.force,
        },
    ) {
        Ok(outcome) => outcome,
        Err(error) => {
            if matches!(error, MetainfoError::LockWrite(_)) && hashed {
                let elapsed = started.elapsed();
                let pieces = piece_layout(total)
                    .map(|layout| layout.piece_count)
                    .unwrap_or(0);
                stats.record_derivation(total, pieces, elapsed);
                log_derived(total, pieces, elapsed);
            }
            record_failure(stats, &error);
            return Err(error);
        }
    };
    let elapsed = started.elapsed();
    match outcome {
        EnsureOutcome::Reused => {
            stats.record_reuse();
            if hashed {
                let pieces = lock.pieces.as_ref().map_or(0, |pieces| pieces.len() as u64);
                stats.record_derivation(total, pieces, elapsed);
                log_derived(total, pieces, elapsed);
            }
            let metainfo = complete_metainfo(lock)?;
            ready(lock, metainfo, PrepareOutcome::Reused, stats)
        }
        EnsureOutcome::Derived => {
            let metainfo = complete_metainfo(lock)?;
            let pieces = metainfo.pieces.len() as u64;
            stats.record_derivation(total, pieces, elapsed);
            log_derived(total, pieces, elapsed);
            ready(lock, metainfo, PrepareOutcome::Derived, stats)
        }
        EnsureOutcome::Conflict { stored, derived } => {
            stats.record_conflict();
            let pieces = derived.pieces.len() as u64;
            stats.record_derivation(total, pieces, elapsed);
            log_derived(total, pieces, elapsed);
            Ok(PrepareResult::Conflict { stored, derived })
        }
    }
}

fn prepare_in_memory(
    root: &Path,
    lock: &mut Lock,
    options: &PrepareOptions,
    stats: &MetainfoStats,
    status: &MetainfoStatus,
    total: u64,
) -> Result<PrepareResult> {
    match status {
        MetainfoStatus::Complete(stored) if !options.reverify => {
            stats.record_reuse();
            ready(lock, stored.clone(), PrepareOutcome::Reused, stats)
        }
        MetainfoStatus::Complete(stored) => {
            let started = Instant::now();
            let derived = match derive_metainfo(root, lock) {
                Ok(derived) => derived,
                Err(error) => {
                    record_failure(stats, &error);
                    return Err(error);
                }
            };
            let elapsed = started.elapsed();
            let pieces = derived.pieces.len() as u64;
            stats.record_derivation(total, pieces, elapsed);
            log_derived(total, pieces, elapsed);
            if derived == *stored {
                stats.record_reuse();
                ready(lock, stored.clone(), PrepareOutcome::Reused, stats)
            } else if options.force {
                ready(lock, derived, PrepareOutcome::InMemory, stats)
            } else {
                stats.record_conflict();
                Ok(PrepareResult::Conflict {
                    stored: stored.clone(),
                    derived,
                })
            }
        }
        MetainfoStatus::Missing | MetainfoStatus::Partial => {
            let started = Instant::now();
            let derived = match derive_metainfo(root, lock) {
                Ok(derived) => derived,
                Err(error) => {
                    record_failure(stats, &error);
                    return Err(error);
                }
            };
            let elapsed = started.elapsed();
            let pieces = derived.pieces.len() as u64;
            stats.record_derivation(total, pieces, elapsed);
            log_derived(total, pieces, elapsed);
            ready(lock, derived, PrepareOutcome::InMemory, stats)
        }
    }
}

fn ready(
    lock: &Lock,
    metainfo: Metainfo,
    outcome: PrepareOutcome,
    stats: &MetainfoStats,
) -> Result<PrepareResult> {
    match key_for(lock, &metainfo) {
        Ok(key) => Ok(PrepareResult::Ready {
            key,
            metainfo,
            outcome,
        }),
        Err(error) => {
            record_failure(stats, &error);
            Err(error)
        }
    }
}

fn key_for(lock: &Lock, metainfo: &Metainfo) -> Result<SwarmKey> {
    let mut candidate = lock.clone();
    candidate.piece_size = Some(metainfo.piece_size);
    candidate.pieces = Some(metainfo.pieces.clone());
    candidate.piece_protocol = Some(metainfo.protocol.clone());
    derive_swarm_key(&candidate)
}

fn complete_metainfo(lock: &Lock) -> Result<Metainfo> {
    match lock_status(lock)? {
        MetainfoStatus::Complete(metainfo) => Ok(metainfo),
        MetainfoStatus::Missing | MetainfoStatus::Partial => Err(MetainfoError::MissingMetainfo),
    }
}

fn total_bytes(lock: &Lock) -> Result<u64> {
    lock.files.iter().try_fold(0u64, |total, file| {
        total
            .checked_add(file.size)
            .ok_or(MetainfoError::SizeOverflow)
    })
}

fn record_failure(stats: &MetainfoStats, error: &MetainfoError) {
    stats.record_error();
    if !matches!(error, MetainfoError::LockWrite(_)) {
        stats.record_verification_failure();
    }
}

fn log_derived(total: u64, pieces: u64, elapsed: Duration) {
    info!(
        target: "arcad::metainfo",
        bytes = total,
        pieces,
        duration_ms = elapsed.as_millis() as u64,
        adapter = PROTOCOL_V1,
        "metainfo derived"
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{FileEntry, Manifest, MANIFEST_SCHEMA};
    use crate::metainfo::pieces::piece_layout;
    use crate::metainfo::verify_item;
    use sha2::{Digest as _, Sha256};
    use std::fs;
    use std::path::{Path, PathBuf};

    const KEY_ABC: &str = "357d9e403d1dcfb48ed93fa89a8e34df931b6f1a";
    const ROOT_ABC: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-prepare-test-{}-{name}", std::process::id()));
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

    fn options(opted_in: bool, reverify: bool, force: bool, persist: bool) -> PrepareOptions {
        PrepareOptions {
            opted_in,
            reverify,
            force,
            persist,
        }
    }

    #[test]
    fn opted_out_never_hashes_missing_files_or_writes_a_lock() {
        let root = temp_root("opted-out");
        let mut lock = demo_lock(
            "demo",
            "01_modelli/demo",
            vec![FileEntry {
                path: "a.txt".to_string(),
                size: 3,
                sha256: String::new(),
            }],
        );
        let stats = MetainfoStats::new();

        let result = prepare_for_sharing(
            &root,
            &mut lock,
            &options(false, false, false, true),
            &stats,
        )
        .unwrap();

        assert_eq!(result, PrepareResult::NotEligible);
        assert!(lock.piece_size.is_none());
        assert!(!lock_path(&root, "demo").exists());
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.prepare_attempts, 1);
        assert_eq!(snapshot.eligibility_rejections, 1);
        assert_eq!(snapshot.derivations, 0);
        assert_eq!(snapshot.verification_failures, 0);
        assert_eq!(snapshot.bytes_hashed, 0);
    }

    #[test]
    fn zero_byte_items_are_not_eligible() {
        let root = temp_root("zero-byte");
        write_file(&root, "01_modelli/demo/empty.bin", b"");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("empty.bin", b"")]);
        let stats = MetainfoStats::new();

        let result =
            prepare_for_sharing(&root, &mut lock, &options(true, false, false, true), &stats)
                .unwrap();

        assert_eq!(result, PrepareResult::NotEligible);
        assert!(!lock_path(&root, "demo").exists());
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.eligibility_rejections, 1);
        assert_eq!(snapshot.derivations, 0);
        assert_eq!(snapshot.bytes_hashed, 0);
    }

    #[test]
    fn eligible_item_derives_persists_and_reports() {
        let root = temp_root("eligible");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        let stats = MetainfoStats::new();

        let result =
            prepare_for_sharing(&root, &mut lock, &options(true, false, false, true), &stats)
                .unwrap();

        let PrepareResult::Ready {
            key,
            metainfo,
            outcome,
        } = result
        else {
            panic!("expected a ready result, got {result:?}");
        };
        assert_eq!(outcome, PrepareOutcome::Derived);
        assert_eq!(key.to_hex(), KEY_ABC);
        assert_eq!(key.as_bytes().len(), 20);
        assert_eq!(metainfo.piece_size, 262_144);
        assert_eq!(metainfo.pieces, [ROOT_ABC.to_string()]);
        assert_eq!(metainfo.protocol, PROTOCOL_V1);

        let snapshot = stats.snapshot();
        assert_eq!(snapshot.prepare_attempts, 1);
        assert_eq!(snapshot.derivations, 1);
        assert_eq!(snapshot.pieces_hashed, 1);
        assert_eq!(snapshot.bytes_hashed, 3);
        assert_eq!(snapshot.adapter, PROTOCOL_V1);
        assert_eq!(snapshot.reuses, 0);
        assert_eq!(snapshot.conflicts, 0);
        assert_eq!(snapshot.errors, 0);

        let loaded = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(loaded.piece_size, Some(262_144));
        assert_eq!(loaded.pieces.as_deref(), Some(&[ROOT_ABC.to_string()][..]));
        assert_eq!(loaded.piece_protocol.as_deref(), Some(PROTOCOL_V1));
    }

    #[test]
    fn reuse_without_reverify_does_not_hash_or_rewrite() {
        let root = temp_root("reuse");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        let stats = MetainfoStats::new();
        prepare_for_sharing(&root, &mut lock, &options(true, false, false, true), &stats).unwrap();
        let lock_bytes = fs::read(lock_path(&root, "demo")).unwrap();

        write_file(&root, "01_modelli/demo/a.txt", b"abd");
        let result =
            prepare_for_sharing(&root, &mut lock, &options(true, false, false, true), &stats)
                .unwrap();

        let PrepareResult::Ready { key, outcome, .. } = result else {
            panic!("expected a ready result, got {result:?}");
        };
        assert_eq!(outcome, PrepareOutcome::Reused);
        assert_eq!(key.to_hex(), KEY_ABC);
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), lock_bytes);
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.reuses, 1);
        assert_eq!(snapshot.derivations, 1);
        assert_eq!(snapshot.bytes_hashed, 3);
    }

    #[test]
    fn explicit_verify_hashes_and_detects_sha256_and_size_drift() {
        let sha_root = temp_root("verify-sha");
        write_file(&sha_root, "01_modelli/demo/a.txt", b"abc");
        let mut sha_lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        prepare_for_sharing(
            &sha_root,
            &mut sha_lock,
            &options(true, false, false, true),
            &MetainfoStats::new(),
        )
        .unwrap();
        let sha_bytes = fs::read(lock_path(&sha_root, "demo")).unwrap();
        write_file(&sha_root, "01_modelli/demo/a.txt", b"abd");
        let sha_stats = MetainfoStats::new();
        let result = prepare_for_sharing(
            &sha_root,
            &mut sha_lock,
            &options(true, true, false, true),
            &sha_stats,
        );
        assert!(matches!(result, Err(MetainfoError::Sha256Mismatch { .. })));
        assert_eq!(fs::read(lock_path(&sha_root, "demo")).unwrap(), sha_bytes);
        let snapshot = sha_stats.snapshot();
        assert_eq!(snapshot.verification_failures, 1);
        assert_eq!(snapshot.errors, 1);
        assert_eq!(snapshot.derivations, 0);

        let size_root = temp_root("verify-size");
        write_file(&size_root, "01_modelli/demo/a.txt", b"abc");
        let mut size_lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        prepare_for_sharing(
            &size_root,
            &mut size_lock,
            &options(true, false, false, true),
            &MetainfoStats::new(),
        )
        .unwrap();
        write_file(&size_root, "01_modelli/demo/a.txt", b"abcd");
        let result = prepare_for_sharing(
            &size_root,
            &mut size_lock,
            &options(true, true, false, true),
            &MetainfoStats::new(),
        );
        assert!(matches!(result, Err(MetainfoError::SizeMismatch { .. })));
    }

    #[test]
    fn tampered_stored_root_is_a_conflict_and_is_not_overwritten() {
        let root = temp_root("stored-root");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        prepare_for_sharing(
            &root,
            &mut lock,
            &options(true, false, false, true),
            &MetainfoStats::new(),
        )
        .unwrap();
        let tampered = "0".repeat(40);
        lock.pieces.as_mut().unwrap()[0] = tampered.clone();
        lock.write_lock_only(&root).unwrap();
        let lock_bytes = fs::read(lock_path(&root, "demo")).unwrap();

        let stats = MetainfoStats::new();
        let result =
            prepare_for_sharing(&root, &mut lock, &options(true, true, false, true), &stats)
                .unwrap();
        let PrepareResult::Conflict { stored, derived } = result else {
            panic!("expected a conflict, got {result:?}");
        };
        assert_eq!(stored.pieces[0], tampered);
        assert_ne!(derived.pieces, stored.pieces);
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), lock_bytes);
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.conflicts, 1);
        assert_eq!(snapshot.derivations, 1);
        assert_eq!(snapshot.verification_failures, 0);

        let memory_stats = MetainfoStats::new();
        let result = prepare_for_sharing(
            &root,
            &mut lock,
            &options(true, true, false, false),
            &memory_stats,
        )
        .unwrap();
        assert!(matches!(result, PrepareResult::Conflict { .. }));
        assert_eq!(memory_stats.snapshot().conflicts, 1);
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), lock_bytes);

        let forced = prepare_for_sharing(
            &root,
            &mut lock,
            &options(true, true, true, false),
            &MetainfoStats::new(),
        )
        .unwrap();
        let PrepareResult::Ready {
            metainfo, outcome, ..
        } = forced
        else {
            panic!("expected forced in-memory metainfo, got {forced:?}");
        };
        assert_eq!(outcome, PrepareOutcome::InMemory);
        assert_eq!(metainfo.pieces, [ROOT_ABC.to_string()]);
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), lock_bytes);
    }

    #[test]
    fn blocked_lock_write_surfaces_error_and_leaves_previous_lock() {
        let root = temp_root("blocked-write");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        lock.write_lock_only(&root).unwrap();
        let path = lock_path(&root, "demo");
        let lock_bytes = fs::read(&path).unwrap();
        fs::create_dir_all(path.with_extension("tmp")).unwrap();
        let stats = MetainfoStats::new();

        let result =
            prepare_for_sharing(&root, &mut lock, &options(true, false, false, true), &stats);
        assert!(matches!(result, Err(MetainfoError::LockWrite(_))));
        assert!(lock.piece_size.is_none());
        assert!(lock.pieces.is_none());
        assert_eq!(fs::read(&path).unwrap(), lock_bytes);
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.prepare_attempts, 1);
        assert_eq!(snapshot.derivations, 1);
        assert_eq!(snapshot.errors, 1);
        assert_eq!(snapshot.verification_failures, 0);
    }

    #[test]
    fn missing_and_partial_metainfo_backfill_in_memory_without_writing() {
        let missing_root = temp_root("in-memory-missing");
        write_file(&missing_root, "01_modelli/demo/a.txt", b"abc");
        let mut missing_lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        let missing_stats = MetainfoStats::new();
        let result = prepare_for_sharing(
            &missing_root,
            &mut missing_lock,
            &options(true, false, false, false),
            &missing_stats,
        )
        .unwrap();
        let PrepareResult::Ready {
            key,
            metainfo,
            outcome,
        } = result
        else {
            panic!("expected in-memory metainfo, got {result:?}");
        };
        assert_eq!(outcome, PrepareOutcome::InMemory);
        assert_eq!(key.to_hex(), KEY_ABC);
        assert_eq!(metainfo.pieces, [ROOT_ABC.to_string()]);
        assert!(missing_lock.piece_size.is_none());
        assert!(!lock_path(&missing_root, "demo").exists());
        assert_eq!(missing_stats.snapshot().derivations, 1);

        let partial_root = temp_root("in-memory-partial");
        write_file(&partial_root, "01_modelli/demo/a.txt", b"abc");
        let mut partial_lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        partial_lock.piece_size = Some(1234);
        let result = prepare_for_sharing(
            &partial_root,
            &mut partial_lock,
            &options(true, false, false, false),
            &MetainfoStats::new(),
        )
        .unwrap();
        assert!(matches!(
            result,
            PrepareResult::Ready {
                outcome: PrepareOutcome::InMemory,
                ..
            }
        ));
        assert_eq!(partial_lock.piece_size, Some(1234));
        assert!(partial_lock.pieces.is_none());
        assert!(!lock_path(&partial_root, "demo").exists());
    }

    #[test]
    fn derivation_error_leaves_no_lock_and_counts_a_failure() {
        let root = temp_root("missing-file");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        let stats = MetainfoStats::new();

        let result =
            prepare_for_sharing(&root, &mut lock, &options(true, false, false, true), &stats);

        assert!(matches!(result, Err(MetainfoError::Io(_))));
        assert!(!lock_path(&root, "demo").exists());
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.derivations, 0);
        assert_eq!(snapshot.verification_failures, 1);
        assert_eq!(snapshot.errors, 1);
        assert_eq!(snapshot.bytes_hashed, 0);
    }

    #[test]
    fn unsupported_protocol_is_refused_without_hashing() {
        let root = temp_root("unsupported");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        lock.piece_protocol = Some("v2".to_string());
        let stats = MetainfoStats::new();

        let result =
            prepare_for_sharing(&root, &mut lock, &options(true, false, false, true), &stats);

        assert!(matches!(result, Err(MetainfoError::UnsupportedProtocol(_))));
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.derivations, 0);
        assert_eq!(snapshot.verification_failures, 1);
        assert_eq!(snapshot.errors, 1);
        assert_eq!(snapshot.bytes_hashed, 0);
    }

    #[test]
    fn multi_mib_item_has_multiple_pieces_under_the_policy() {
        assert!(tokio::runtime::Handle::try_current().is_err());
        let root = temp_root("multi-mib");
        let len = 2 * 1024 * 1024 + 12_345;
        let data: Vec<u8> = (0..len).map(|index| (index % 251) as u8).collect();
        write_file(&root, "01_modelli/demo/model.bin", &data);
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("model.bin", &data)]);
        let stats = MetainfoStats::new();

        let result =
            prepare_for_sharing(&root, &mut lock, &options(true, false, false, true), &stats)
                .unwrap();

        let PrepareResult::Ready { key, metainfo, .. } = result else {
            panic!("expected a ready result, got {result:?}");
        };
        let layout = piece_layout(len as u64).unwrap();
        assert_eq!(metainfo.piece_size, layout.piece_size);
        assert_eq!(metainfo.pieces.len() as u64, layout.piece_count);
        assert!(layout.piece_count > 1);
        assert_eq!(key.as_bytes().len(), 20);
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.bytes_hashed, len as u64);
        assert_eq!(snapshot.pieces_hashed, layout.piece_count);
        assert!(snapshot.last_derivation > Duration::ZERO);
    }

    #[test]
    fn size_tiered_policy_holds_for_large_items() {
        let hundred_gb = piece_layout(100_000_000_000).unwrap();
        assert_eq!(hundred_gb.piece_size, 16_777_216);
        assert_eq!(hundred_gb.piece_count, 5_961);

        let one_tb = piece_layout(1_000_000_000_000).unwrap();
        assert_eq!(one_tb.piece_size, 33_554_432);
        assert_eq!(one_tb.piece_count, 29_803);

        for total in [1u64, 262_144, 1_048_576, 100_000_000_000] {
            let layout = piece_layout(total).unwrap();
            assert!(layout.piece_size.is_power_of_two());
            assert!((262_144..=33_554_432).contains(&layout.piece_size));
        }
    }

    #[test]
    fn prepare_and_verify_do_not_mutate_files_or_provenance() {
        let root = temp_root("read-only");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);
        prepare_for_sharing(
            &root,
            &mut lock,
            &options(true, false, false, true),
            &MetainfoStats::new(),
        )
        .unwrap();
        let data_path = root.join("01_modelli/demo/a.txt");
        let metadata_before = fs::metadata(&data_path).unwrap();
        let content_before = fs::read(&data_path).unwrap();
        let lock_bytes = fs::read(lock_path(&root, "demo")).unwrap();
        let provenance = root.join("00_meta/provenance.jsonl");
        fs::write(&provenance, b"seed\n").unwrap();

        let result = prepare_for_sharing(
            &root,
            &mut lock,
            &options(true, false, false, true),
            &MetainfoStats::new(),
        )
        .unwrap();
        assert!(matches!(
            result,
            PrepareResult::Ready {
                outcome: PrepareOutcome::Reused,
                ..
            }
        ));
        assert_eq!(fs::read(&data_path).unwrap(), content_before);
        assert_eq!(
            fs::metadata(&data_path).unwrap().modified().unwrap(),
            metadata_before.modified().unwrap()
        );
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), lock_bytes);
        assert_eq!(fs::read(&provenance).unwrap(), b"seed\n");

        verify_item(&root, &lock).unwrap();
        assert_eq!(fs::read(lock_path(&root, "demo")).unwrap(), lock_bytes);
        assert_eq!(fs::read(&provenance).unwrap(), b"seed\n");
    }

    #[test]
    fn manifest_schema_and_default_sharing_are_unchanged() {
        let root = temp_root("manifest");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut manifest = Manifest::empty(&root, "Test");
        manifest.save(&root).unwrap();
        let manifest_bytes = fs::read(root.join("manifest.json")).unwrap();
        let mut lock = demo_lock("demo", "01_modelli/demo", vec![entry("a.txt", b"abc")]);

        assert!(!PrepareOptions::default().opted_in);
        let stats = MetainfoStats::new();
        let result = prepare_for_sharing(
            &root,
            &mut lock,
            &options(false, false, false, true),
            &stats,
        )
        .unwrap();
        assert_eq!(result, PrepareResult::NotEligible);
        assert!(!lock_path(&root, "demo").exists());
        assert_eq!(
            fs::read(root.join("manifest.json")).unwrap(),
            manifest_bytes
        );

        prepare_for_sharing(
            &root,
            &mut lock,
            &options(true, false, false, true),
            &MetainfoStats::new(),
        )
        .unwrap();
        assert_eq!(
            fs::read(root.join("manifest.json")).unwrap(),
            manifest_bytes
        );
        assert_eq!(Manifest::load(&root).unwrap().schema, MANIFEST_SCHEMA);
    }
}
