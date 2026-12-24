use crate::archive::{safe_id, safe_relative, FileEntry, Lock, Manifest, ManifestItem};
use crate::config::Config;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportMode {
    /// Files stay where they are: the folder must already be inside the volume.
    Adopt,
    Copy,
    Hardlink,
    /// Moves files to the target and removes the source after verification.
    Move,
}

impl ImportMode {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "adopt" | "adotta" => Ok(Self::Adopt),
            "copy" | "copia" => Ok(Self::Copy),
            "hardlink" | "link" => Ok(Self::Hardlink),
            "move" | "sposta" => Ok(Self::Move),
            other => {
                bail!("unknown import mode: {other} (adopt, copy, hardlink, move)")
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Adopt => "adopt",
            Self::Copy => "copy",
            Self::Hardlink => "hardlink",
            Self::Move => "move",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImportOptions {
    pub volume: Option<String>,
    pub source: PathBuf,
    /// Relative to the volume. Required for copy/hardlink/move; for adopt
    /// it is derived from the folder's position inside the volume.
    pub target: Option<String>,
    pub id: String,
    pub kind: Option<String>,
    pub repo: Option<String>,
    pub tier: Option<String>,
    pub mode: ImportMode,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportPlan {
    pub volume: String,
    pub root: String,
    pub source: String,
    pub target: String,
    pub id: String,
    pub kind: String,
    pub repo: String,
    pub commit: String,
    pub revision: String,
    pub tier: String,
    pub mode: ImportMode,
    pub files: Vec<FileEntry>,
    pub total_bytes: u64,
    pub duplicate_of: Option<String>,
    pub existing_item: bool,
    pub config_path: String,
    /// Arca archive that contains the source, if the folder is inside
    /// another archive: with `move`, its locks would be left orphaned.
    pub source_archive: Option<String>,
    #[serde(skip)]
    pub root_path: PathBuf,
    #[serde(skip)]
    pub source_path: PathBuf,
    /// File length and mtime at hash time: move rechecks them
    /// before moving, so it does not move files changed after the preview.
    #[serde(skip)]
    pub fingerprints: std::collections::HashMap<String, (u64, i64)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportResult {
    pub id: String,
    pub target: String,
    pub mode: ImportMode,
    pub files: usize,
    pub bytes: u64,
    pub copied: usize,
    pub reused: usize,
    /// Files materialized from an existing content-addressed object instead
    /// of reading the import source again.
    pub object_sourced: usize,
    /// Files removed from the source in move mode.
    pub moved: usize,
    pub quarantined: Vec<String>,
    pub skipped_duplicate: Option<String>,
    pub lock_path: String,
    pub manifest_changed: bool,
    pub backup: Option<String>,
}

/// Progress for one import phase. It stays internal: jobs convert it into the
/// JSON `Progress` exposed by the admin API.
#[derive(Debug, Clone, Default)]
pub struct ImportProgress {
    /// `hash`, `check`, `copy`, `link`, `move`, `adopt`, `finalize`.
    pub phase: &'static str,
    pub path: String,
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// Prepares an import: reads the source, computes the SHA256 of each file and
/// compares the content with existing locks. Writes nothing.
pub fn plan_import(
    config: &Config,
    config_path: &Path,
    options: &ImportOptions,
) -> Result<ImportPlan> {
    plan_import_with(config, config_path, options, &|| false)
}

/// Like `plan_import`, but stops hashing when `cancelled()` becomes true.
pub fn plan_import_with(
    config: &Config,
    config_path: &Path,
    options: &ImportOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<ImportPlan> {
    plan_import_with_progress(config, config_path, options, cancelled, &|_| {})
}

/// Like `plan_import_with`, with progress reports while hashing.
pub fn plan_import_with_progress(
    config: &Config,
    config_path: &Path,
    options: &ImportOptions,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(ImportProgress),
) -> Result<ImportPlan> {
    let id = options.id.trim();
    if id.is_empty() {
        bail!("missing id");
    }
    if !safe_id(id) {
        bail!("invalid id: use only letters, numbers, dot, hyphen and underscore");
    }
    let kind = options
        .kind
        .clone()
        .unwrap_or_else(|| "manual".to_string())
        .trim()
        .to_ascii_lowercase();
    if !matches!(kind.as_str(), "model" | "dataset" | "git" | "manual") {
        bail!("unsupported kind: {kind} (model, dataset, git, manual)");
    }
    let volume_id = options
        .volume
        .clone()
        .or_else(|| config.volumes.first().map(|volume| volume.id.clone()))
        .context("no volume configured")?;
    let volume = config
        .volume(&volume_id)
        .with_context(|| format!("volume {volume_id} not configured"))?;
    if volume.read_only {
        bail!(
            "volume {} is read-only: enable writing in the configuration to import",
            volume.id
        );
    }
    let root = absolute(&volume.root);
    if !root.is_dir() {
        bail!("volume folder not accessible: {}", root.display());
    }
    let source = absolute(&options.source);
    if !source.is_dir() {
        bail!("source folder not accessible: {}", source.display());
    }
    if Manifest::path(&source).is_file() {
        bail!(
            "{} is already an Arca archive: use `arcad adopt` to add it as a volume",
            source.display()
        );
    }

    let (target, source_files) = match options.mode {
        ImportMode::Adopt => {
            let real_root = fs::canonicalize(&root).unwrap_or(root.clone());
            let real_source = fs::canonicalize(&source).unwrap_or(source.clone());
            let relative = real_source.strip_prefix(&real_root).with_context(|| {
                format!(
                    "in adopt mode the folder {} must be inside volume {}: use --mode copy or --mode hardlink to import it from outside",
                    source.display(),
                    root.display()
                )
            })?;
            let derived = normalize_relative(relative)?;
            if let Some(requested) = options.target.as_deref() {
                let requested = normalize_str(requested);
                if requested != derived {
                    bail!(
                        "in adopt mode the target must be {derived} (the folder is already there); got {requested}"
                    );
                }
            }
            (derived, real_source)
        }
        ImportMode::Copy | ImportMode::Hardlink | ImportMode::Move => {
            let requested = options
                .target
                .as_deref()
                .map(normalize_str)
                .filter(|value| !value.is_empty())
                .context("--target is required with --mode copy, hardlink or move")?;
            if !safe_relative(Path::new(&requested))
                || requested == "."
                || requested
                    .split('/')
                    .any(|part| part.is_empty() || part == ".")
            {
                bail!("unsafe target: {requested}");
            }
            if requested.split('/').next() == Some("00_meta") {
                bail!("reserved target: {requested}");
            }
            (requested, source.clone())
        }
    };

    if options.mode != ImportMode::Adopt {
        let target_abs = crate::engine::safe_join(&root, &target)?;
        let real_source = real_path(&source);
        let real_target = real_path(&target_abs);
        if real_target.starts_with(&real_source) {
            bail!(
                "target {} is inside the source {}: choose a target outside the imported folder",
                target_abs.display(),
                source.display()
            );
        }
        if let Some(partial) = find_partial(&target_abs) {
            bail!(
                "target contains an incomplete download ({}): stop the downloader before importing",
                partial.display()
            );
        }
    }

    let mut files: Vec<SourceFile> = Vec::new();
    walk(&source_files, &source_files, 0, &mut files)?;
    if let Some(partial) = files.iter().find(|file| is_partial(&file.relative)) {
        bail!(
            "source contains an incomplete download ({}): stop the downloader and retry",
            partial.relative
        );
    }
    if files.is_empty() {
        bail!("source contains no files: {}", source.display());
    }
    files.sort_by(|a, b| a.relative.cmp(&b.relative));

    let mut entries = Vec::with_capacity(files.len());
    let mut fingerprints = std::collections::HashMap::new();
    let mut total_bytes = 0u64;
    let mut expected_sizes = Vec::with_capacity(files.len());
    for file in &files {
        let meta = fs::metadata(&file.path)
            .with_context(|| format!("cannot read {}", file.path.display()))?;
        expected_sizes.push(meta.len());
        total_bytes = total_bytes.saturating_add(meta.len());
    }
    progress(ImportProgress {
        phase: "hash",
        path: String::new(),
        files_done: 0,
        files_total: files.len(),
        bytes_done: 0,
        bytes_total: total_bytes,
    });
    let mut bytes_hashed = 0u64;
    for (index, file) in files.iter().enumerate() {
        if cancelled() {
            bail!("import cancelled before completing file hashing");
        }
        let before = fs::metadata(&file.path)
            .with_context(|| format!("cannot read {}", file.path.display()))?;
        println!(
            "hash {}/{}: {} ({})",
            index + 1,
            files.len(),
            file.relative,
            crate::index::human_bytes(before.len())
        );
        let sha256 = crate::hf::hash_file_sync_with_progress(&file.path, |current| {
            progress(ImportProgress {
                phase: "hash",
                path: file.relative.clone(),
                files_done: index,
                files_total: files.len(),
                bytes_done: bytes_hashed.saturating_add(current.min(before.len())),
                bytes_total: total_bytes,
            });
        })?;
        let after = fs::metadata(&file.path)
            .with_context(|| format!("cannot re-read {}", file.path.display()))?;
        if before.len() != after.len() {
            bail!(
                "{} changed during import: retry when the download or copy has stopped",
                file.path.display()
            );
        }
        bytes_hashed = bytes_hashed.saturating_add(after.len());
        total_bytes = total_bytes
            .saturating_sub(expected_sizes[index])
            .saturating_add(after.len());
        fingerprints.insert(file.relative.clone(), (after.len(), modified_ms(&after)));
        entries.push(FileEntry {
            path: file.relative.clone(),
            size: after.len(),
            sha256,
        });
        progress(ImportProgress {
            phase: "hash",
            path: file.relative.clone(),
            files_done: index + 1,
            files_total: files.len(),
            bytes_done: bytes_hashed,
            bytes_total: total_bytes,
        });
    }

    let manifest = Manifest::load(&root)?;
    let errors = manifest.validate();
    if !errors.is_empty() {
        bail!("invalid manifest: {}", errors.join("; "));
    }
    let locks = Lock::load_all(&root)?;
    if let Some(existing) = locks.get(id) {
        if existing.target != target {
            bail!(
                "a lock {id} already exists for target {}: use another id or remove that lock",
                existing.target
            );
        }
    }

    let source_print = fingerprint(&entries);
    let duplicate_of = locks
        .iter()
        .filter(|(lock_id, _)| lock_id.as_str() != id)
        .find(|(_, lock)| fingerprint(&lock.files) == source_print)
        .map(|(lock_id, _)| lock_id.clone());
    if let Some(other) = &duplicate_of {
        println!("content identical to lock {other}: import will be skipped unless --force");
    }

    let existing_item = manifest.items.iter().any(|item| item.id == id);
    let destination_item = manifest.items.iter().find(|item| item.id == id);
    if let Some(item) = destination_item {
        if item.target != target {
            bail!(
                "the manifest already has item {id} with target {}: use another id or update the target from the Plan",
                item.target
            );
        }
    }
    let existing_lock = locks.get(id);
    let tier = options
        .tier
        .clone()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .or_else(|| destination_item.map(|item| item.tier.clone()))
        .unwrap_or_else(|| "core".to_string());
    if !matches!(tier.as_str(), "core" | "extended" | "optional") {
        bail!("unsupported tier: {tier} (core, extended, optional)");
    }

    let archive_root = enclosing_archive(&source);
    let inherited = archive_root
        .as_deref()
        .map(|archive| source_provenance(archive, &source))
        .unwrap_or_default();
    let repo = options
        .repo
        .clone()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| non_empty(&inherited.repo))
        .or_else(|| destination_item.map(|item| item.repo.clone()))
        .unwrap_or_default();
    if kind != "manual" && repo.is_empty() {
        bail!("repo required for kind {kind}: pass --repo or use kind manual");
    }
    let revision = non_empty(&inherited.revision)
        .or_else(|| {
            destination_item.and_then(|item| {
                item.revision
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            })
        })
        .or_else(|| {
            existing_lock
                .map(|lock| lock.revision_requested.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "main".to_string());
    let commit = non_empty(&inherited.commit)
        .or_else(|| {
            existing_lock
                .map(|lock| lock.commit.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_default();

    let source_archive = archive_root.map(|path| path.display().to_string());
    Ok(ImportPlan {
        volume: volume.id.clone(),
        root: root.display().to_string(),
        source: source.display().to_string(),
        target,
        id: id.to_string(),
        kind,
        repo,
        commit,
        revision,
        tier,
        mode: options.mode,
        files: entries,
        total_bytes,
        duplicate_of,
        existing_item,
        config_path: config_path.display().to_string(),
        source_archive,
        root_path: root,
        source_path: source,
        fingerprints,
    })
}

/// Applies the plan: copies or links files, writes the lock, updates the manifest.
/// The lock is written last: if present, the files are complete.
pub fn apply_import(config: &Config, plan: &ImportPlan, force: bool) -> Result<ImportResult> {
    apply_import_with(config, plan, force, &|| false)
}

/// Like `apply_import`, but checks `cancelled()` before every file. A
/// cancellation leaves already moved files in place and does not write the lock.
pub fn apply_import_with(
    config: &Config,
    plan: &ImportPlan,
    force: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<ImportResult> {
    apply_import_with_progress(config, plan, force, cancelled, &|_| {})
}

/// Like `apply_import_with`, with progress reports while copying and moving.
pub fn apply_import_with_progress(
    config: &Config,
    plan: &ImportPlan,
    force: bool,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(ImportProgress),
) -> Result<ImportResult> {
    let volume = config
        .volume(&plan.volume)
        .with_context(|| format!("volume {} not configured", plan.volume))?;
    if volume.read_only {
        bail!("volume {} is read-only", volume.id);
    }
    let prospective = prospective_lock(plan);
    let policy = crate::trust::TrustPolicy::from_config(config)
        .map_err(|error| anyhow::anyhow!("cannot load trust policy: {error}"))?;
    let store = crate::trust::TrustStore::load(config.state_dir())?;
    let manifest_item = Manifest::load(&plan.root_path)
        .ok()
        .and_then(|manifest| manifest.items.into_iter().find(|item| item.id == plan.id));
    let destination_sidecar = crate::trust::read_lock_sidecar(&plan.root_path, &plan.id);
    let source_archive_root = plan
        .source_archive
        .as_deref()
        .map(PathBuf::from)
        .filter(|root| root != &plan.root_path);
    let source_sidecar = source_archive_root
        .as_deref()
        .map(|root| crate::trust::read_lock_sidecar(root, &plan.id));
    let (sidecar, parse_error, sidecar_to_write) = match source_sidecar {
        Some(Ok(Some(sidecar))) => (Some(sidecar.clone()), None, Some(sidecar)),
        Some(Ok(None)) | None => match destination_sidecar {
            Ok(sidecar) => (sidecar, None, None),
            Err(error) => (None, Some(error.to_string()), None),
        },
        Some(Err(error)) => (None, Some(error.to_string()), None),
    };
    let outcome = policy.evaluate_with_sidecar(
        &plan.id,
        &prospective,
        manifest_item.as_ref(),
        sidecar.as_ref(),
        parse_error.as_deref(),
        crate::trust::TrustScope::Import,
        store.get(&plan.id),
        None,
    );
    if !outcome.allowed {
        let _ = crate::trust::record_denial(config.state_dir(), &outcome, "denied");
        return Err(crate::trust::TrustDenied { outcome }.into());
    }
    let phase = match plan.mode {
        ImportMode::Adopt => "adopt",
        ImportMode::Copy => "copy",
        ImportMode::Hardlink => "link",
        ImportMode::Move => "move",
    };
    progress(ImportProgress {
        phase,
        path: String::new(),
        files_done: 0,
        files_total: plan.files.len(),
        bytes_done: 0,
        bytes_total: plan.total_bytes,
    });
    if let Some(other) = &plan.duplicate_of {
        if !force {
            return Ok(ImportResult {
                id: plan.id.clone(),
                target: plan.target.clone(),
                mode: plan.mode,
                files: plan.files.len(),
                bytes: plan.total_bytes,
                copied: 0,
                reused: 0,
                object_sourced: 0,
                moved: 0,
                quarantined: Vec::new(),
                skipped_duplicate: Some(other.clone()),
                lock_path: String::new(),
                manifest_changed: false,
                backup: None,
            });
        }
    }

    let target_root = crate::engine::safe_join(&plan.root_path, &plan.target)?;
    if plan.mode != ImportMode::Adopt && target_root.exists() {
        if let Some(partial) = find_partial(&target_root) {
            bail!(
                "target contains an incomplete download ({}): stop the downloader before importing",
                partial.display()
            );
        }
    }
    let mut copied = 0usize;
    let mut reused = 0usize;
    let mut object_sourced = 0usize;
    let mut moved = 0usize;
    let mut quarantined = Vec::new();
    let mut done_bytes = 0u64;
    for (index, entry) in plan.files.iter().enumerate() {
        if cancelled() {
            bail!(
                "import cancelled: already moved files remain in place, the lock was not written"
            );
        }
        let phase = match plan.mode {
            ImportMode::Adopt => "adopt",
            ImportMode::Copy => "copy",
            ImportMode::Hardlink => "link",
            ImportMode::Move => "move",
        };
        let report_done = |done_bytes: u64, phase: &'static str| {
            progress(ImportProgress {
                phase,
                path: entry.path.clone(),
                files_done: index + 1,
                files_total: plan.files.len(),
                bytes_done: done_bytes,
                bytes_total: plan.total_bytes,
            });
        };
        let source_path = resolve_entry_source(plan, entry)?;
        let object_source = if config.registry.blob_store {
            existing_object(&plan.root_path, entry)
        } else {
            None
        };
        let destination = crate::engine::safe_join(&target_root, &entry.path)?;
        let mut on_bytes = |current: u64| {
            progress(ImportProgress {
                phase,
                path: entry.path.clone(),
                files_done: index,
                files_total: plan.files.len(),
                bytes_done: done_bytes.saturating_add(current.min(entry.size)),
                bytes_total: plan.total_bytes,
            });
        };
        if plan.mode == ImportMode::Adopt {
            // Files are already in place: only check they have not
            // changed since the preview, without re-reading them.
            let meta = fs::metadata(&source_path)
                .with_context(|| format!("missing file: {}", source_path.display()))?;
            if meta.len() != entry.size {
                bail!("{} changed after the preview: retry", source_path.display());
            }
            done_bytes = done_bytes.saturating_add(entry.size);
            report_done(done_bytes, phase);
            continue;
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        let mut destination_ready = false;
        if destination.exists() {
            let meta = fs::metadata(&destination)?;
            let matches = if meta.len() == entry.size {
                let current = done_bytes;
                let mut check_bytes = |value: u64| {
                    progress(ImportProgress {
                        phase: "check",
                        path: entry.path.clone(),
                        files_done: index,
                        files_total: plan.files.len(),
                        bytes_done: current.saturating_add(value.min(entry.size)),
                        bytes_total: plan.total_bytes,
                    });
                };
                crate::hf::hash_file_sync_with_progress(&destination, &mut check_bytes)?
                    == entry.sha256
            } else {
                false
            };
            if matches {
                reused += 1;
                destination_ready = true;
            } else {
                if !force {
                    bail!(
                        "{} already exists with different content: use --force to quarantine it",
                        destination.display()
                    );
                }
                let bad = quarantine(&destination)?;
                quarantined.push(bad.display().to_string());
            }
        }
        if destination_ready {
            if plan.mode == ImportMode::Move {
                // The target is already identical: remove the source only
                // after rechecking that it has not changed
                // since the preview.
                verify_fingerprint(plan, &source_path, entry)?;
                fs::remove_file(&source_path)
                    .with_context(|| format!("removal of {}", source_path.display()))?;
                moved += 1;
            }
            done_bytes = done_bytes.saturating_add(entry.size);
            report_done(done_bytes, phase);
            continue;
        }
        match plan.mode {
            ImportMode::Adopt => unreachable!(),
            ImportMode::Copy => {
                verify_fingerprint(plan, &source_path, entry)?;
                let read_from = object_source.as_deref().unwrap_or(&source_path);
                copy_verified_with(read_from, &destination, entry, &mut on_bytes)?;
                if object_source.is_some() {
                    object_sourced += 1;
                }
                copied += 1;
            }
            ImportMode::Hardlink => {
                verify_fingerprint(plan, &source_path, entry)?;
                let meta = fs::metadata(&source_path)?;
                if meta.len() != entry.size {
                    bail!("{} changed after the preview: retry", source_path.display());
                }
                let temp = temp_path(&destination);
                let _ = fs::remove_file(&temp);
                fs::hard_link(&source_path, &temp).with_context(|| {
                    format!(
                        "hardlink {} -> {} failed (source and volume must be on the same disk)",
                        source_path.display(),
                        destination.display()
                    )
                })?;
                fs::rename(&temp, &destination).with_context(|| {
                    format!("move of {} to {}", temp.display(), destination.display())
                })?;
                copied += 1;
            }
            ImportMode::Move => {
                verify_fingerprint(plan, &source_path, entry)?;
                if let Some(object) = object_source.as_deref() {
                    // The object already holds the previewed content: write a
                    // verified copy first, then remove the source only after
                    // the target is complete.
                    copy_verified_with(object, &destination, entry, &mut on_bytes)?;
                    fs::remove_file(&source_path)
                        .with_context(|| format!("removal of {}", source_path.display()))?;
                    object_sourced += 1;
                    moved += 1;
                } else {
                    move_verified_with(&source_path, &destination, entry, &mut on_bytes)?;
                    moved += 1;
                }
            }
        }
        done_bytes = done_bytes.saturating_add(entry.size);
        report_done(done_bytes, phase);
    }
    if plan.mode == ImportMode::Move && moved > 0 {
        prune_empty_dirs(&plan.source_path);
    }
    progress(ImportProgress {
        phase: "finalize",
        path: String::new(),
        files_done: plan.files.len(),
        files_total: plan.files.len(),
        bytes_done: plan.total_bytes,
        bytes_total: plan.total_bytes,
    });

    let mut lock = prospective_lock(plan);
    lock.write(&plan.root_path)?;
    if let Some(sidecar) = &sidecar_to_write {
        crate::trust::write_lock_sidecar(&plan.root_path, !volume.read_only, sidecar)?;
    }
    let materialization_mode = if plan.mode == ImportMode::Adopt {
        "external"
    } else {
        "target"
    };
    let meta = crate::release::ReleaseMeta {
        source_type: "import".to_string(),
        format: crate::release::infer_format(&plan.kind, &plan.files),
        quantization: crate::release::infer_quantization(&plan.files),
        materialization_mode: materialization_mode.to_string(),
        ..crate::release::ReleaseMeta::default()
    };
    match crate::release::publish_lock(&plan.root_path, &lock, &plan.kind, &plan.volume, &meta) {
        Ok(outcome) => {
            if outcome.descriptor_written {
                tracing::info!(
                    item = %plan.id,
                    release = %outcome.descriptor.release,
                    aliases = outcome.aliases_written,
                    "release descriptor written"
                );
            }
            for warning in outcome.warnings {
                tracing::warn!(item = %plan.id, "{warning}");
            }
        }
        Err(err) => {
            tracing::warn!(item = %plan.id, "release descriptor not written: {err:#}");
        }
    }
    if config.registry.blob_store {
        let hardlink = plan.kind != "git" && plan.mode != ImportMode::Adopt;
        let stored = crate::blob::ingest_lock(&plan.root_path, &lock, hardlink);
        for warning in stored.warnings {
            tracing::warn!(item = %plan.id, "{warning}");
        }
        if stored.objects_added > 0 || stored.materialized > 0 {
            tracing::info!(
                item = %plan.id,
                objects = stored.objects_added,
                reused = stored.objects_reused,
                materialized = stored.materialized,
                "blob store updated"
            );
        }
    }
    let lock_path = plan
        .root_path
        .join("00_meta")
        .join("locks")
        .join(format!("{}.json", plan.id));

    let mut manifest = Manifest::load(&plan.root_path)?;
    let mut backup = None;
    let manifest_changed = match manifest.items.iter_mut().find(|item| item.id == plan.id) {
        Some(item) => {
            let size_gb = plan.total_bytes as f64 / 1_000_000_000.0;
            let revision_missing = item
                .revision
                .as_deref()
                .map(str::trim)
                .map(str::is_empty)
                .unwrap_or(true);
            let changed = (item.size_gb - size_gb).abs() > 1e-9
                || item.target != plan.target
                || item.tier != plan.tier
                || item.kind != plan.kind
                || item.repo != plan.repo
                || (revision_missing && !plan.revision.trim().is_empty());
            if changed {
                item.size_gb = round_gb(size_gb);
                item.target = plan.target.clone();
                item.tier = plan.tier.clone();
                item.kind = plan.kind.clone();
                item.repo = plan.repo.clone();
                if revision_missing && !plan.revision.trim().is_empty() {
                    item.revision = Some(plan.revision.clone());
                }
                if item.notes.trim().is_empty() {
                    item.notes = format!("Imported with arcad import ({})", plan.mode.label());
                }
            }
            changed
        }
        None => {
            manifest.items.push(ManifestItem {
                id: plan.id.clone(),
                family: String::new(),
                kind: plan.kind.clone(),
                repo: plan.repo.clone(),
                category: String::new(),
                tier: plan.tier.clone(),
                format: String::new(),
                size_gb: round_gb(plan.total_bytes as f64 / 1_000_000_000.0),
                license: String::new(),
                gated: serde_json::Value::Bool(false),
                redistributable: serde_json::Value::Bool(true),
                target: plan.target.clone(),
                revision: Some(plan.revision.clone()),
                role: String::new(),
                notes: format!("Imported with arcad import ({})", plan.mode.label()),
                tags: Vec::new(),
                allow: None,
                ignore: None,
                select: None,
                docs: Vec::new(),
                download_last: false,
                variant: String::new(),
            });
            true
        }
    };
    if manifest_changed {
        let errors = manifest.validate();
        if !errors.is_empty() {
            bail!("resulting manifest is invalid: {}", errors.join("; "));
        }
        backup = backup_manifest(&plan.root_path)?.map(|path| path.display().to_string());
        manifest.save(&plan.root_path)?;
        warn_budget(&manifest);
    }

    Ok(ImportResult {
        id: plan.id.clone(),
        target: plan.target.clone(),
        mode: plan.mode,
        files: plan.files.len(),
        bytes: plan.total_bytes,
        copied,
        reused,
        object_sourced,
        moved,
        quarantined,
        skipped_duplicate: None,
        lock_path: lock_path.display().to_string(),
        manifest_changed,
        backup,
    })
}

fn prospective_lock(plan: &ImportPlan) -> Lock {
    let repo_type = if plan.kind == "dataset" {
        "dataset"
    } else {
        "model"
    }
    .to_string();
    let (source_url, source_revision_url) =
        crate::archive::source_links(&plan.repo, &repo_type, &plan.commit);
    Lock {
        id: plan.id.clone(),
        repo: plan.repo.clone(),
        repo_type,
        commit: plan.commit.clone(),
        revision_requested: plan.revision.clone(),
        downloaded_at: crate::archive::now_iso(),
        source_url,
        source_revision_url,
        target: plan.target.clone(),
        total_bytes: plan.total_bytes,
        files: plan.files.clone(),
        selection: None,
        repo_meta: None,
        piece_size: None,
        pieces: None,
        piece_protocol: None,
        info_dict: None,
    }
}

struct SourceFile {
    path: PathBuf,
    relative: String,
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<SourceFile>) -> Result<()> {
    if depth > 64 {
        bail!("folder too deep or cyclic links: {}", dir.display());
    }
    let entries = fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            walk(root, &path, depth + 1, out)?;
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .with_context(|| format!("path outside the source: {}", path.display()))?;
        let relative = normalize_relative(relative)?;
        out.push(SourceFile { path, relative });
    }
    Ok(())
}

fn normalize_relative(path: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(value) => {
                let value = value.to_str().context("non-UTF-8 path not supported")?;
                parts.push(value.to_string());
            }
            std::path::Component::CurDir => {}
            _ => bail!("path is not relative: {}", path.display()),
        }
    }
    if parts.is_empty() {
        bail!("empty relative path");
    }
    let joined = parts.join("/");
    if !safe_relative(Path::new(&joined)) {
        bail!("unsafe path: {joined}");
    }
    Ok(joined)
}

fn normalize_str(value: &str) -> String {
    value
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_end_matches('/')
        .to_string()
}

fn resolve_entry_source(plan: &ImportPlan, entry: &FileEntry) -> Result<PathBuf> {
    // In all modes file paths are relative to the chosen source
    // folder (in adopt the source is already inside the volume).
    crate::engine::safe_join(&plan.source_path, &entry.path)
}

/// An object is a safe substitute for the source only when its size matches
/// the previewed entry. `copy_verified` still hashes it before the counter
/// reports success, so a corrupt object cannot become a target.
fn existing_object(root: &Path, entry: &FileEntry) -> Option<PathBuf> {
    let path = crate::blob::object_path(root, &entry.sha256)?;
    match fs::metadata(&path) {
        Ok(meta) if meta.len() == entry.size => Some(path),
        _ => None,
    }
}

fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

fn verify_fingerprint(plan: &ImportPlan, source: &Path, entry: &FileEntry) -> Result<()> {
    let meta =
        fs::metadata(source).with_context(|| format!("missing file: {}", source.display()))?;
    if meta.len() != entry.size {
        bail!("{} changed after the preview: retry", source.display());
    }
    if let Some((size, stamp)) = plan.fingerprints.get(&entry.path) {
        if *size != meta.len() || *stamp != modified_ms(&meta) {
            bail!(
                "{} changed after the preview (size or date): retry",
                source.display()
            );
        }
    }
    Ok(())
}

/// Moves a file inside the volume. Same disk: rename, without rewriting
/// bytes. Different disks: verified copy and source removal only after
/// the target is complete.
fn move_verified_with(
    source: &Path,
    destination: &Path,
    entry: &FileEntry,
    progress: &mut dyn FnMut(u64),
) -> Result<()> {
    let before = fs::metadata(source).with_context(|| format!("reading {}", source.display()))?;
    let temp = temp_path(destination);
    let _ = fs::remove_file(&temp);
    match fs::rename(source, &temp) {
        Ok(()) => {
            let after = fs::metadata(&temp)?;
            if after.len() != entry.size || modified_ms(&after) != modified_ms(&before) {
                let _ = fs::rename(&temp, source);
                bail!(
                    "{} changed during the move: retry when the source is idle",
                    source.display()
                );
            }
            if let Err(err) = fs::rename(&temp, destination) {
                let rollback = fs::rename(&temp, source);
                return Err(err).with_context(|| {
                    format!(
                        "move of {} to {}{}",
                        temp.display(),
                        destination.display(),
                        if rollback.is_err() {
                            format!(" (temporary file to recover: {})", temp.display())
                        } else {
                            String::new()
                        }
                    )
                });
            }
            Ok(())
        }
        Err(err) if is_cross_device(&err) => {
            copy_verified_with(source, destination, entry, progress).with_context(|| {
                format!(
                    "cross-disk copy of {} to {}",
                    source.display(),
                    destination.display()
                )
            })?;
            fs::remove_file(source).with_context(|| format!("removal of {}", source.display()))?;
            Ok(())
        }
        Err(err) => Err(err)
            .with_context(|| format!("move of {} to {}", source.display(), destination.display())),
    }
}

fn is_cross_device(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        err.raw_os_error() == Some(17)
    }
    #[cfg(not(windows))]
    {
        err.raw_os_error() == Some(18)
    }
}

/// Removes empty folders left by move mode, without ever touching files.
/// Returns true if the folder was removed.
fn prune_empty_dirs(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut empty = true;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            empty = false;
            continue;
        };
        if meta.is_dir() {
            if !prune_empty_dirs(&path) {
                empty = false;
            }
        } else {
            empty = false;
        }
    }
    empty && fs::remove_dir(dir).is_ok()
}

#[derive(Debug, Default)]
struct SourceProvenance {
    repo: String,
    commit: String,
    revision: String,
}

/// Reads `repo`, `commit` and `revision` from the manifest and lock of the
/// archive that contains the source folder. The source archive is only read:
/// nothing is written there, and an unreadable or incomplete archive simply
/// leaves the fields empty.
fn source_provenance(archive: &Path, source: &Path) -> SourceProvenance {
    let Ok(relative) = source.strip_prefix(archive) else {
        return SourceProvenance::default();
    };
    let relative = normalize_str(&relative.to_string_lossy());
    if relative.is_empty() {
        return SourceProvenance::default();
    }
    let manifest = Manifest::load(archive).ok();
    let item = manifest.as_ref().and_then(|manifest| {
        manifest
            .items
            .iter()
            .filter(|item| path_matches(&item.target, &relative))
            .max_by_key(|item| normalize_str(&item.target).len())
    });
    let locks = Lock::load_all(archive).unwrap_or_default();
    let lock = locks
        .values()
        .filter(|lock| {
            path_matches(&lock.target, &relative) || item.is_some_and(|item| item.id == lock.id)
        })
        .max_by_key(|lock| normalize_str(&lock.target).len());

    let repo = item
        .and_then(|item| non_empty(&item.repo))
        .or_else(|| lock.and_then(|lock| non_empty(&lock.repo)))
        .unwrap_or_default();
    let revision = item
        .and_then(|item| item.revision.as_deref().and_then(non_empty))
        .or_else(|| lock.and_then(|lock| non_empty(&lock.revision_requested)))
        .unwrap_or_default();
    let commit = lock
        .and_then(|lock| non_empty(&lock.commit))
        .unwrap_or_default();
    SourceProvenance {
        repo,
        commit,
        revision,
    }
}

fn path_matches(target: &str, relative: &str) -> bool {
    let target = normalize_str(target).to_ascii_lowercase();
    let relative = normalize_str(relative).to_ascii_lowercase();
    if target.is_empty() || relative.is_empty() {
        return false;
    }
    relative == target
        || relative
            .strip_prefix(&target)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn enclosing_archive(source: &Path) -> Option<PathBuf> {
    source
        .ancestors()
        .find(|dir| dir.join("manifest.json").is_file())
        .map(Path::to_path_buf)
}

fn copy_verified_with(
    source: &Path,
    destination: &Path,
    entry: &FileEntry,
    progress: &mut dyn FnMut(u64),
) -> Result<()> {
    const REPORT_STEP: u64 = 8 * 1024 * 1024;
    let temp = temp_path(destination);
    let result = (|| -> Result<()> {
        let mut reader =
            fs::File::open(source).with_context(|| format!("opening {}", source.display()))?;
        let mut writer =
            fs::File::create(&temp).with_context(|| format!("creating {}", temp.display()))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut written = 0u64;
        let mut next_report = REPORT_STEP;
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
                .with_context(|| format!("writing {}", temp.display()))?;
            written += read as u64;
            if written >= next_report {
                progress(written);
                next_report = written.saturating_add(REPORT_STEP);
            }
        }
        writer.flush().context("copy flush")?;
        drop(writer);
        let digest = format!("{:x}", hasher.finalize());
        if written != entry.size {
            bail!(
                "{} changed during the copy (expected {}, read {})",
                source.display(),
                entry.size,
                written
            );
        }
        if digest != entry.sha256 {
            bail!(
                "hash of {} changed during the copy: retry when the source is idle",
                source.display()
            );
        }
        fs::rename(&temp, destination)
            .with_context(|| format!("move of {} to {}", temp.display(), destination.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn temp_path(destination: &Path) -> PathBuf {
    let name = destination
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "import".to_string());
    destination.with_file_name(format!(".{name}.arca-import-{}", std::process::id()))
}

fn quarantine(path: &Path) -> Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let mut target = path.with_file_name(format!("{name}.bad-{stamp}"));
    let mut counter = 1;
    while target.exists() {
        target = path.with_file_name(format!("{name}.bad-{stamp}-{counter}"));
        counter += 1;
    }
    fs::rename(path, &target)
        .with_context(|| format!("quarantine of {} to {}", path.display(), target.display()))?;
    Ok(target)
}

fn fingerprint(files: &[FileEntry]) -> BTreeSet<String> {
    files
        .iter()
        .filter(|file| !file.sha256.trim().is_empty())
        .map(|file| file.sha256.trim().to_ascii_lowercase())
        .collect()
}

fn backup_manifest(root: &Path) -> Result<Option<PathBuf>> {
    let source = Manifest::path(root);
    if !source.is_file() {
        return Ok(None);
    }
    let dir = root.join("00_meta").join("backups");
    fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let mut target = dir.join(format!("manifest-{stamp}.json"));
    let mut counter = 1;
    while target.exists() {
        target = dir.join(format!("manifest-{stamp}-{counter}.json"));
        counter += 1;
    }
    fs::copy(&source, &target)
        .with_context(|| format!("manifest backup to {}", target.display()))?;
    Ok(Some(target))
}

fn warn_budget(manifest: &Manifest) {
    let default_tier = manifest.archive.default_tier.trim();
    let rank = match default_tier {
        "extended" => 1,
        "optional" | "all" => 2,
        _ => 0,
    };
    let used: f64 = manifest
        .items
        .iter()
        .filter(|item| match item.tier.as_str() {
            "core" | "" => true,
            "extended" => rank >= 1,
            "optional" => rank >= 2,
            _ => false,
        })
        .map(|item| item.size_gb.max(0.0))
        .sum();
    if used > manifest.archive.budget_gb {
        eprintln!(
            "warning: the default tier now uses {:.1} GB of a {:.1} GB budget",
            used, manifest.archive.budget_gb
        );
    }
}

fn is_partial(relative: &str) -> bool {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    name.ends_with(".arca-part") || name.ends_with(".incomplete")
}

fn find_partial(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let entries = match fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            if name.ends_with(".arca-part") || name.ends_with(".incomplete") {
                return Some(path);
            }
        }
    }
    None
}

fn round_gb(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

/// Canonicalizes the existing part and reattaches the missing one, stripping the
/// verbatim `\\?\` prefix that Windows adds and that would break `starts_with`.
fn real_path(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !current.exists() {
        let Some(name) = current.file_name().map(|value| value.to_os_string()) else {
            break;
        };
        tail.push(name);
        let Some(parent) = current.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        current = parent.to_path_buf();
    }
    let mut base = fs::canonicalize(&current).unwrap_or(current);
    for part in tail.iter().rev() {
        base.push(part);
    }
    if cfg!(windows) {
        let text = base.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{EngineConfig, ServerConfig};

    fn unique_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("arca-import-{name}-{}-{stamp}", std::process::id()))
    }

    fn demo_config(base: &Path, read_only: bool) -> Config {
        let root = base.join("archivio");
        fs::create_dir_all(&root).unwrap();
        let mut manifest = Manifest::empty(&root, "Import");
        manifest.save(&root).unwrap();
        Config {
            server: ServerConfig {
                bind: "127.0.0.1:0".to_string(),
                token: String::new(),
                refresh_secs: 30,
                cache: base.join("arca-index.json"),
            },
            admin: Default::default(),
            engine: EngineConfig {
                hf_endpoint: "https://huggingface.co".to_string(),
                hf_token: String::new(),
                hf_token_env: "ARCA_TEST_TOKEN_UNUSED".to_string(),
                download_jobs: 2,
                reserve_gb: 0.0,
            },
            sharing: Default::default(),
            registry: Default::default(),
            trust: Default::default(),
            volumes: vec![crate::config::VolumeConfig {
                id: "archivio".to_string(),
                root,
                read_only,
            }],
        }
    }

    fn options(mode: ImportMode, source: &Path, target: Option<&str>) -> ImportOptions {
        ImportOptions {
            volume: None,
            source: source.to_path_buf(),
            target: target.map(str::to_string),
            id: "demo".to_string(),
            kind: Some("manual".to_string()),
            repo: None,
            tier: None,
            mode,
        }
    }

    #[test]
    fn adopt_hashes_and_writes_lock_without_moving_files() {
        let base = unique_dir("adopt");
        let config = demo_config(&base, false);
        let root = config.volumes[0].root.clone();
        let source = root.join("01_modelli/demo");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("config.json"), b"{\"model\":\"demo\"}").unwrap();
        fs::write(source.join("model.safetensors"), vec![7u8; 4096]).unwrap();
        let plan = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Adopt, &source, None),
        )
        .unwrap();
        assert_eq!(plan.target, "01_modelli/demo");
        assert_eq!(plan.files.len(), 2);
        assert!(plan.total_bytes > 4096);
        let result = apply_import(&config, &plan, false).unwrap();
        assert_eq!(result.copied, 0);
        assert!(result.manifest_changed);
        assert!(Path::new(&result.lock_path).is_file());
        assert!(source.join("model.safetensors").is_file());
        let manifest = Manifest::load(&root).unwrap();
        let item = manifest
            .items
            .iter()
            .find(|item| item.id == "demo")
            .unwrap();
        assert_eq!(item.target, "01_modelli/demo");
        assert_eq!(item.kind, "manual");
        let lock = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(lock.files.len(), 2);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copy_imports_external_folder_and_is_idempotent() {
        let base = unique_dir("copy");
        let config = demo_config(&base, false);
        let source = base.join("external/model");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), vec![3u8; 2048]).unwrap();
        let opts = options(ImportMode::Copy, &source, Some("01_modelli/external"));
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        let result = apply_import(&config, &plan, false).unwrap();
        assert_eq!(result.copied, 1);
        let target = config.volumes[0]
            .root
            .join("01_modelli/external/model.gguf");
        assert!(target.is_file());
        // second pass: identical files, no copy and no error
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        assert!(plan.duplicate_of.is_none());
        let result = apply_import(&config, &plan, false).unwrap();
        assert_eq!(result.copied, 0);
        assert_eq!(result.reused, 1);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copy_import_stores_objects_when_the_blob_store_is_enabled() {
        let base = unique_dir("copy-objects");
        let mut config = demo_config(&base, false);
        config.registry.blob_store = true;
        let source = base.join("external/objects");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), vec![5u8; 4096]).unwrap();
        let opts = options(ImportMode::Copy, &source, Some("01_modelli/objects"));
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        apply_import(&config, &plan, false).unwrap();
        let root = config.volumes[0].root.clone();
        let lock = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(lock.files.len(), 1);
        let object = crate::blob::object_path(&root, &lock.files[0].sha256).unwrap();
        assert!(object.is_file());
        assert_eq!(fs::read(&object).unwrap(), vec![5u8; 4096]);
        assert!(root.join("00_meta/releases/demo").is_dir());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_missing_target_is_rebuilt_from_an_existing_object() {
        let base = unique_dir("copy-from-object");
        let mut config = demo_config(&base, false);
        config.registry.blob_store = true;
        let source = base.join("external/object-source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), vec![9u8; 3072]).unwrap();
        let opts = options(ImportMode::Copy, &source, Some("01_modelli/object-source"));
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        let first = apply_import(&config, &plan, false).unwrap();
        assert_eq!(first.object_sourced, 0);
        let root = config.volumes[0].root.clone();
        let target = root.join("01_modelli/object-source");
        assert!(target.join("model.gguf").is_file());
        fs::remove_dir_all(&target).unwrap();
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        let second = apply_import(&config, &plan, false).unwrap();
        assert_eq!(second.object_sourced, 1);
        assert_eq!(second.copied, 1);
        assert_eq!(
            fs::read(target.join("model.gguf")).unwrap(),
            vec![9u8; 3072]
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn import_reports_byte_progress() {
        let base = unique_dir("progress");
        let config = demo_config(&base, false);
        let source = base.join("external/progress");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), vec![6u8; 9 * 1024 * 1024]).unwrap();
        let opts = options(ImportMode::Copy, &source, Some("01_modelli/progress"));
        let reports = std::sync::Mutex::new(Vec::new());
        let plan = plan_import_with_progress(
            &config,
            &base.join("arca.toml"),
            &opts,
            &|| false,
            &|update| reports.lock().unwrap().push(update),
        )
        .unwrap();
        let result = apply_import_with_progress(&config, &plan, false, &|| false, &|update| {
            reports.lock().unwrap().push(update)
        })
        .unwrap();
        assert_eq!(result.copied, 1);
        let reports = reports.into_inner().unwrap();
        assert!(reports.iter().any(|entry| entry.phase == "hash"));
        assert!(reports
            .iter()
            .any(|entry| entry.phase == "copy" && entry.bytes_done > 8 * 1024 * 1024));
        let last = reports.last().unwrap();
        assert_eq!(last.phase, "finalize");
        assert_eq!(last.files_done, 1);
        assert_eq!(last.files_total, 1);
        assert_eq!(last.bytes_done, plan.total_bytes);
        assert_eq!(last.bytes_total, plan.total_bytes);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn move_relocates_files_and_cleans_source() {
        let base = unique_dir("move");
        let config = demo_config(&base, false);
        let source = base.join("external/model");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::write(source.join("model.gguf"), vec![4u8; 2048]).unwrap();
        fs::write(source.join("nested/config.json"), b"{}").unwrap();
        let opts = options(ImportMode::Move, &source, Some("01_modelli/moved"));
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        assert!(plan.source_archive.is_none());
        let result = apply_import(&config, &plan, false).unwrap();
        assert_eq!(result.moved, 2);
        assert_eq!(result.copied, 0);
        assert!(!source.exists());
        let target = config.volumes[0].root.join("01_modelli/moved");
        assert!(target.join("model.gguf").is_file());
        assert!(target.join("nested/config.json").is_file());
        assert!(Path::new(&result.lock_path).is_file());
        let item = Manifest::load(&config.volumes[0].root)
            .unwrap()
            .items
            .into_iter()
            .find(|item| item.id == "demo")
            .unwrap();
        assert_eq!(item.target, "01_modelli/moved");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn move_from_another_archive_is_flagged() {
        let base = unique_dir("move-archive");
        let config = demo_config(&base, false);
        let legacy = base.join("legacy");
        fs::create_dir_all(&legacy).unwrap();
        Manifest::empty(&legacy, "Legacy").save(&legacy).unwrap();
        let source = legacy.join("01_modelli/demo");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), vec![5u8; 512]).unwrap();
        let plan = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Move, &source, Some("01_modelli/imported")),
        )
        .unwrap();
        let expected = legacy.display().to_string();
        assert_eq!(plan.source_archive.as_deref(), Some(expected.as_str()));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn inherits_provenance_from_the_source_archive() {
        let base = unique_dir("provenance");
        let config = demo_config(&base, false);
        let legacy = base.join("legacy");
        fs::create_dir_all(&legacy).unwrap();
        let mut manifest = Manifest::empty(&legacy, "Legacy");
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "legacy-model",
                "kind": "model",
                "repo": "acme/model",
                "target": "01_modelli/vendor/model",
                "revision": "v2",
            }))
            .unwrap(),
        );
        manifest.save(&legacy).unwrap();
        let source = legacy.join("01_modelli/vendor/model");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("config.json"), b"{}").unwrap();
        let mut lock = Lock {
            id: "legacy-model".to_string(),
            repo: "acme/model".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "v2".to_string(),
            downloaded_at: String::new(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/vendor/model".to_string(),
            total_bytes: 0,
            files: Vec::new(),
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        };
        lock.write(&legacy).unwrap();

        let opts = ImportOptions {
            volume: None,
            source: source.clone(),
            target: Some("01_modelli/imported/model".to_string()),
            id: "imported-model".to_string(),
            kind: Some("model".to_string()),
            repo: None,
            tier: None,
            mode: ImportMode::Copy,
        };
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        assert_eq!(plan.repo, "acme/model");
        assert_eq!(plan.commit, "abc123");
        assert_eq!(plan.revision, "v2");
        apply_import(&config, &plan, false).unwrap();

        let manifest = Manifest::load(&config.volumes[0].root).unwrap();
        let item = manifest
            .items
            .iter()
            .find(|item| item.id == "imported-model")
            .unwrap();
        assert_eq!(item.repo, "acme/model");
        assert_eq!(item.revision.as_deref(), Some("v2"));
        let lock = Lock::load(&config.volumes[0].root, "imported-model")
            .unwrap()
            .unwrap();
        assert_eq!(lock.repo, "acme/model");
        assert_eq!(lock.commit, "abc123");
        assert_eq!(lock.revision_requested, "v2");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn hardlink_import_links_same_volume() {
        let base = unique_dir("hardlink");
        let config = demo_config(&base, false);
        let source = config.volumes[0].root.join("01_modelli/orig");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), vec![9u8; 1024]).unwrap();
        let opts = options(ImportMode::Hardlink, &source, Some("01_modelli/link"));
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        let result = apply_import(&config, &plan, false).unwrap();
        assert_eq!(result.copied, 1);
        assert!(config.volumes[0]
            .root
            .join("01_modelli/link/model.gguf")
            .is_file());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn adopt_refuses_folder_outside_volume() {
        let base = unique_dir("outside");
        let config = demo_config(&base, false);
        let source = base.join("outside");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), b"x").unwrap();
        let result = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Adopt, &source, None),
        );
        assert!(result.is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn read_only_volume_is_refused() {
        let base = unique_dir("readonly");
        let config = demo_config(&base, true);
        let source = base.join("external");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), b"x").unwrap();
        let result = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Copy, &source, Some("01_modelli/x")),
        );
        assert!(result.is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn duplicate_content_is_skipped_without_force() {
        let base = unique_dir("dupe");
        let config = demo_config(&base, false);
        let root = config.volumes[0].root.clone();
        let first = root.join("01_modelli/one");
        fs::create_dir_all(&first).unwrap();
        fs::write(first.join("model.gguf"), b"identical").unwrap();
        let plan = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Adopt, &first, None),
        )
        .unwrap();
        apply_import(&config, &plan, false).unwrap();

        let second = root.join("01_modelli/two");
        fs::create_dir_all(&second).unwrap();
        fs::write(second.join("model.gguf"), b"identical").unwrap();
        let mut opts = options(ImportMode::Adopt, &second, None);
        opts.id = "copy".to_string();
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        assert_eq!(plan.duplicate_of.as_deref(), Some("demo"));
        let result = apply_import(&config, &plan, false).unwrap();
        assert_eq!(result.skipped_duplicate.as_deref(), Some("demo"));
        assert!(!root.join("00_meta/locks/copy.json").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn destination_with_incomplete_download_is_refused() {
        let base = unique_dir("destpartial");
        let config = demo_config(&base, false);
        let source = base.join("external");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), b"x").unwrap();
        let target = config.volumes[0].root.join("01_modelli/active");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("weights.incomplete"), b"y").unwrap();
        let plan = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Copy, &source, Some("01_modelli/active")),
        );
        assert!(plan.is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn force_quarantines_conflicting_files() {
        let base = unique_dir("quarantine");
        let config = demo_config(&base, false);
        let root = config.volumes[0].root.clone();
        let target = root.join("01_modelli/conflict");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("model.gguf"), b"old").unwrap();
        let source = root.join("01_modelli/new");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), b"new-content").unwrap();
        let plan = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Copy, &source, Some("01_modelli/conflict")),
        )
        .unwrap();
        assert!(apply_import(&config, &plan, false).is_err());
        let result = apply_import(&config, &plan, true).unwrap();
        assert_eq!(result.quarantined.len(), 1);
        assert_eq!(fs::read(target.join("model.gguf")).unwrap(), b"new-content");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn unsafe_targets_are_refused() {
        let base = unique_dir("target");
        let config = demo_config(&base, false);
        let source = base.join("external");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("model.gguf"), b"x").unwrap();
        for target in [".", "00_meta/locks", "../outside", "01_modelli/./x"] {
            let result = plan_import(
                &config,
                &base.join("arca.toml"),
                &options(ImportMode::Copy, &source, Some(target)),
            );
            assert!(result.is_err(), "target {target} should be rejected");
        }
        let inside = config.volumes[0].root.join("external");
        fs::create_dir_all(&inside).unwrap();
        fs::write(inside.join("model.gguf"), b"x").unwrap();
        let result = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Copy, &inside, Some("external/inside")),
        );
        assert!(
            result.is_err(),
            "target inside the source should be rejected"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn empty_source_and_partial_files_are_refused() {
        let base = unique_dir("partial");
        let config = demo_config(&base, false);
        let root = config.volumes[0].root.clone();
        let empty = root.join("01_modelli/empty");
        fs::create_dir_all(&empty).unwrap();
        assert!(plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Adopt, &empty, None)
        )
        .is_err());
        let partial = root.join("01_modelli/partial");
        fs::create_dir_all(&partial).unwrap();
        fs::write(partial.join("model.gguf.arca-part"), b"x").unwrap();
        assert!(plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Adopt, &partial, None)
        )
        .is_err());
        let _ = fs::remove_dir_all(&base);
    }

    fn strict_config(base: &Path) -> Config {
        let mut config = demo_config(base, false);
        config.admin.state_dir = base.join("state");
        config.trust.mode = "strict".to_string();
        config.trust.keys_file = base.join("trust-keys.toml");
        crate::trust::test_support::write_keys_file(
            &config.trust.keys_file,
            &["seeding", "runner", "import"],
        );
        config
    }

    fn lock_for(root: &Path, id: &str, target: &str, path: &str, bytes: &[u8]) -> Lock {
        let sha256 = format!("{:x}", Sha256::digest(bytes));
        let lock = Lock {
            id: id.to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00Z".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: target.to_string(),
            total_bytes: bytes.len() as u64,
            files: vec![FileEntry {
                path: path.to_string(),
                size: bytes.len() as u64,
                sha256,
            }],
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

    #[test]
    fn strict_import_refuses_unsigned_content_before_writing() {
        let base = unique_dir("strict-unsigned");
        let config = strict_config(&base);
        let root = config.volumes[0].root.clone();
        let source = base.join("external");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("a.txt"), b"unsigned").unwrap();
        let plan = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Copy, &source, Some("01_modelli/demo")),
        )
        .unwrap();
        let error = apply_import(&config, &plan, false).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("trust policy denied import"), "{message}");
        assert!(message.contains("unsigned"), "{message}");
        assert!(!root.join("00_meta/locks/demo.json").exists());
        assert!(!root.join("01_modelli/demo").exists());
        let events = crate::trust::audit_events(config.state_dir()).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action, "denied");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn strict_update_with_changed_content_and_no_new_signature_fails_closed() {
        let base = unique_dir("strict-update");
        let config = strict_config(&base);
        let root = config.volumes[0].root.clone();
        let target = root.join("01_modelli/demo");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("a.txt"), b"old").unwrap();
        let mut manifest = Manifest::empty(&root, "Test");
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "demo",
                "kind": "model",
                "repo": "demo/tiny",
                "target": "01_modelli/demo",
                "revision": "main",
                "license": "mit",
                "redistributable": true,
            }))
            .unwrap(),
        );
        manifest.save(&root).unwrap();
        let lock = lock_for(&root, "demo", "01_modelli/demo", "a.txt", b"old");
        crate::trust::sign_item(
            &root,
            true,
            &lock,
            crate::trust::test_support::test_key(),
            None,
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        let lock_path = root.join("00_meta/locks/demo.json");
        let sidecar_path = crate::trust::lock_sidecar_path(&root, "demo").unwrap();
        let lock_before = fs::read(&lock_path).unwrap();
        let sidecar_before = fs::read(&sidecar_path).unwrap();

        let source = base.join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("a.txt"), b"new-content").unwrap();
        let plan = plan_import(
            &config,
            &base.join("arca.toml"),
            &options(ImportMode::Copy, &source, Some("01_modelli/demo")),
        )
        .unwrap();
        let error = apply_import(&config, &plan, false).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("trust policy denied import"), "{message}");
        assert!(
            message.contains("revision_mismatch") || message.contains("content_mismatch"),
            "{message}"
        );
        assert_eq!(fs::read(&lock_path).unwrap(), lock_before);
        assert_eq!(fs::read(&sidecar_path).unwrap(), sidecar_before);
        assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"old");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn strict_import_accepts_a_signed_source_archive_and_keeps_the_sidecar() {
        let base = unique_dir("strict-signed-source");
        let config = strict_config(&base);
        let destination = config.volumes[0].root.clone();
        let source_archive = base.join("source_archive");
        let source_folder = source_archive.join("01_modelli/demo");
        fs::create_dir_all(&source_folder).unwrap();
        fs::write(source_folder.join("a.txt"), b"abc").unwrap();
        let mut manifest = Manifest::empty(&source_archive, "Source");
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "demo",
                "kind": "model",
                "repo": "demo/tiny",
                "target": "01_modelli/demo",
                "revision": "main",
                "license": "mit",
                "redistributable": true,
            }))
            .unwrap(),
        );
        manifest.save(&source_archive).unwrap();
        let lock = lock_for(&source_archive, "demo", "01_modelli/demo", "a.txt", b"abc");
        crate::trust::sign_item(
            &source_archive,
            true,
            &lock,
            crate::trust::test_support::test_key(),
            None,
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        let source_sidecar = crate::trust::read_lock_sidecar(&source_archive, "demo")
            .unwrap()
            .unwrap();
        let mut opts = options(ImportMode::Copy, &source_folder, Some("01_modelli/demo"));
        opts.kind = Some("model".to_string());
        opts.repo = None;
        let plan = plan_import(&config, &base.join("arca.toml"), &opts).unwrap();
        apply_import(&config, &plan, false).unwrap();
        let stored_lock = Lock::load(&destination, "demo").unwrap().unwrap();
        assert_eq!(stored_lock.commit, "abc123");
        assert_eq!(
            fs::read(destination.join("01_modelli/demo/a.txt")).unwrap(),
            b"abc"
        );
        let stored_sidecar = crate::trust::read_lock_sidecar(&destination, "demo")
            .unwrap()
            .unwrap();
        assert_eq!(stored_sidecar, source_sidecar);
        let _ = fs::remove_dir_all(&base);
    }
}
