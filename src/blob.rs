use crate::archive::{self, Lock};
use crate::config::VolumeConfig;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Objects younger than this are never collected: a download or import may be
/// writing them before the lock or descriptor that references them exists.
const GC_MIN_AGE: Duration = Duration::from_secs(3600);
const MAX_GC_ENTRIES: usize = 500;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IngestReport {
    pub volume: String,
    pub locks: usize,
    pub files: usize,
    pub objects_added: usize,
    pub objects_reused: usize,
    pub materialized: usize,
    pub copied_objects: usize,
    pub bytes: u64,
    pub skipped: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcEntry {
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GcReport {
    pub volume: String,
    pub read_only: bool,
    pub apply: bool,
    pub objects: usize,
    pub live: usize,
    pub pinned: usize,
    pub recent: usize,
    pub unreferenced: usize,
    pub reclaimable_bytes: u64,
    pub deleted: usize,
    pub deleted_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<GcEntry>,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Accept `sha256:<hex>` or bare hex and return the canonical lowercase hex.
pub fn normalize_sha256(value: &str) -> Option<String> {
    let value = value.trim().trim_start_matches("sha256:");
    let value = value.to_ascii_lowercase();
    if value.len() == 64 && value.chars().all(|ch| ch.is_ascii_hexdigit()) {
        Some(value)
    } else {
        None
    }
}

pub fn object_path(root: &Path, sha256: &str) -> Option<PathBuf> {
    let sha = normalize_sha256(sha256)?;
    Some(
        root.join("00_meta")
            .join("objects")
            .join("sha256")
            .join(&sha[..2])
            .join(&sha),
    )
}

fn target_path(root: &Path, relative: &str) -> Option<PathBuf> {
    let relative = relative.replace('\\', "/");
    let path = Path::new(&relative);
    if !archive::safe_relative(path) {
        return None;
    }
    Some(root.join(path))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoreMode {
    Hardlink,
    Copy,
}

/// Store one file under `00_meta/objects/sha256/` and return `(created, bytes)`.
/// An existing object with the expected size is reused without hashing it
/// again. A hardlink keeps the object free when possible; the copy fallback
/// verifies the hash while writing.
fn ensure_object(
    root: &Path,
    source: &Path,
    sha256: &str,
    size: u64,
    mode: StoreMode,
) -> Result<(bool, bool, u64)> {
    let sha = normalize_sha256(sha256)
        .with_context(|| format!("invalid SHA-256 for {}", source.display()))?;
    let object = object_path(root, &sha).context("invalid object path")?;
    if object.exists() {
        let existing =
            fs::metadata(&object).with_context(|| format!("reading {}", object.display()))?;
        if existing.is_file() && existing.len() == size {
            return Ok((false, false, 0));
        }
        fs::remove_file(&object)
            .with_context(|| format!("removing invalid object {}", object.display()))?;
    }
    let dir = object.parent().context("object path without parent")?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let temp = dir.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    let _ = fs::remove_file(&temp);
    let mut copied = false;
    let linked = mode == StoreMode::Hardlink && fs::hard_link(source, &temp).is_ok();
    if !linked {
        copied = true;
        copy_verified(source, &temp, &sha, size)
            .with_context(|| format!("storing {}", source.display()))?;
    }
    match fs::rename(&temp, &object) {
        Ok(()) => Ok((true, copied, size)),
        Err(err) => {
            let _ = fs::remove_file(&temp);
            if object.exists() {
                Ok((false, false, 0))
            } else {
                Err(err).with_context(|| format!("moving object into {}", object.display()))
            }
        }
    }
}

pub(crate) fn copy_verified(
    source: &Path,
    destination: &Path,
    sha256: &str,
    size: u64,
) -> Result<()> {
    let mut reader =
        fs::File::open(source).with_context(|| format!("opening {}", source.display()))?;
    let mut writer = fs::File::create(destination)
        .with_context(|| format!("creating {}", destination.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut written = 0u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .with_context(|| format!("reading {}", source.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        writer
            .write_all(&buffer[..read])
            .with_context(|| format!("writing {}", destination.display()))?;
        written += read as u64;
    }
    writer.flush().context("object flush")?;
    drop(writer);
    if written != size {
        let _ = fs::remove_file(destination);
        bail!(
            "{} changed while storing the object: expected {size} bytes, read {written}",
            source.display()
        );
    }
    let digest = format!("{:x}", hasher.finalize());
    if digest != sha256 {
        let _ = fs::remove_file(destination);
        bail!(
            "hash mismatch while storing {}: expected {sha256}, got {digest}",
            source.display()
        );
    }
    Ok(())
}

/// After a download has verified a file, make the object store the primary
/// copy and leave the target as a hardlink to it. The object is created with a
/// hardlink when possible, so no bytes are rewritten. Replacing an existing
/// target is best-effort: a file in use stays independent and the post-lock
/// ingest can still copy it. Returns true when target and object are linked.
pub fn link_verified_target(root: &Path, target: &Path, sha256: &str, size: u64) -> Result<bool> {
    let sha = normalize_sha256(sha256)
        .with_context(|| format!("invalid SHA-256 for {}", target.display()))?;
    let object = object_path(root, &sha).context("invalid object path")?;
    if !target.is_file() {
        return Ok(false);
    }
    let existing = fs::metadata(&object).ok();
    match existing {
        Some(meta) if meta.is_file() && meta.len() == size => relink_target(&object, target),
        Some(_) => {
            fs::remove_file(&object)
                .with_context(|| format!("removing invalid object {}", object.display()))?;
            link_object(&object, target)
        }
        None => link_object(&object, target),
    }
}

fn link_object(object: &Path, target: &Path) -> Result<bool> {
    if let Some(parent) = object.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    match fs::hard_link(target, object) {
        Ok(()) => Ok(true),
        Err(err) => {
            // A store on another filesystem or a policy that forbids hardlinks
            // is a fallback, not a failed download.
            tracing::debug!(
                target = %target.display(),
                "object hardlink failed, target stays independent: {err}"
            );
            Ok(false)
        }
    }
}

fn relink_target(object: &Path, target: &Path) -> Result<bool> {
    let name = target
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let temp = target.with_file_name(format!(".{name}.arca-object-{}", std::process::id()));
    let backup = target.with_file_name(format!(".{name}.arca-old-{stamp}"));
    let _ = fs::remove_file(&temp);
    if let Err(err) = fs::hard_link(object, &temp) {
        tracing::debug!(
            target = %target.display(),
            "object relink skipped: {err}"
        );
        return Ok(false);
    }
    if let Err(err) = fs::rename(target, &backup) {
        let _ = fs::remove_file(&temp);
        tracing::debug!(
            target = %target.display(),
            "target is in use, relink skipped: {err}"
        );
        return Ok(false);
    }
    match fs::rename(&temp, target) {
        Ok(()) => {
            let _ = fs::remove_file(&backup);
            Ok(true)
        }
        Err(err) => {
            let _ = fs::remove_file(&temp);
            let restore = fs::rename(&backup, target);
            if restore.is_err() {
                return Err(err).with_context(|| {
                    format!(
                        "relinking {} failed and the old target is at {}",
                        target.display(),
                        backup.display()
                    )
                });
            }
            Ok(false)
        }
    }
}

/// Restore a missing target file from its object. Returns true when the target
/// was materialized.
fn materialize(root: &Path, sha256: &str, destination: &Path, hardlink: bool) -> Result<bool> {
    let sha = normalize_sha256(sha256).context("invalid SHA-256")?;
    let object = object_path(root, &sha).context("invalid object path")?;
    if !object.is_file() {
        return Ok(false);
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let temp = destination.with_file_name(format!(
        ".{}.arca-object-{}",
        destination
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".to_string()),
        std::process::id()
    ));
    let _ = fs::remove_file(&temp);
    let linked = hardlink && fs::hard_link(&object, &temp).is_ok();
    if !linked {
        let size = fs::metadata(&object)
            .with_context(|| format!("reading {}", object.display()))?
            .len();
        copy_verified(&object, &temp, &sha, size)?;
    }
    fs::rename(&temp, destination).with_context(|| {
        format!(
            "materializing {} from {}",
            destination.display(),
            object.display()
        )
    })?;
    Ok(true)
}

/// Store the files of one completed lock and repair a target file that is
/// missing when its object is already present. Individual files never abort
/// the whole ingest: warnings are reported to the caller.
pub fn ingest_lock(root: &Path, lock: &Lock, hardlink: bool) -> IngestReport {
    let mut report = IngestReport::default();
    let target_root = if lock.target.trim().is_empty() {
        root.to_path_buf()
    } else {
        let Some(path) = target_path(root, &lock.target) else {
            report.warnings.push(format!(
                "unsafe target in lock {}: {}",
                lock.id, lock.target
            ));
            report.files = lock.files.len();
            report.skipped = lock.files.len();
            return report;
        };
        path
    };
    let mode = if hardlink {
        StoreMode::Hardlink
    } else {
        StoreMode::Copy
    };
    for file in &lock.files {
        report.files += 1;
        let Some(target) = target_path(&target_root, &file.path) else {
            report.skipped += 1;
            report
                .warnings
                .push(format!("unsafe path in lock: {}", file.path));
            continue;
        };
        let Some(sha) = normalize_sha256(&file.sha256) else {
            report.skipped += 1;
            report
                .warnings
                .push(format!("missing or invalid SHA-256 for {}", file.path));
            continue;
        };
        if target.is_file() {
            let size = fs::metadata(&target).map(|meta| meta.len()).unwrap_or(0);
            if size != file.size {
                report.skipped += 1;
                report.warnings.push(format!(
                    "{} has {} bytes, the lock expects {}: object not stored",
                    file.path, size, file.size
                ));
                continue;
            }
            match ensure_object(root, &target, &sha, file.size, mode) {
                Ok((created, copied, bytes)) => {
                    if created {
                        report.objects_added += 1;
                        report.bytes = report.bytes.saturating_add(bytes);
                        if copied {
                            report.copied_objects += 1;
                        }
                    } else {
                        report.objects_reused += 1;
                    }
                }
                Err(err) => {
                    report.skipped += 1;
                    report
                        .warnings
                        .push(format!("{} not stored: {err:#}", file.path));
                }
            }
            continue;
        }
        if !target.is_file() && crate::hf::part_path(&target).exists() {
            report.skipped += 1;
            report.warnings.push(format!(
                "{} is being downloaded (.arca-part present): not restored",
                file.path
            ));
            continue;
        }
        match materialize(root, &sha, &target, hardlink) {
            Ok(true) => report.materialized += 1,
            Ok(false) => {
                report.skipped += 1;
                report.warnings.push(format!(
                    "{} is missing and its object is not stored",
                    file.path
                ));
            }
            Err(err) => {
                report.skipped += 1;
                report
                    .warnings
                    .push(format!("{} not materialized: {err:#}", file.path));
            }
        }
    }
    report
}

/// Store every lock on a writable volume and audit the result.
pub fn ingest_volume(volume: &VolumeConfig) -> Result<IngestReport> {
    if volume.read_only {
        bail!(
            "volume {} is read-only; objects cannot be stored",
            volume.id
        );
    }
    let locks = Lock::load_all(&volume.root)?;
    let descriptors = crate::release::ReleaseSet::load(&volume.root);
    let mut report = IngestReport {
        volume: volume.id.clone(),
        ..IngestReport::default()
    };
    for (artifact, lock) in &locks {
        let external = descriptors
            .descriptors
            .get(artifact)
            .map(|list| {
                list.iter()
                    .any(|descriptor| descriptor.materialization.mode == "external")
            })
            .unwrap_or(false);
        let hardlink = lock.repo_type != "git" && !external;
        let one = ingest_lock(&volume.root, lock, hardlink);
        report.locks += 1;
        report.files += one.files;
        report.objects_added += one.objects_added;
        report.objects_reused += one.objects_reused;
        report.materialized += one.materialized;
        report.copied_objects += one.copied_objects;
        report.bytes = report.bytes.saturating_add(one.bytes);
        report.skipped += one.skipped;
        report.warnings.extend(one.warnings);
    }
    let entry = json!({
        "at": archive::now_iso(),
        "action": "objects.ingest",
        "volume": volume.id,
        "locks": report.locks,
        "objects_added": report.objects_added,
        "objects_reused": report.objects_reused,
        "materialized": report.materialized,
        "bytes": report.bytes,
        "skipped": report.skipped,
        "actor": "admin",
    });
    if let Err(err) = crate::release::append_audit(&volume.root, entry) {
        report.warnings.push(format!("audit not written: {err:#}"));
    }
    Ok(report)
}

fn scan_objects(root: &Path) -> Vec<(String, PathBuf, u64)> {
    let objects = root.join("00_meta").join("objects").join("sha256");
    let Ok(fanout) = fs::read_dir(&objects) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for dir in fanout.flatten() {
        let path = dir.path();
        if !path.is_dir() {
            continue;
        }
        let prefix = dir.file_name().to_string_lossy().to_ascii_lowercase();
        if prefix.len() != 2 || !prefix.chars().all(|ch| ch.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.path();
            if !file.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let Some(sha) = normalize_sha256(&name) else {
                continue;
            };
            if !sha.starts_with(&prefix) {
                continue;
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            found.push((sha, file, size));
        }
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    found
}

fn is_recent(path: &Path) -> bool {
    let Ok(modified) = fs::metadata(path).and_then(|meta| meta.modified()) else {
        return true;
    };
    SystemTime::now()
        .duration_since(modified)
        .map(|age| age < GC_MIN_AGE)
        .unwrap_or(true)
}

/// Collect unreferenced objects. A lock and an available release descriptor
/// pin every hash they list; a metadata-only descriptor does not. Preview is
/// read-only and apply refuses a read-only volume.
pub fn gc_volume(volume: &VolumeConfig, apply: bool) -> Result<GcReport> {
    if apply && volume.read_only {
        bail!(
            "volume {} is read-only; objects cannot be collected",
            volume.id
        );
    }
    let mut live: BTreeSet<String> = BTreeSet::new();
    for lock in Lock::load_all(&volume.root)?.values() {
        for file in &lock.files {
            if let Some(sha) = normalize_sha256(&file.sha256) {
                live.insert(sha);
            }
        }
    }
    let mut pinned: BTreeSet<String> = BTreeSet::new();
    let descriptors = crate::release::ReleaseSet::load(&volume.root);
    for list in descriptors.descriptors.values() {
        for descriptor in list {
            if !descriptor.available {
                continue;
            }
            for file in &descriptor.files {
                if let Some(sha) = normalize_sha256(&file.sha256) {
                    pinned.insert(sha);
                }
            }
        }
    }
    let mut report = GcReport {
        volume: volume.id.clone(),
        read_only: volume.read_only,
        apply,
        ..GcReport::default()
    };
    for warning in descriptors.warnings {
        report.warnings.push(warning);
    }
    let objects = scan_objects(&volume.root);
    report.objects = objects.len();
    for (sha, path, size) in objects {
        if live.contains(&sha) {
            report.live += 1;
            continue;
        }
        if pinned.contains(&sha) {
            report.pinned += 1;
            continue;
        }
        if is_recent(&path) {
            report.recent += 1;
            continue;
        }
        report.unreferenced += 1;
        report.reclaimable_bytes = report.reclaimable_bytes.saturating_add(size);
        if report.entries.len() < MAX_GC_ENTRIES {
            report.entries.push(GcEntry {
                sha256: sha.clone(),
                size,
            });
        } else {
            report.truncated = true;
        }
        if apply {
            match fs::remove_file(&path) {
                Ok(()) => {
                    report.deleted += 1;
                    report.deleted_bytes = report.deleted_bytes.saturating_add(size);
                }
                Err(err) => report
                    .warnings
                    .push(format!("{} not removed: {err:#}", path.display())),
            }
        }
    }
    if apply {
        let entry = json!({
            "at": archive::now_iso(),
            "action": "objects.gc",
            "volume": volume.id,
            "objects": report.objects,
            "live": report.live,
            "pinned": report.pinned,
            "recent": report.recent,
            "deleted": report.deleted,
            "deleted_bytes": report.deleted_bytes,
            "actor": "admin",
        });
        if let Err(err) = crate::release::append_audit(&volume.root, entry) {
            report.warnings.push(format!("audit not written: {err:#}"));
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-blob-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_file(root: &Path, relative: &str, data: &[u8]) -> archive::FileEntry {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, data).unwrap();
        let digest = Sha256::digest(data);
        archive::FileEntry {
            path: relative.to_string(),
            size: data.len() as u64,
            sha256: digest.iter().map(|byte| format!("{byte:02x}")).collect(),
        }
    }

    fn target_entry(root: &Path, relative: &str, data: &[u8]) -> archive::FileEntry {
        let mut entry = write_file(root, &format!("01_modelli/demo/{relative}"), data);
        entry.path = relative.to_string();
        entry
    }

    fn store_orphan(root: &Path, relative: &str, data: &[u8]) -> String {
        let entry = write_file(root, relative, data);
        let path = root.join(relative);
        ensure_object(root, &path, &entry.sha256, entry.size, StoreMode::Hardlink).unwrap();
        entry.sha256
    }

    fn lock_with(files: Vec<archive::FileEntry>) -> Lock {
        Lock {
            id: "demo".to_string(),
            repo: "org/demo".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-02T03:04:05+00:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/demo".to_string(),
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

    #[test]
    fn objects_are_stored_once_and_reused() {
        let root = temp_root("store");
        let entry = target_entry(&root, "model.gguf", b"hello object");
        let lock = lock_with(vec![entry]);
        let first = ingest_lock(&root, &lock, true);
        assert_eq!(first.objects_added, 1);
        assert_eq!(first.objects_reused, 0);
        let object = object_path(&root, &lock.files[0].sha256).unwrap();
        assert!(object.is_file());
        assert_eq!(fs::read(&object).unwrap(), b"hello object");
        let second = ingest_lock(&root, &lock, true);
        assert_eq!(second.objects_added, 0);
        assert_eq!(second.objects_reused, 1);
    }

    #[test]
    fn a_missing_target_is_materialized_from_its_object() {
        let root = temp_root("materialize");
        let entry = target_entry(&root, "model.gguf", b"weights");
        let lock = lock_with(vec![entry]);
        ingest_lock(&root, &lock, true);
        fs::remove_file(root.join("01_modelli/demo/model.gguf")).unwrap();
        let repaired = ingest_lock(&root, &lock, true);
        assert_eq!(repaired.materialized, 1);
        assert_eq!(
            fs::read(root.join("01_modelli/demo/model.gguf")).unwrap(),
            b"weights"
        );
    }

    #[test]
    fn copy_mode_verifies_and_stores_the_content() {
        let root = temp_root("copy");
        let entry = target_entry(&root, "file.bin", b"copy me");
        let lock = lock_with(vec![entry]);
        let report = ingest_lock(&root, &lock, false);
        assert_eq!(report.objects_added, 1);
        assert_eq!(report.copied_objects, 1);
        let object = object_path(&root, &lock.files[0].sha256).unwrap();
        assert_eq!(fs::read(&object).unwrap(), b"copy me");
    }

    #[test]
    fn a_verified_download_becomes_the_object_link() {
        let root = temp_root("download-link");
        let entry = target_entry(&root, "model.gguf", b"verified download");
        let target = root.join("01_modelli/demo/model.gguf");
        assert!(link_verified_target(&root, &target, &entry.sha256, entry.size).unwrap());
        let object = object_path(&root, &entry.sha256).unwrap();
        assert_eq!(fs::read(&object).unwrap(), b"verified download");
        // A repeated download of the same content is idempotent and keeps the
        // bytes readable through the object after the target is removed.
        assert!(link_verified_target(&root, &target, &entry.sha256, entry.size).unwrap());
        fs::remove_file(&target).unwrap();
        assert_eq!(fs::read(&object).unwrap(), b"verified download");
        assert!(!link_verified_target(&root, &target, &entry.sha256, entry.size).unwrap());
    }

    #[test]
    fn a_corrupt_existing_object_is_replaced_from_the_verified_target() {
        let root = temp_root("download-replace");
        let entry = target_entry(&root, "model.gguf", b"right bytes");
        let target = root.join("01_modelli/demo/model.gguf");
        let object = object_path(&root, &entry.sha256).unwrap();
        fs::create_dir_all(object.parent().unwrap()).unwrap();
        fs::write(&object, b"short").unwrap();
        assert!(link_verified_target(&root, &target, &entry.sha256, entry.size).unwrap());
        assert_eq!(fs::read(&object).unwrap(), b"right bytes");
    }

    #[test]
    fn a_partial_download_is_not_overwritten_by_a_restore() {
        let root = temp_root("partial");
        let entry = target_entry(&root, "model.gguf", b"old content");
        let lock = lock_with(vec![entry]);
        ingest_lock(&root, &lock, true);
        let target = root.join("01_modelli/demo/model.gguf");
        fs::remove_file(&target).unwrap();
        let part = crate::hf::part_path(&target);
        fs::write(&part, b"partial download").unwrap();
        let report = ingest_lock(&root, &lock, true);
        assert_eq!(report.materialized, 0);
        assert_eq!(report.skipped, 1);
        assert!(!target.exists());
        assert_eq!(fs::read(&part).unwrap(), b"partial download");
    }

    #[test]
    fn gc_keeps_locks_and_available_descriptors_and_refuses_read_only_apply() {
        let root = temp_root("gc");
        let entry = target_entry(&root, "model.gguf", b"live");
        let mut lock = lock_with(vec![entry]);
        lock.write(&root).unwrap();
        ingest_lock(&root, &lock, true);
        let orphan_sha = store_orphan(&root, "elsewhere/orphan.bin", b"orphan bytes");
        let object = object_path(&root, &orphan_sha).unwrap();
        assert!(object.exists());
        let volume = VolumeConfig {
            id: "main".to_string(),
            root: root.clone(),
            read_only: false,
        };
        let preview = gc_volume(&volume, false).unwrap();
        assert_eq!(preview.objects, 2);
        assert_eq!(preview.live, 1);
        assert_eq!(preview.recent, 1, "a fresh orphan is protected by age");
        assert!(object.exists());
        let read_only = VolumeConfig {
            read_only: true,
            ..volume
        };
        assert!(gc_volume(&read_only, true)
            .unwrap_err()
            .to_string()
            .contains("read-only"));
    }

    #[test]
    fn gc_apply_removes_old_orphans_and_audits() {
        let root = temp_root("gc-apply");
        let entry = target_entry(&root, "model.gguf", b"live");
        let mut lock = lock_with(vec![entry]);
        lock.write(&root).unwrap();
        ingest_lock(&root, &lock, true);
        let orphan_sha = store_orphan(&root, "elsewhere/orphan.bin", b"orphan bytes");
        let object = object_path(&root, &orphan_sha).unwrap();
        let old = SystemTime::now() - Duration::from_secs(7200);
        let file = fs::File::options().write(true).open(&object).unwrap();
        file.set_modified(old).unwrap();
        let volume = VolumeConfig {
            id: "main".to_string(),
            root: root.clone(),
            read_only: false,
        };
        let report = gc_volume(&volume, true).unwrap();
        assert_eq!(report.deleted, 1);
        assert!(!object.exists());
        assert!(root.join("00_meta/audit.jsonl").exists());
    }
}
