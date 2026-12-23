use super::prepare::{prepare_for_sharing, PrepareOptions, PrepareOutcome, PrepareResult};
use super::stats::MetainfoStats;
use super::{MetainfoError, Result};
use crate::archive::Lock;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackfillOptions {
    pub max_items: Option<u64>,
    pub max_bytes: Option<u64>,
    pub reverify: bool,
    pub force: bool,
    pub persist: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackfillFailure {
    pub id: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackfillReport {
    pub truncated: bool,
    pub processed: u64,
    pub skipped: u64,
    pub derived: u64,
    pub reused: u64,
    pub conflicts: u64,
    pub errors: u64,
    pub bytes_hashed: u64,
    pub failures: Vec<BackfillFailure>,
}

pub fn backfill_locks<F>(
    root: &Path,
    include: F,
    options: &BackfillOptions,
    stats: &MetainfoStats,
) -> Result<BackfillReport>
where
    F: Fn(&Lock) -> bool,
{
    let locks = Lock::load_all(root)
        .map_err(|error| MetainfoError::Io(io::Error::other(error.to_string())))?;
    let before = stats.snapshot();
    let mut report = BackfillReport::default();
    let mut budget_bytes = 0u64;
    let prepare_options = PrepareOptions {
        opted_in: true,
        reverify: options.reverify,
        force: options.force,
        persist: options.persist,
    };
    for (_, mut lock) in locks {
        if !include(&lock) {
            report.skipped += 1;
            continue;
        }
        let item_bytes = match source_bytes(&lock) {
            Ok(bytes) => bytes,
            Err(error) => {
                report.errors += 1;
                report.failures.push(BackfillFailure {
                    id: lock.id.clone(),
                    error: error.to_string(),
                });
                continue;
            }
        };
        if item_bytes == 0 {
            report.skipped += 1;
            continue;
        }
        if over_budget(&report, budget_bytes, item_bytes, options) {
            report.truncated = true;
            break;
        }
        report.processed += 1;
        budget_bytes = budget_bytes.saturating_add(item_bytes);
        match prepare_for_sharing(root, &mut lock, &prepare_options, stats) {
            Ok(PrepareResult::Ready { outcome, .. }) => match outcome {
                PrepareOutcome::Derived | PrepareOutcome::InMemory => report.derived += 1,
                PrepareOutcome::Reused => report.reused += 1,
            },
            Ok(PrepareResult::Conflict { .. }) => report.conflicts += 1,
            Ok(PrepareResult::NotEligible) => report.skipped += 1,
            Err(error) => {
                report.errors += 1;
                report.failures.push(BackfillFailure {
                    id: lock.id.clone(),
                    error: error.to_string(),
                });
            }
        }
    }
    let after = stats.snapshot();
    report.bytes_hashed = after.bytes_hashed.saturating_sub(before.bytes_hashed);
    Ok(report)
}

fn over_budget(
    report: &BackfillReport,
    bytes_used: u64,
    item_bytes: u64,
    options: &BackfillOptions,
) -> bool {
    if options
        .max_items
        .is_some_and(|max_items| report.processed >= max_items)
    {
        return true;
    }
    options
        .max_bytes
        .is_some_and(|max_bytes| bytes_used.saturating_add(item_bytes) > max_bytes)
}

fn source_bytes(lock: &Lock) -> Result<u64> {
    lock.files.iter().try_fold(0u64, |total, file| {
        total
            .checked_add(file.size)
            .ok_or(MetainfoError::SizeOverflow)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::FileEntry;
    use crate::metainfo::{ensure_metainfo, EnsureOptions, PROTOCOL_V1};
    use sha2::{Digest as _, Sha256};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-backfill-test-{}-{name}", std::process::id()));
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

    fn create_item(root: &Path, id: &str, files: &[(&str, &[u8])]) -> Lock {
        let target = format!("01_modelli/{id}");
        for (path, bytes) in files {
            write_file(root, &format!("{target}/{path}"), bytes);
        }
        let entries = files
            .iter()
            .map(|(path, bytes)| entry(path, bytes))
            .collect::<Vec<_>>();
        let lock = Lock {
            id: id.to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target,
            total_bytes: entries.iter().map(|file| file.size).sum(),
            files: entries,
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        };
        lock.write_lock_only(root).unwrap();
        lock
    }

    fn complete_item(root: &Path, id: &str, files: &[(&str, &[u8])]) -> Lock {
        let mut lock = create_item(root, id, files);
        ensure_metainfo(root, &mut lock, &EnsureOptions::default()).unwrap();
        lock
    }

    fn lock_path(root: &Path, id: &str) -> PathBuf {
        root.join("00_meta")
            .join("locks")
            .join(format!("{id}.json"))
    }

    fn requested(persist: bool) -> BackfillOptions {
        BackfillOptions {
            persist,
            ..BackfillOptions::default()
        }
    }

    #[test]
    fn mixed_complete_and_missing_locks_are_reused_and_derived() {
        let root = temp_root("mixed");
        complete_item(&root, "a", &[("a.txt", b"abc")]);
        create_item(&root, "b", &[("b.txt", b"wxyz")]);
        let stats = MetainfoStats::new();

        let report = backfill_locks(&root, |_| true, &requested(true), &stats).unwrap();

        assert_eq!(report.processed, 2);
        assert_eq!(report.derived, 1);
        assert_eq!(report.reused, 1);
        assert_eq!(report.skipped, 0);
        assert_eq!(report.conflicts, 0);
        assert_eq!(report.errors, 0);
        assert!(!report.truncated);
        assert_eq!(report.bytes_hashed, 4);
        let loaded = Lock::load(&root, "b").unwrap().unwrap();
        assert_eq!(loaded.piece_protocol.as_deref(), Some(PROTOCOL_V1));
        assert!(loaded.pieces.is_some());
    }

    #[test]
    fn opted_out_locks_are_skipped_without_hashing() {
        let root = temp_root("opted-out");
        create_item(&root, "a", &[("a.txt", b"abc")]);
        create_item(&root, "b", &[("b.txt", b"xyz")]);
        fs::remove_file(root.join("01_modelli/b/b.txt")).unwrap();
        let stats = MetainfoStats::new();

        let report =
            backfill_locks(&root, |lock| lock.id == "a", &requested(true), &stats).unwrap();

        assert_eq!(report.processed, 1);
        assert_eq!(report.skipped, 1);
        assert_eq!(report.derived, 1);
        assert_eq!(report.errors, 0);
        assert_eq!(report.bytes_hashed, 3);
        let skipped = Lock::load(&root, "b").unwrap().unwrap();
        assert!(skipped.piece_protocol.is_none());
        assert!(skipped.pieces.is_none());
    }

    #[test]
    fn reused_items_are_not_rewritten() {
        let root = temp_root("reused");
        complete_item(&root, "a", &[("a.txt", b"abc")]);
        let before = fs::read(lock_path(&root, "a")).unwrap();
        let stats = MetainfoStats::new();

        let report = backfill_locks(&root, |_| true, &requested(true), &stats).unwrap();

        assert_eq!(report.processed, 1);
        assert_eq!(report.reused, 1);
        assert_eq!(report.derived, 0);
        assert_eq!(report.bytes_hashed, 0);
        assert_eq!(fs::read(lock_path(&root, "a")).unwrap(), before);
    }

    #[test]
    fn conflicts_are_reported_without_aborting_the_run() {
        let root = temp_root("conflict");
        let mut conflicted = complete_item(&root, "a", &[("a.txt", b"abc")]);
        write_file(&root, "01_modelli/a/a.txt", b"abd");
        conflicted.files[0] = entry("a.txt", b"abd");
        conflicted.total_bytes = 3;
        conflicted.write_lock_only(&root).unwrap();
        let conflicted_before = fs::read(lock_path(&root, "a")).unwrap();
        create_item(&root, "b", &[("b.txt", b"wxyz")]);
        let stats = MetainfoStats::new();
        let options = BackfillOptions {
            reverify: true,
            persist: true,
            ..BackfillOptions::default()
        };

        let report = backfill_locks(&root, |_| true, &options, &stats).unwrap();

        assert_eq!(report.processed, 2);
        assert_eq!(report.conflicts, 1);
        assert_eq!(report.derived, 1);
        assert_eq!(report.errors, 0);
        assert!(!report.truncated);
        assert_eq!(fs::read(lock_path(&root, "a")).unwrap(), conflicted_before);
        let derived = Lock::load(&root, "b").unwrap().unwrap();
        assert_eq!(derived.piece_protocol.as_deref(), Some(PROTOCOL_V1));
    }

    #[test]
    fn per_item_errors_are_isolated() {
        let root = temp_root("error-isolation");
        create_item(&root, "a", &[("a.txt", b"abc")]);
        fs::remove_file(root.join("01_modelli/a/a.txt")).unwrap();
        create_item(&root, "b", &[("b.txt", b"wxyz")]);
        let stats = MetainfoStats::new();

        let report = backfill_locks(&root, |_| true, &requested(true), &stats).unwrap();

        assert_eq!(report.processed, 2);
        assert_eq!(report.derived, 1);
        assert_eq!(report.reused, 0);
        assert_eq!(report.errors, 1);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].id, "a");
        let failed = Lock::load(&root, "a").unwrap().unwrap();
        assert!(failed.piece_protocol.is_none());
        let derived = Lock::load(&root, "b").unwrap().unwrap();
        assert_eq!(derived.piece_protocol.as_deref(), Some(PROTOCOL_V1));
    }

    #[test]
    fn max_items_truncates_without_persisting_extra_locks() {
        let root = temp_root("max-items");
        for id in ["a", "b", "c"] {
            create_item(&root, id, &[("file.bin", b"abc")]);
        }
        let stats = MetainfoStats::new();
        let options = BackfillOptions {
            max_items: Some(1),
            ..BackfillOptions::default()
        };

        let report = backfill_locks(&root, |_| true, &options, &stats).unwrap();

        assert!(report.truncated);
        assert_eq!(report.processed, 1);
        assert_eq!(report.derived, 1);
        assert_eq!(report.bytes_hashed, 3);
        for id in ["a", "b", "c"] {
            let lock = Lock::load(&root, id).unwrap().unwrap();
            assert!(lock.piece_protocol.is_none());
        }
    }

    #[test]
    fn max_bytes_truncates_before_exceeding_the_budget() {
        let root = temp_root("max-bytes");
        for id in ["a", "b", "c"] {
            create_item(&root, id, &[("file.bin", b"abc")]);
        }
        let stats = MetainfoStats::new();
        let options = BackfillOptions {
            max_bytes: Some(5),
            ..BackfillOptions::default()
        };

        let report = backfill_locks(&root, |_| true, &options, &stats).unwrap();

        assert!(report.truncated);
        assert_eq!(report.processed, 1);
        assert_eq!(report.derived, 1);
        assert_eq!(report.bytes_hashed, 3);
        let untouched = Lock::load(&root, "b").unwrap().unwrap();
        assert!(untouched.piece_protocol.is_none());
    }

    #[test]
    fn persist_false_derives_in_memory_without_writing_locks() {
        let root = temp_root("persist-false");
        create_item(&root, "a", &[("a.txt", b"abc")]);
        let before = fs::read(lock_path(&root, "a")).unwrap();
        let stats = MetainfoStats::new();

        let report = backfill_locks(&root, |_| true, &requested(false), &stats).unwrap();

        assert_eq!(report.processed, 1);
        assert_eq!(report.derived, 1);
        assert_eq!(report.bytes_hashed, 3);
        assert_eq!(fs::read(lock_path(&root, "a")).unwrap(), before);
        let lock = Lock::load(&root, "a").unwrap().unwrap();
        assert!(lock.piece_protocol.is_none());
    }

    #[test]
    fn all_opted_out_reports_only_skipped_items() {
        let root = temp_root("all-opted-out");
        create_item(&root, "a", &[("a.txt", b"abc")]);
        create_item(&root, "b", &[("b.txt", b"wxyz")]);
        let stats = MetainfoStats::new();

        let report = backfill_locks(&root, |_| false, &requested(true), &stats).unwrap();

        assert_eq!(report.processed, 0);
        assert_eq!(report.skipped, 2);
        assert_eq!(report.bytes_hashed, 0);
        assert!(!report.truncated);
    }
}
