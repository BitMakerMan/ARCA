use crate::archive::{self, Lock};
use crate::release::{self, ReleaseDescriptor, ReleaseMeta, ReleaseSet};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SnapshotOutcome {
    pub release: String,
    pub target: String,
    pub files: usize,
    pub bytes: u64,
    pub copied: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PruneReport {
    pub volume: String,
    pub artifact: String,
    pub apply: bool,
    /// Number of historical releases the window allows, excluding the
    /// current one.
    pub keep: usize,
    /// Available releases inside the window (or pinned) that stay.
    pub kept: usize,
    pub pinned: usize,
    /// Releases beyond the window. Preview reports them without changing
    /// anything; apply also counts them here.
    pub candidates: usize,
    /// Releases actually turned into metadata-only entries.
    pub removed: usize,
    pub snapshot_dirs_removed: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn snapshot_target(artifact: &str, release: &str) -> String {
    format!(
        "00_meta/snapshots/{}/{}",
        release::artifact_key(artifact),
        release::release_key(release)
    )
}

fn same_path(left: &str, right: &str) -> bool {
    left.replace('\\', "/").trim_end_matches('/') == right.replace('\\', "/").trim_end_matches('/')
}

/// Hardlink or copy the current target before an update overwrites it, then
/// write a descriptor whose materialization points at the snapshot. The caller
/// chooses retention; this function never moves the live target.
pub fn snapshot_before_update(
    root: &Path,
    volume: &str,
    lock: &Lock,
    kind: &str,
    meta: &ReleaseMeta,
    hardlink: bool,
) -> Result<Option<SnapshotOutcome>> {
    if lock.files.is_empty() {
        return Ok(None);
    }
    let mut descriptor = release::descriptor_for_lock(lock, kind, volume, meta, "snapshot", "");
    let release = descriptor.release.clone();
    descriptor.pinned = release::ReleaseSet::load(root)
        .descriptors
        .get(&lock.id)
        .and_then(|list| list.iter().find(|entry| entry.release == release))
        .map(|entry| entry.pinned)
        .unwrap_or(false);
    let target_rel = snapshot_target(&lock.id, &release);
    let snapshot_dir = root.join(&target_rel);
    let existed = snapshot_dir.exists();
    if !existed {
        fs::create_dir_all(&snapshot_dir)
            .with_context(|| format!("creating snapshot {}", snapshot_dir.display()))?;
    }
    let mut copied = 0usize;
    let mut bytes = 0u64;
    let mut created: Vec<PathBuf> = Vec::new();
    let outcome = (|| -> Result<()> {
        let target_root = crate::engine::safe_join(root, &lock.target)?;
        for file in &lock.files {
            let source = crate::engine::safe_join(&target_root, &file.path)?;
            let destination = crate::engine::safe_join(&snapshot_dir, &file.path)?;
            if destination.exists() {
                let size = fs::metadata(&destination)
                    .map(|meta| meta.len())
                    .unwrap_or_default();
                if size == file.size {
                    continue;
                }
                fs::remove_file(&destination).with_context(|| {
                    format!("removing invalid snapshot file {}", destination.display())
                })?;
            }
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            if !source.is_file() {
                anyhow::bail!(
                    "cannot snapshot {}: source {} is missing",
                    file.path,
                    source.display()
                );
            }
            let stored: Result<()> = if hardlink {
                match fs::hard_link(&source, &destination) {
                    Ok(()) => Ok(()),
                    Err(_) => blob_copy(&source, &destination, &file.sha256, file.size),
                }
            } else {
                copied += 1;
                blob_copy(&source, &destination, &file.sha256, file.size)
            };
            if let Err(err) = stored {
                let _ = fs::remove_file(&destination);
                return Err(err).with_context(|| {
                    format!("snapshot {} -> {}", source.display(), destination.display())
                });
            }
            created.push(destination);
            bytes = bytes.saturating_add(file.size);
        }
        descriptor.materialization.target = target_rel.clone();
        release::write_descriptor(root, &descriptor, true)?;
        Ok(())
    })();
    if let Err(err) = outcome {
        for path in created {
            let _ = fs::remove_file(path);
        }
        if !existed {
            let _ = fs::remove_dir_all(&snapshot_dir);
            if let Some(parent) = snapshot_dir.parent() {
                // Only succeeds when the artifact directory is empty.
                let _ = fs::remove_dir(parent);
            }
        }
        return Err(err);
    }
    let entry = json!({
        "at": archive::now_iso(),
        "action": "release.snapshot",
        "artifact": lock.id,
        "release": release,
        "volume": volume,
        "target": target_rel,
        "files": lock.files.len(),
        "bytes": bytes,
        "copied_files": copied,
    });
    if let Err(err) = release::append_audit(root, entry) {
        tracing::warn!(artifact = %lock.id, "snapshot audit not written: {err:#}");
    }
    Ok(Some(SnapshotOutcome {
        release,
        target: target_rel,
        files: lock.files.len(),
        bytes,
        copied,
    }))
}

/// Remove a snapshot that turned out to be unnecessary, for example when a
/// forced re-download produced the same release ID. Only the canonical
/// snapshot path is touched and only when no descriptor claims it.
pub fn discard_snapshot(root: &Path, artifact: &str, release: &str) -> Result<bool> {
    let expected = snapshot_target(artifact, release);
    let set = ReleaseSet::load(root);
    let claimed = set
        .descriptors
        .get(artifact)
        .map(|list| {
            list.iter().any(|descriptor| {
                descriptor.release == release
                    && same_path(&descriptor.materialization.target, &expected)
            })
        })
        .unwrap_or(false);
    if claimed {
        return Ok(false);
    }
    let path = root.join(&expected);
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&path).with_context(|| format!("removing snapshot {}", path.display()))?;
    Ok(true)
}

/// Pin or unpin a release descriptor. Pinned releases survive retention
/// pruning; pinning never changes availability or content.
pub fn set_pinned(
    root: &Path,
    volume: &str,
    artifact: &str,
    release: &str,
    pinned: bool,
) -> Result<ReleaseDescriptor> {
    let mut descriptor = release::ReleaseSet::load(root)
        .descriptors
        .get(artifact)
        .and_then(|list| list.iter().find(|entry| entry.release == release))
        .cloned()
        .with_context(|| format!("release {release} for {artifact} not found"))?;
    if !descriptor.materialization.volume.trim().is_empty()
        && descriptor.materialization.volume != volume
    {
        anyhow::bail!(
            "release {release} belongs to volume {}",
            descriptor.materialization.volume
        );
    }
    if pinned && !descriptor.available {
        anyhow::bail!("release {release} is metadata-only and cannot be pinned");
    }
    descriptor.pinned = pinned;
    release::write_descriptor(root, &descriptor, true)?;
    if let Err(err) = release::append_audit(
        root,
        json!({
            "at": archive::now_iso(),
            "action": if pinned { "release.pin" } else { "release.unpin" },
            "artifact": artifact,
            "release": release,
            "volume": volume,
        }),
    ) {
        tracing::warn!(artifact = %artifact, "pin audit not written: {err:#}");
    }
    Ok(descriptor)
}

fn blob_copy(source: &Path, destination: &Path, sha256: &str, size: u64) -> Result<()> {
    let temp = destination.with_file_name(format!(
        ".{}.arca-snapshot-{}",
        destination
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".to_string()),
        std::process::id()
    ));
    let _ = fs::remove_file(&temp);
    let result = crate::blob::copy_verified(source, &temp, &sha256.to_ascii_lowercase(), size)
        .and_then(|()| {
            fs::rename(&temp, destination).with_context(|| {
                format!(
                    "moving snapshot {} to {}",
                    temp.display(),
                    destination.display()
                )
            })
        });
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn remove_snapshot_dir(root: &Path, descriptor: &ReleaseDescriptor) -> (bool, Vec<String>) {
    let mut warnings = Vec::new();
    let expected = snapshot_target(&descriptor.artifact, &descriptor.release);
    if !same_path(&descriptor.materialization.target, &expected) {
        if descriptor.materialization.mode == "snapshot" {
            warnings.push(format!(
                "release {} has a snapshot target outside the expected path; left in place",
                descriptor.release
            ));
        }
        return (false, warnings);
    }
    let path = root.join(&expected);
    if !path.exists() {
        return (false, warnings);
    }
    match fs::remove_dir_all(&path) {
        Ok(()) => (true, warnings),
        Err(err) => {
            warnings.push(format!("snapshot {} not removed: {err:#}", path.display()));
            (false, warnings)
        }
    }
}

/// Keep the current release plus `keep` historical available releases. With
/// `apply` false nothing is written or deleted; the report names the
/// candidates. Apply turns older descriptors into metadata-only entries and
/// removes their snapshot directory.
pub fn prune(
    root: &Path,
    volume: &str,
    artifact: &str,
    keep: usize,
    apply: bool,
) -> Result<PruneReport> {
    let set = ReleaseSet::load(root);
    let mut report = PruneReport {
        volume: volume.to_string(),
        artifact: artifact.to_string(),
        apply,
        keep,
        ..PruneReport::default()
    };
    report.warnings.extend(set.warnings.iter().cloned());
    let mut available: Vec<ReleaseDescriptor> = set
        .descriptors
        .get(artifact)
        .map(|list| {
            list.iter()
                .filter(|descriptor| descriptor.available)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    available.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.release.cmp(&left.release))
    });
    let retain = keep.saturating_add(1);
    report.pinned = available
        .iter()
        .filter(|descriptor| descriptor.pinned)
        .count();
    let mut kept = 0usize;
    for mut descriptor in available {
        if descriptor.pinned {
            // Pinning does not consume a retention slot: it is a promise that
            // this release stays, not a request to keep fewer recent ones.
            continue;
        }
        if kept < retain {
            kept += 1;
            continue;
        }
        report.candidates += 1;
        if !apply {
            continue;
        }
        let (removed_dir, mut warnings) = remove_snapshot_dir(root, &descriptor);
        if removed_dir {
            report.snapshot_dirs_removed += 1;
        }
        report.warnings.append(&mut warnings);
        descriptor.available = false;
        descriptor.materialization.mode = "metadata".to_string();
        let note =
            format!("retention keeps {retain} available release(s); this snapshot was released");
        if !descriptor.warnings.contains(&note) {
            descriptor.warnings.push(note);
        }
        if let Err(err) = release::write_descriptor(root, &descriptor, true) {
            report.warnings.push(format!(
                "release {} not marked metadata-only: {err:#}",
                descriptor.release
            ));
            continue;
        }
        report.removed += 1;
    }
    report.kept = kept.saturating_add(report.pinned);
    if report.removed > 0 {
        let entry = json!({
            "at": archive::now_iso(),
            "action": "release.prune",
            "artifact": artifact,
            "volume": volume,
            "kept": report.kept,
            "removed": report.removed,
            "snapshot_dirs_removed": report.snapshot_dirs_removed,
        });
        if let Err(err) = release::append_audit(root, entry) {
            report
                .warnings
                .push(format!("prune audit not written: {err:#}"));
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::FileEntry;
    use sha2::{Digest, Sha256};

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-retention-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_file(root: &Path, relative: &str, data: &[u8]) -> FileEntry {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, data).unwrap();
        let digest = Sha256::digest(data);
        FileEntry {
            path: relative.to_string(),
            size: data.len() as u64,
            sha256: digest.iter().map(|byte| format!("{byte:02x}")).collect(),
        }
    }

    fn write_target(root: &Path, target: &str, name: &str, data: &[u8]) -> FileEntry {
        let mut entry = write_file(root, &format!("{target}/{name}"), data);
        entry.path = name.to_string();
        entry
    }

    /// Replace through a temporary file, like the downloader: an in-place
    /// write would also modify a hardlinked snapshot.
    fn replace_target(root: &Path, target: &str, name: &str, data: &[u8]) -> FileEntry {
        let temp = format!("{target}/.{name}.staging");
        let entry = write_file(root, &temp, data);
        fs::rename(root.join(&temp), root.join(target).join(name)).unwrap();
        FileEntry {
            path: name.to_string(),
            ..entry
        }
    }

    fn lock(id: &str, commit: &str, target: &str, files: Vec<FileEntry>) -> Lock {
        Lock {
            id: id.to_string(),
            repo: "org/demo".to_string(),
            repo_type: "model".to_string(),
            commit: commit.to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: String::new(),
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

    fn meta() -> ReleaseMeta {
        ReleaseMeta {
            source_type: "huggingface".to_string(),
            ..ReleaseMeta::default()
        }
    }

    #[test]
    fn snapshot_keeps_the_old_bytes_when_the_target_is_replaced() {
        let root = temp_root("snapshot");
        let entry = write_target(&root, "01_modelli/demo", "model.gguf", b"old bytes");
        let lock = lock("demo", "abc123", "01_modelli/demo", vec![entry]);
        let outcome = snapshot_before_update(&root, "main", &lock, "model", &meta(), true)
            .unwrap()
            .expect("snapshot");
        assert_eq!(outcome.files, 1);
        let snapshot = root.join(&outcome.target).join("model.gguf");
        assert_eq!(fs::read(&snapshot).unwrap(), b"old bytes");
        // A real update writes a temporary file and renames it over the target,
        // leaving the hardlinked snapshot inode untouched.
        let replacement = root.join("01_modelli/demo/.new");
        fs::write(&replacement, b"new bytes").unwrap();
        fs::rename(&replacement, root.join("01_modelli/demo/model.gguf")).unwrap();
        assert_eq!(fs::read(&snapshot).unwrap(), b"old bytes");
        let descriptor = release::ReleaseSet::load(&root)
            .descriptors
            .get("demo")
            .unwrap()[0]
            .clone();
        assert!(descriptor.available);
        assert_eq!(descriptor.materialization.mode, "snapshot");
        assert_eq!(descriptor.materialization.target, outcome.target);
    }

    #[test]
    fn a_copy_snapshot_survives_an_in_place_edit() {
        let root = temp_root("copy-snapshot");
        let entry = write_target(&root, "03_software/repo", "file.txt", b"old text");
        let lock = lock("repo", "abc123", "03_software/repo", vec![entry]);
        let outcome = snapshot_before_update(&root, "main", &lock, "git", &meta(), false)
            .unwrap()
            .expect("snapshot");
        assert_eq!(outcome.copied, 1);
        let snapshot = root.join(&outcome.target).join("file.txt");
        fs::write(root.join("03_software/repo/file.txt"), b"new text!").unwrap();
        assert_eq!(fs::read(&snapshot).unwrap(), b"old text");
    }

    #[test]
    fn prune_keeps_the_current_release_and_the_requested_history() {
        let root = temp_root("prune");
        let v1 = write_target(&root, "01_modelli/demo", "model.gguf", b"one");
        let lock1 = lock("demo", "c1", "01_modelli/demo", vec![v1]);
        snapshot_before_update(&root, "main", &lock1, "model", &meta(), true).unwrap();
        let v2 = replace_target(&root, "01_modelli/demo", "model.gguf", b"two");
        let lock2 = lock("demo", "c2", "01_modelli/demo", vec![v2]);
        release::publish_lock(&root, &lock2, "model", "main", &meta()).unwrap();
        snapshot_before_update(&root, "main", &lock2, "model", &meta(), true).unwrap();
        let v3 = replace_target(&root, "01_modelli/demo", "model.gguf", b"three");
        let lock3 = lock("demo", "c3", "01_modelli/demo", vec![v3]);
        release::publish_lock(&root, &lock3, "model", "main", &meta()).unwrap();

        let preview = prune(&root, "main", "demo", 1, false).unwrap();
        assert_eq!(preview.candidates, 1);
        assert_eq!(preview.removed, 0);
        assert!(root
            .join("00_meta/snapshots/demo")
            .join(release::release_key("c1"))
            .exists());
        let report = prune(&root, "main", "demo", 1, true).unwrap();
        assert_eq!(report.kept, 2);
        assert_eq!(report.removed, 1);
        assert_eq!(report.snapshot_dirs_removed, 1);
        let set = ReleaseSet::load(&root);
        let descriptors = set.descriptors.get("demo").unwrap();
        let one = descriptors.iter().find(|d| d.release == "c1").unwrap();
        let two = descriptors.iter().find(|d| d.release == "c2").unwrap();
        assert!(!one.available);
        assert_eq!(one.materialization.mode, "metadata");
        assert!(two.available);
        assert!(!root
            .join("00_meta/snapshots/demo")
            .join(release::release_key("c1"))
            .exists());
    }

    #[test]
    fn keep_for_prefers_the_artifact_override() {
        let config = crate::config::RegistryConfig {
            blob_store: false,
            keep_releases: 2,
            retention: vec![crate::config::ArtifactRetentionConfig {
                artifact: "demo".to_string(),
                keep: Some(5),
            }],
            ..Default::default()
        };
        assert_eq!(config.keep_for("demo"), 5);
        assert_eq!(config.keep_for("other"), 2);
    }

    #[test]
    fn failed_snapshot_does_not_claim_a_descriptor() {
        let root = temp_root("missing");
        let entry = FileEntry {
            path: "model.gguf".to_string(),
            size: 3,
            sha256: "a".repeat(64),
        };
        let lock = lock("demo", "c1", "01_modelli/demo", vec![entry]);
        assert!(snapshot_before_update(&root, "main", &lock, "model", &meta(), true).is_err());
        assert!(!root.join("00_meta/releases").exists());
        assert!(!root.join("00_meta/snapshots/demo").exists());
    }

    fn three_releases(root: &Path) -> (Lock, Lock, Lock) {
        let v1 = write_target(root, "01_modelli/demo", "model.gguf", b"one");
        let lock1 = lock("demo", "c1", "01_modelli/demo", vec![v1]);
        snapshot_before_update(root, "main", &lock1, "model", &meta(), true).unwrap();
        let v2 = replace_target(root, "01_modelli/demo", "model.gguf", b"two");
        let lock2 = lock("demo", "c2", "01_modelli/demo", vec![v2]);
        release::publish_lock(root, &lock2, "model", "main", &meta()).unwrap();
        snapshot_before_update(root, "main", &lock2, "model", &meta(), true).unwrap();
        let v3 = replace_target(root, "01_modelli/demo", "model.gguf", b"three");
        let lock3 = lock("demo", "c3", "01_modelli/demo", vec![v3]);
        release::publish_lock(root, &lock3, "model", "main", &meta()).unwrap();
        (lock1, lock2, lock3)
    }

    #[test]
    fn pinned_releases_survive_pruning_without_consuming_the_window() {
        let root = temp_root("pin");
        three_releases(&root);
        set_pinned(&root, "main", "demo", "c1", true).unwrap();
        let report = prune(&root, "main", "demo", 0, true).unwrap();
        assert_eq!(report.pinned, 1);
        assert_eq!(report.kept, 2);
        assert_eq!(report.removed, 1);
        let set = ReleaseSet::load(&root);
        let descriptors = set.descriptors.get("demo").unwrap();
        let one = descriptors.iter().find(|d| d.release == "c1").unwrap();
        let two = descriptors.iter().find(|d| d.release == "c2").unwrap();
        let three = descriptors.iter().find(|d| d.release == "c3").unwrap();
        assert!(one.available && one.pinned);
        assert!(root
            .join("00_meta/snapshots/demo")
            .join(release::release_key("c1"))
            .exists());
        assert!(!two.available);
        assert!(three.available);
        // Unpinning makes it eligible again on the next explicit prune.
        set_pinned(&root, "main", "demo", "c1", false).unwrap();
        let report = prune(&root, "main", "demo", 0, true).unwrap();
        assert_eq!(report.removed, 1);
        let one = ReleaseSet::load(&root)
            .descriptors
            .get("demo")
            .unwrap()
            .iter()
            .find(|d| d.release == "c1")
            .unwrap()
            .clone();
        assert!(!one.available);
    }

    #[test]
    fn a_metadata_only_release_cannot_be_pinned() {
        let root = temp_root("pin-metadata");
        three_releases(&root);
        prune(&root, "main", "demo", 0, true).unwrap();
        assert!(set_pinned(&root, "main", "demo", "c1", true).is_err());
    }

    #[test]
    fn an_unchanged_forced_update_reclaims_its_snapshot() {
        let root = temp_root("discard");
        let entry = write_target(&root, "01_modelli/demo", "model.gguf", b"same");
        let lock = lock("demo", "c1", "01_modelli/demo", vec![entry]);
        let outcome = snapshot_before_update(&root, "main", &lock, "model", &meta(), true)
            .unwrap()
            .unwrap();
        set_pinned(&root, "main", "demo", "c1", true).unwrap();
        // A forced re-download of identical content writes the same release.
        let published = release::publish_lock(&root, &lock, "model", "main", &meta()).unwrap();
        assert!(published.descriptor_written);
        assert!(published.descriptor.pinned);
        assert_eq!(published.descriptor.materialization.mode, "target");
        assert!(discard_snapshot(&root, "demo", &outcome.release).unwrap());
        assert!(!root.join(&outcome.target).exists());
        assert!(!discard_snapshot(&root, "demo", &outcome.release).unwrap());
    }
}
