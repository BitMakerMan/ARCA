use crate::archive::{self, FileEntry, Lock, Manifest, ManifestItem, Select};
use crate::config::Config;
use crate::hf::{self, FileProgress, HfClient, ProgressFn, RepoFile};
use anyhow::{anyhow, bail, Context, Result};
use fs2::available_space;
use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub struct SelectionOptions {
    pub tier: String,
    pub only: Vec<String>,
    pub kind: Option<String>,
    pub category: Option<String>,
    pub include_optional: bool,
}

impl Default for SelectionOptions {
    fn default() -> Self {
        Self {
            tier: "core".to_string(),
            only: Vec::new(),
            kind: None,
            category: None,
            include_optional: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanStatus {
    Complete,
    Planned,
    Unsupported,
}

#[derive(Debug, Clone)]
pub struct PlanRow {
    pub id: String,
    pub kind: String,
    pub tier: String,
    pub target: String,
    pub expected_bytes: u64,
    pub status: PlanStatus,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct PlanReport {
    pub volume: String,
    pub root: PathBuf,
    pub rows: Vec<PlanRow>,
    pub selected_bytes: u64,
    pub complete_bytes: u64,
    pub free_bytes: u64,
    pub budget_bytes: u64,
    pub reserve_bytes: u64,
    pub manifest_items: usize,
}

#[derive(Debug, Clone)]
pub struct VerifyItem {
    pub id: String,
    pub files: usize,
    pub bytes: u64,
    pub errors: Vec<String>,
    pub hashed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct VerifyReport {
    pub items: Vec<VerifyItem>,
    pub files: usize,
    pub bytes: u64,
    pub errors: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DownloadOptions {
    pub selection: SelectionOptions,
    pub volume: Option<String>,
    pub force: bool,
    pub update: bool,
    pub dry_run: bool,
    pub jobs: Option<u32>,
    pub reserve_gb: Option<f64>,
    /// Hugging Face endpoint and token resolved by the caller. The admin
    /// console passes its live settings; the CLI falls back to the startup
    /// configuration when these are empty.
    pub hf_endpoint: Option<String>,
    pub hf_token: Option<String>,
    /// Cooperative token: admin console jobs use it to stop
    /// a download without terminating the Arca process.
    pub cancel: Option<Arc<AtomicBool>>,
}

pub type VerifyProgressFn = Arc<dyn Fn(&VerifyItem) + Send + Sync>;

#[derive(Clone, Default)]
pub struct VerifyOptions {
    pub ids: Vec<String>,
    pub hash: bool,
    pub volume: Option<String>,
    pub cancel: Option<Arc<AtomicBool>>,
    pub progress: Option<VerifyProgressFn>,
}

#[derive(Debug, Clone, Default)]
pub struct DownloadReport {
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
    pub bytes: u64,
    pub errors: Vec<(String, String)>,
}

/// Selection rules: cumulative tier, explicit `--only`,
/// kind/category filter, and stable ordering.
pub fn select_items<'a>(
    manifest: &'a Manifest,
    options: &SelectionOptions,
) -> Result<Vec<&'a ManifestItem>> {
    let mut items: Vec<&ManifestItem> = manifest.items.iter().collect();
    if !options.only.is_empty() {
        let wanted: HashSet<String> = options
            .only
            .iter()
            .flat_map(|chunk| chunk.split(','))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect();
        items.retain(|item| wanted.contains(&item.id));
        let found: HashSet<&str> = items.iter().map(|item| item.id.as_str()).collect();
        let missing: Vec<&str> = wanted
            .iter()
            .map(String::as_str)
            .filter(|id| !found.contains(id))
            .collect();
        if !missing.is_empty() {
            let mut missing = missing;
            missing.sort_unstable();
            bail!("ids not found in manifest: {}", missing.join(", "));
        }
    } else {
        items.retain(|item| tier_allows(&item.tier, &options.tier));
        if options.tier == "extended" && !options.include_optional {
            items.retain(|item| matches!(item.tier.as_str(), "core" | "extended"));
        }
    }
    if let Some(kind) = &options.kind {
        let wanted: HashSet<String> = split_set(kind);
        items.retain(|item| wanted.contains(&item.kind));
    }
    if let Some(category) = &options.category {
        let wanted: HashSet<String> = split_set(category);
        items.retain(|item| wanted.contains(&item.category));
    }
    items.sort_by(|a, b| {
        a.download_last
            .cmp(&b.download_last)
            .then_with(|| tier_rank(&a.tier).cmp(&tier_rank(&b.tier)))
            .then_with(|| kind_rank(&a.kind).cmp(&kind_rank(&b.kind)))
            .then_with(|| {
                b.size_gb
                    .partial_cmp(&a.size_gb)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(items)
}

fn split_set(value: &str) -> HashSet<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn tier_allows(item: &str, requested: &str) -> bool {
    if requested == "all" {
        return true;
    }
    tier_rank(item) <= tier_rank(requested)
}

fn tier_rank(value: &str) -> u8 {
    match value {
        "core" => 0,
        "extended" => 1,
        "optional" => 2,
        _ => 9,
    }
}

fn kind_rank(value: &str) -> u8 {
    match value {
        "model" => 0,
        "dataset" => 1,
        "git" => 2,
        _ => 9,
    }
}

pub fn volume_root(config: &Config, requested: Option<&str>) -> Result<(String, PathBuf)> {
    let id = requested
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| config.volumes.first().map(|volume| volume.id.clone()))
        .ok_or_else(|| anyhow!("no volume configured"))?;
    let volume = config
        .volume(&id)
        .ok_or_else(|| anyhow!("volume {id} not configured"))?;
    if !volume.root.is_dir() {
        bail!(
            "volume {} is not available: {} is not a directory; check the mount and retry",
            volume.id,
            volume.root.display()
        );
    }
    Ok((volume.id.clone(), volume.root.clone()))
}

pub fn plan(
    config: &Config,
    options: &SelectionOptions,
    volume: Option<&str>,
    reserve_gb: Option<f64>,
) -> Result<PlanReport> {
    let (volume_id, root) = volume_root(config, volume)?;
    let manifest = Manifest::load(&root)?;
    let errors = manifest.validate();
    if !errors.is_empty() {
        bail!("invalid manifest: {}", errors.join("; "));
    }
    let locks = Lock::load_all(&root)?;
    let selected = select_items(&manifest, options)?;
    let mut rows = Vec::new();
    let mut selected_bytes = 0u64;
    let mut complete_bytes = 0u64;
    for item in selected {
        let expected = locks
            .get(&item.id)
            .map(Lock::source_bytes)
            .filter(|value| *value > 0)
            .unwrap_or_else(|| item.expected_bytes());
        let (status, detail) = if let Some(lock) = locks.get(&item.id) {
            if lock.target != item.target {
                (
                    PlanStatus::Planned,
                    format!("lock for another target: {}", lock.target),
                )
            } else {
                match lock_files_present(&root, lock) {
                    Ok(true) => (PlanStatus::Complete, "complete".to_string()),
                    Ok(false) => (
                        PlanStatus::Planned,
                        "lock present but files missing or incomplete".to_string(),
                    ),
                    Err(err) => (
                        PlanStatus::Planned,
                        format!("lock cannot be verified: {err}"),
                    ),
                }
            }
        } else if item.kind == "manual" {
            (PlanStatus::Unsupported, "manual download".to_string())
        } else if item.kind == "git" {
            (PlanStatus::Planned, "to clone".to_string())
        } else {
            (PlanStatus::Planned, "to download".to_string())
        };
        if status == PlanStatus::Complete {
            complete_bytes += expected;
        }
        selected_bytes += expected;
        rows.push(PlanRow {
            id: item.id.clone(),
            kind: item.kind.clone(),
            tier: item.tier.clone(),
            target: item.target.clone(),
            expected_bytes: expected,
            status,
            detail,
        });
    }
    let free_bytes = available_space(&root).unwrap_or(0);
    Ok(PlanReport {
        volume: volume_id,
        root,
        rows,
        selected_bytes,
        complete_bytes,
        free_bytes,
        budget_bytes: (manifest.archive.budget_gb.max(0.0) * 1_000_000_000.0) as u64,
        reserve_bytes: (reserve_gb.unwrap_or(config.engine.reserve_gb).max(0.0) * 1_000_000_000.0)
            as u64,
        manifest_items: manifest.items.len(),
    })
}

pub async fn verify(
    config: &Config,
    ids: &[String],
    hash: bool,
    volume: Option<&str>,
) -> Result<VerifyReport> {
    let options = VerifyOptions {
        ids: ids.to_vec(),
        hash,
        volume: volume.map(str::to_string),
        cancel: None,
        progress: None,
    };
    verify_with_options(config, &options).await
}

pub async fn verify_with_options(config: &Config, options: &VerifyOptions) -> Result<VerifyReport> {
    let (_volume_id, root) = volume_root(config, options.volume.as_deref())?;
    let manifest = Manifest::load(&root)?;
    let mut locks = Lock::load_all(&root)?;
    let ids = &options.ids;
    let hash = options.hash;
    let cancelled = options.cancel.clone();
    let wanted: HashSet<String> = ids
        .iter()
        .flat_map(|chunk| chunk.split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect();
    let mut selected: Vec<(String, String, Option<Lock>)> = Vec::new();
    for item in &manifest.items {
        if !wanted.is_empty() && !wanted.contains(&item.id) {
            continue;
        }
        selected.push((item.id.clone(), item.kind.clone(), locks.remove(&item.id)));
    }
    // Orphan locks: present on disk but not in the manifest. Arca still shows
    // them, because an imported archive may not have a complete manifest.
    if wanted.is_empty() {
        for (id, lock) in locks {
            selected.push((id, lock.repo_type.clone(), Some(lock)));
        }
    } else {
        for id in &wanted {
            if let Some(lock) = locks.remove(id) {
                selected.push((id.clone(), lock.repo_type.clone(), Some(lock)));
            }
        }
    }
    if selected.is_empty() {
        bail!(
            "no items found{}",
            if ids.is_empty() {
                String::new()
            } else {
                format!(" for ids {}", ids.join(", "))
            }
        );
    }
    let mut report = VerifyReport::default();
    for (id, kind, lock) in selected {
        if cancelled
            .as_ref()
            .is_some_and(|token| token.load(Ordering::SeqCst))
        {
            break;
        }
        let Some(lock) = lock else {
            // Manual items have no lock: they are not an error.
            if kind == "manual" {
                continue;
            }
            let item = VerifyItem {
                id: id.clone(),
                files: 0,
                bytes: 0,
                errors: vec!["no lock: item not complete".to_string()],
                hashed: false,
            };
            report.errors += 1;
            if let Some(progress) = &options.progress {
                progress(&item);
            }
            report.items.push(item);
            continue;
        };
        let base = match safe_join(&root, &lock.target) {
            Ok(path) => path,
            Err(err) => {
                let item = VerifyItem {
                    id: id.clone(),
                    files: 0,
                    bytes: 0,
                    errors: vec![format!("unsafe target: {err}")],
                    hashed: false,
                };
                report.errors += 1;
                if let Some(progress) = &options.progress {
                    progress(&item);
                }
                report.items.push(item);
                continue;
            }
        };
        let mut item = VerifyItem {
            id: id.clone(),
            files: 0,
            bytes: 0,
            errors: Vec::new(),
            hashed: hash,
        };
        if kind == "git" || lock.repo_type == "git" {
            if !base.join(".git").is_dir() {
                item.errors.push("missing git repository".to_string());
            }
            item.hashed = false;
            report.errors += item.errors.len();
            if let Some(progress) = &options.progress {
                progress(&item);
            }
            report.items.push(item);
            continue;
        }
        for entry in &lock.files {
            if cancelled
                .as_ref()
                .is_some_and(|token| token.load(Ordering::SeqCst))
            {
                break;
            }
            item.files += 1;
            let path = match safe_join(&base, &entry.path) {
                Ok(path) => path,
                Err(err) => {
                    item.errors
                        .push(format!("{}: unsafe path: {err}", entry.path));
                    continue;
                }
            };
            match std::fs::metadata(&path) {
                Ok(meta) if meta.len() != entry.size => {
                    item.bytes += meta.len();
                    item.errors.push(format!(
                        "{}: wrong size (expected {}, found {})",
                        entry.path,
                        entry.size,
                        meta.len()
                    ));
                }
                Ok(meta) if hash && !entry.sha256.trim().is_empty() => {
                    item.bytes += meta.len();
                    let expected = entry.sha256.trim().to_ascii_lowercase();
                    let path_for_hash = path.clone();
                    let actual =
                        tokio::task::spawn_blocking(move || hf::hash_file_sync(&path_for_hash))
                            .await
                            .context("hash task")??;
                    if !actual.eq_ignore_ascii_case(&expected) {
                        item.errors.push(format!(
                            "{}: wrong SHA256 (expected {}, found {})",
                            entry.path, expected, actual
                        ));
                    }
                }
                Ok(meta) => item.bytes += meta.len(),
                Err(err) => item.errors.push(format!("{}: {err}", entry.path)),
            }
        }
        report.files += item.files;
        report.bytes += item.bytes;
        report.errors += item.errors.len();
        if let Some(progress) = &options.progress {
            progress(&item);
        }
        report.items.push(item);
    }
    Ok(report)
}

pub async fn download(
    config: &Config,
    options: &DownloadOptions,
    progress: ProgressFn,
) -> Result<DownloadReport> {
    let (volume_id, root) = volume_root(config, options.volume.as_deref())?;
    if !options.dry_run
        && config
            .volume(&volume_id)
            .map(|volume| volume.read_only)
            .unwrap_or(false)
    {
        bail!("volume {volume_id} is read-only");
    }
    let manifest = Manifest::load(&root)?;
    let errors = manifest.validate();
    if !errors.is_empty() {
        bail!("invalid manifest: {}", errors.join("; "));
    }
    let selected: Vec<ManifestItem> = select_items(&manifest, &options.selection)?
        .into_iter()
        .cloned()
        .collect();
    if selected.is_empty() {
        return Ok(DownloadReport::default());
    }

    let jobs = options
        .jobs
        .unwrap_or(config.engine.download_jobs)
        .clamp(1, 32);
    let reserve_gb = options
        .reserve_gb
        .unwrap_or(config.engine.reserve_gb)
        .max(0.0);
    let reserve_bytes = (reserve_gb * 1_000_000_000.0) as u64;
    let free = available_space(&root).unwrap_or(0);
    let planned: u64 = selected.iter().map(ManifestItem::expected_bytes).sum();
    let needed = planned + reserve_bytes;
    if options.dry_run {
        return Ok(DownloadReport {
            skipped: selected.len(),
            ..DownloadReport::default()
        });
    }
    if needed > free && !options.force {
        bail!(
            "not enough space on volume {volume_id}: {} free, {} needed (including {:.1} GB reserve)",
            crate::index::human_bytes(free),
            crate::index::human_bytes(needed),
            reserve_gb
        );
    }

    let endpoint = options
        .hf_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(config.engine.hf_endpoint.as_str());
    let token = options
        .hf_token
        .as_ref()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| config.hf_token());
    let client = HfClient::new(endpoint, token)?;
    let cancelled = options
        .cancel
        .clone()
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let mut report = DownloadReport::default();
    for item in selected.iter() {
        if cancelled.load(Ordering::SeqCst) {
            bail!("download canceled");
        }
        let existing = Lock::load(&root, &item.id)?;
        let keep = config.registry.keep_for(&item.id);
        let mut snapshot: Option<crate::retention::SnapshotOutcome> = None;
        if let Some(lock) = &existing {
            if (options.force || options.update)
                && keep > 0
                && lock.target == item.target
                && !lock.files.is_empty()
                && item.kind != "manual"
            {
                // Preserve the bytes an update is about to replace. The
                // descriptor is switched to the snapshot before the download
                // starts, so a failed update cannot leave it pointing at a
                // half-rewritten target.
                match lock_files_present(&root, lock) {
                    Ok(true) => {
                        let meta = crate::release::ReleaseMeta::from_item_and_lock(item, lock);
                        match crate::retention::snapshot_before_update(
                            &root,
                            &volume_id,
                            lock,
                            &item.kind,
                            &meta,
                            item.kind != "git",
                        ) {
                            Ok(outcome) => {
                                if let Some(outcome) = &outcome {
                                    info!(
                                        item = %item.id,
                                        release = %outcome.release,
                                        target = %outcome.target,
                                        copied = outcome.copied,
                                        "previous release snapshotted"
                                    );
                                }
                                snapshot = outcome;
                            }
                            Err(err) => warn!(
                                item = %item.id,
                                "previous release not snapshotted: {err:#}"
                            ),
                        }
                    }
                    Ok(false) => warn!(
                        item = %item.id,
                        "previous release not snapshotted: locked files are incomplete"
                    ),
                    Err(err) => warn!(
                        item = %item.id,
                        "previous release not snapshotted: {err:#}"
                    ),
                }
            }
            if !options.force && !options.update {
                if lock.target != item.target {
                    warn!(
                        item = %item.id,
                        lock_target = %lock.target,
                        target = %item.target,
                        "lock for another target: downloading again to the current target"
                    );
                } else {
                    match lock_files_present(&root, lock) {
                        Ok(true) => {
                            report.skipped += 1;
                            info!(item = %item.id, "already complete, skipping");
                            continue;
                        }
                        Ok(false) => {
                            warn!(item = %item.id, "lock present but files incomplete: resuming");
                        }
                        Err(err) => warn!(item = %item.id, "lock cannot be verified: {err:#}"),
                    }
                }
            }
        }
        let result = match item.kind.as_str() {
            "manual" => {
                report.skipped += 1;
                continue;
            }
            "git" => download_git(config, item, &root, options, cancelled.clone()).await,
            _ if item.is_ollama() => {
                download_ollama_item(
                    config,
                    item,
                    &root,
                    existing.as_ref(),
                    options,
                    jobs,
                    reserve_bytes,
                    cancelled.clone(),
                    progress.clone(),
                    config.registry.blob_store,
                )
                .await
            }
            _ => {
                download_hf_item(
                    config,
                    &client,
                    &manifest,
                    item,
                    &root,
                    existing.as_ref(),
                    options,
                    jobs,
                    reserve_bytes,
                    cancelled.clone(),
                    progress.clone(),
                    config.registry.blob_store,
                )
                .await
            }
        };
        match result {
            Ok(Some(lock)) => {
                let meta = crate::release::ReleaseMeta::from_item_and_lock(item, &lock);
                match crate::release::publish_lock(&root, &lock, &item.kind, &volume_id, &meta) {
                    Ok(outcome) => {
                        if outcome.descriptor_written {
                            info!(
                                item = %item.id,
                                release = %outcome.descriptor.release,
                                aliases = outcome.aliases_written,
                                "release descriptor written"
                            );
                        }
                        for warning in outcome.warnings {
                            warn!(item = %item.id, "{warning}");
                        }
                        if let Some(snap) = &snapshot {
                            if snap.release == outcome.descriptor.release
                                && outcome.descriptor.materialization.mode != "snapshot"
                            {
                                // The update produced the same release: the
                                // snapshot is redundant and the descriptor
                                // already points at the live target again.
                                match crate::retention::discard_snapshot(
                                    &root,
                                    &item.id,
                                    &snap.release,
                                ) {
                                    Ok(true) => info!(
                                        item = %item.id,
                                        release = %snap.release,
                                        "unchanged release snapshot removed"
                                    ),
                                    Ok(false) => {}
                                    Err(err) => warn!(
                                        item = %item.id,
                                        "unchanged release snapshot not removed: {err:#}"
                                    ),
                                }
                            }
                        }
                        if keep > 0 {
                            match crate::retention::prune(&root, &volume_id, &item.id, keep, true) {
                                Ok(report) if report.removed > 0 => info!(
                                    item = %item.id,
                                    kept = report.kept,
                                    removed = report.removed,
                                    snapshots = report.snapshot_dirs_removed,
                                    "release retention applied"
                                ),
                                Ok(_) => {}
                                Err(err) => {
                                    warn!(item = %item.id, "release retention failed: {err:#}")
                                }
                            }
                        }
                    }
                    Err(err) => {
                        warn!(item = %item.id, "release descriptor not written: {err:#}");
                    }
                }
                report.bytes += lock.total_bytes;
                report.done += 1;
                if config.registry.blob_store {
                    let hardlink = item.kind != "git";
                    let stored = crate::blob::ingest_lock(&root, &lock, hardlink);
                    for warning in stored.warnings {
                        warn!(item = %item.id, "{warning}");
                    }
                    if stored.objects_added > 0 || stored.materialized > 0 {
                        info!(
                            item = %item.id,
                            objects = stored.objects_added,
                            reused = stored.objects_reused,
                            materialized = stored.materialized,
                            "blob store updated"
                        );
                    }
                }
            }
            Ok(None) => {
                report.skipped += 1;
            }
            Err(err) => {
                let detail = format!("{err:#}");
                warn!(item = %item.id, "download failed: {detail}");
                report.errors.push((item.id.clone(), detail));
                report.failed += 1;
            }
        }
    }
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
async fn download_hf_item(
    config: &Config,
    client: &HfClient,
    manifest: &Manifest,
    item: &ManifestItem,
    root: &Path,
    existing: Option<&Lock>,
    options: &DownloadOptions,
    jobs: u32,
    reserve_bytes: u64,
    cancelled: Arc<AtomicBool>,
    progress: ProgressFn,
    blob_store: bool,
) -> Result<Option<Lock>> {
    if cancelled.load(Ordering::SeqCst) {
        bail!("download canceled");
    }
    let use_lock = existing.is_some() && !options.force && !options.update;
    let revision_requested = if use_lock {
        existing
            .map(|lock| {
                let value = lock.revision_requested.trim();
                if value.is_empty() {
                    lock.commit.clone()
                } else {
                    value.to_string()
                }
            })
            .unwrap_or_else(|| item.revision().to_string())
    } else {
        item.revision().to_string()
    };
    let (commit, mut repo_meta) = if use_lock {
        let commit = existing
            .map(|lock| lock.commit.clone())
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| revision_requested.clone());
        let meta = existing.and_then(|lock| lock.repo_meta.clone());
        (commit, meta)
    } else {
        let meta = client
            .repo_meta(item.repo_type(), &item.repo, &revision_requested)
            .await?;
        let license = meta.license.unwrap_or_default();
        let license_source = if license.trim().is_empty() {
            String::new()
        } else {
            "huggingface-card".to_string()
        };
        let captured = archive::RepoMetadata {
            license,
            license_source,
            gated: meta.gated,
            last_modified: meta.last_modified.unwrap_or_default(),
            used_storage: meta.used_storage.unwrap_or_default(),
            documentation: Vec::new(),
            bundle: None,
        };
        (meta.sha, Some(captured))
    };
    if commit.trim().is_empty() {
        bail!("empty commit for {}", item.id);
    }
    let mut files = client.tree(item.repo_type(), &item.repo, &commit).await?;
    files = resolve_files(item, &manifest.defaults, files)?;
    if files.is_empty() {
        bail!("no file selection for {}", item.id);
    }
    let expected: u64 = files.iter().map(|file| file.size).sum();
    let free = available_space(root).unwrap_or(0);
    if expected + reserve_bytes > free && !options.force {
        bail!(
            "not enough space for {}: {} needed ({} free)",
            item.id,
            crate::index::human_bytes(expected + reserve_bytes),
            crate::index::human_bytes(free)
        );
    }

    let target_root = safe_join(root, &item.target)?;
    tokio::fs::create_dir_all(&target_root)
        .await
        .with_context(|| format!("cannot create {}", target_root.display()))?;
    let semaphore = Arc::new(Semaphore::new(jobs as usize));
    let bytes_done = Arc::new(AtomicU64::new(0));
    let files_done = Arc::new(AtomicUsize::new(0));
    let total_files = files.len();
    // `update` resolves a new revision: an existing file may legitimately have
    // a different size or hash and must be replaced. Identical content is still
    // detected by hash and not downloaded again.
    let force = options.force || options.update;

    // Partial files are read again to seed the SHA-256 state before the Range
    // request. On multi-gigabyte models that check can take minutes, so report
    // what is already on disk instead of starting the job view at zero.
    let mut inflight = HashMap::new();
    let mut resumed_bytes = 0u64;
    for file in &files {
        let path = safe_join(&target_root, &file.path)?;
        if !force {
            if let Ok(meta) = tokio::fs::metadata(&path).await {
                if meta.len() == file.size {
                    // The final file is already there; download_file will verify
                    // it and ignore any stale part left by an earlier crash.
                    continue;
                }
            }
        }
        if let Ok(meta) = tokio::fs::metadata(hf::part_path(&path)).await {
            let offset = meta.len().min(file.size);
            if offset > 0 {
                resumed_bytes = resumed_bytes.saturating_add(offset);
                inflight.insert(file.path.clone(), offset);
            }
        }
    }
    if resumed_bytes > 0 {
        progress(FileProgress {
            path: String::new(),
            bytes_done: resumed_bytes,
            bytes_total: expected,
            files_done: 0,
            files_total: total_files,
            phase: "resume",
        });
    }
    let inflight = Arc::new(Mutex::new(inflight));

    let mut set: JoinSet<Result<FileEntry>> = JoinSet::new();
    for file in files {
        let permit = semaphore.clone().acquire_owned().await?;
        let client = client.clone();
        let repo = item.repo.clone();
        let repo_type = item.repo_type().to_string();
        let commit = commit.clone();
        let target_root = target_root.clone();
        let root = root.to_path_buf();
        let cancelled = cancelled.clone();
        let bytes_done = bytes_done.clone();
        let files_done = files_done.clone();
        let inflight = inflight.clone();
        let progress = progress.clone();
        set.spawn(async move {
            let _permit = permit;
            if cancelled.load(Ordering::SeqCst) {
                bail!("download canceled");
            }
            let path = safe_join(&target_root, &file.path)?;
            let file_progress = {
                let bytes_done = bytes_done.clone();
                let files_done = files_done.clone();
                let inflight = inflight.clone();
                let progress = progress.clone();
                let path_name = file.path.clone();
                Arc::new(move |update: FileProgress| {
                    if update.phase == "hash" {
                        progress(FileProgress {
                            path: update.path,
                            bytes_done: update.bytes_done,
                            bytes_total: update.bytes_total,
                            files_done: files_done.load(Ordering::SeqCst),
                            files_total: total_files,
                            phase: "hash",
                        });
                        return;
                    }
                    let done = {
                        let mut inflight =
                            inflight.lock().unwrap_or_else(|poison| poison.into_inner());
                        inflight.insert(path_name.clone(), update.bytes_done);
                        bytes_done.load(Ordering::SeqCst) + inflight.values().copied().sum::<u64>()
                    };
                    progress(FileProgress {
                        path: path_name.clone(),
                        bytes_done: done,
                        bytes_total: expected,
                        files_done: files_done.load(Ordering::SeqCst),
                        files_total: total_files,
                        phase: "download",
                    });
                }) as ProgressFn
            };
            let hash = download_file_with_retry(
                &client,
                &repo_type,
                &repo,
                &commit,
                &file,
                &path,
                force,
                file_progress,
                cancelled.clone(),
            )
            .await?;
            {
                let mut inflight = inflight.lock().unwrap_or_else(|poison| poison.into_inner());
                inflight.remove(&file.path);
                bytes_done.fetch_add(file.size, Ordering::SeqCst);
            }
            if blob_store {
                match crate::blob::link_verified_target(&root, &path, &hash, file.size) {
                    Ok(true) => {}
                    Ok(false) => debug!(
                        path = %file.path,
                        "object store link unavailable; target stays independent"
                    ),
                    Err(err) => warn!(
                        path = %file.path,
                        "object store link failed: {err:#}"
                    ),
                }
            }
            files_done.fetch_add(1, Ordering::SeqCst);
            Ok(FileEntry {
                path: file.path,
                size: file.size,
                sha256: hash,
            })
        });
    }

    let mut entries = Vec::new();
    let mut first_error: Option<anyhow::Error> = None;
    while let Some(result) = set.join_next().await {
        match result {
            Ok(Ok(entry)) => entries.push(entry),
            Ok(Err(err)) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
                cancelled.store(true, Ordering::SeqCst);
                set.abort_all();
            }
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(anyhow!("download task ended: {err}"));
                }
                cancelled.store(true, Ordering::SeqCst);
                set.abort_all();
            }
        }
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    progress(FileProgress {
        path: String::new(),
        bytes_done: expected,
        bytes_total: expected,
        files_done: total_files,
        files_total: total_files,
        phase: "download",
    });
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    if let Some(meta) = repo_meta.as_mut() {
        meta.documentation = entries
            .iter()
            .filter(|entry| {
                archive::is_documentation_path(&entry.path)
                    || item_documentation_match(item, &entry.path)
            })
            .map(|entry| entry.path.clone())
            .collect();
    }
    let repo_type = item.repo_type().to_string();
    let (source_url, source_revision_url) = archive::source_links(&item.repo, &repo_type, &commit);
    let mut lock = Lock {
        id: item.id.clone(),
        repo: item.repo.clone(),
        repo_type,
        commit,
        revision_requested,
        downloaded_at: archive::now_iso(),
        source_url,
        source_revision_url,
        target: item.target.clone(),
        total_bytes: entries.iter().map(|entry| entry.size).sum(),
        files: entries,
        selection: item
            .select
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .context("serializing selection")?,
        repo_meta,
        piece_size: None,
        pieces: None,
        piece_protocol: None,
        info_dict: None,
    };
    crate::trust::enforce_lock(
        config,
        root,
        None,
        false,
        &lock,
        Some(item),
        crate::trust::TrustScope::Import,
        false,
    )?;
    lock.write(root)?;
    Ok(Some(lock))
}

#[allow(clippy::too_many_arguments)]
async fn download_ollama_item(
    config: &Config,
    item: &ManifestItem,
    root: &Path,
    existing: Option<&Lock>,
    options: &DownloadOptions,
    jobs: u32,
    reserve_bytes: u64,
    cancelled: Arc<AtomicBool>,
    progress: ProgressFn,
    blob_store: bool,
) -> Result<Option<Lock>> {
    let lock = crate::ollama::download_bundle(
        &config.registry,
        item,
        root,
        existing,
        options.force || options.update,
        jobs,
        reserve_bytes,
        cancelled,
        progress,
        blob_store,
        Some(config),
    )
    .await?;
    Ok(Some(lock))
}

#[allow(clippy::too_many_arguments)]
async fn download_file_with_retry(
    client: &HfClient,
    repo_type: &str,
    repo: &str,
    commit: &str,
    file: &RepoFile,
    target: &Path,
    force: bool,
    progress: ProgressFn,
    cancelled: Arc<AtomicBool>,
) -> Result<String> {
    const MAX_ATTEMPTS: u32 = 3;
    let mut attempt = 0;
    loop {
        attempt += 1;
        match client
            .download_file(
                repo_type,
                repo,
                commit,
                file,
                target,
                force,
                progress.clone(),
                cancelled.clone(),
            )
            .await
        {
            Ok(hash) => return Ok(hash),
            Err(err) => {
                let message = format!("{err:#}");
                if attempt >= MAX_ATTEMPTS
                    || cancelled.load(Ordering::SeqCst)
                    || !retryable_download_error(&message)
                {
                    return Err(err);
                }
                warn!(
                    path = %file.path,
                    attempt,
                    error = %message,
                    "download interrupted, retrying"
                );
                tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
            }
        }
    }
}

fn retryable_download_error(message: &str) -> bool {
    const FATAL: [&str; 11] = [
        "canceled",
        "access denied",
        "not found",
        "HTTP 404",
        "wrong SHA256",
        "unsafe path",
        "not enough space",
        "use --force",
        "gated",
        "no file",
        "received ",
    ];
    !FATAL.iter().any(|needle| message.contains(needle))
}

async fn download_git(
    config: &Config,
    item: &ManifestItem,
    root: &Path,
    options: &DownloadOptions,
    cancelled: Arc<AtomicBool>,
) -> Result<Option<Lock>> {
    if cancelled.load(Ordering::SeqCst) {
        bail!("download canceled");
    }
    let target = safe_join(root, &item.target)?;
    let parent = target
        .parent()
        .ok_or_else(|| anyhow!("git target without parent"))?;
    tokio::fs::create_dir_all(parent).await?;
    let git = which_git().ok_or_else(|| anyhow!("git not found in PATH"))?;
    let is_repo = target.join(".git").exists();
    if target.exists() && target.read_dir()?.next().is_some() && !is_repo {
        bail!(
            "{} exists, is not a git repo, and is not empty",
            target.display()
        );
    }
    if is_repo {
        let status = tokio::process::Command::new(&git)
            .arg("-C")
            .arg(&target)
            .args(["fetch", "--depth", "1", "origin", "HEAD"])
            .status()
            .await?;
        if !status.success() {
            bail!("git fetch failed in {}", target.display());
        }
        let status = tokio::process::Command::new(&git)
            .arg("-C")
            .arg(&target)
            .args(["reset", "--hard", "FETCH_HEAD"])
            .status()
            .await?;
        if !status.success() {
            bail!("git reset failed in {}", target.display());
        }
    } else {
        let mut command = tokio::process::Command::new(&git);
        command.arg("clone");
        if !options.force {
            command.args(["--depth", "1"]);
        }
        command.arg(&item.repo).arg(&target);
        let status = command.status().await?;
        if !status.success() {
            bail!("git clone failed for {}", item.repo);
        }
    }
    let output = tokio::process::Command::new(&git)
        .arg("-C")
        .arg(&target)
        .args(["rev-parse", "HEAD"])
        .output()
        .await?;
    if !output.status.success() {
        bail!("git rev-parse failed in {}", target.display());
    }
    let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let total_bytes = dir_size(&target).unwrap_or(0);
    let (source_url, source_revision_url) = archive::source_links(&item.repo, "git", &commit);
    let mut lock = Lock {
        id: item.id.clone(),
        repo: item.repo.clone(),
        repo_type: "git".to_string(),
        commit,
        revision_requested: item.revision().to_string(),
        downloaded_at: archive::now_iso(),
        source_url,
        source_revision_url,
        target: item.target.clone(),
        total_bytes,
        files: Vec::new(),
        selection: None,
        repo_meta: None,
        piece_size: None,
        pieces: None,
        piece_protocol: None,
        info_dict: None,
    };
    crate::trust::enforce_lock(
        config,
        root,
        None,
        false,
        &lock,
        Some(item),
        crate::trust::TrustScope::Import,
        false,
    )?;
    lock.write(root)?;
    Ok(Some(lock))
}

fn which_git() -> Option<PathBuf> {
    let candidates = if cfg!(windows) {
        vec!["git.exe", "git"]
    } else {
        vec!["git"]
    };
    for candidate in candidates {
        if let Ok(path) = which(candidate) {
            return Some(path);
        }
    }
    None
}

fn which(name: &str) -> Result<PathBuf> {
    let path = std::env::var_os("PATH").ok_or_else(|| anyhow!("PATH missing"))?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    bail!("{name} not found")
}

fn dir_size(path: &Path) -> Result<u64> {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                total += meta.len();
            }
        }
    }
    Ok(total)
}

/// Validates an item's patterns offline: used before saving the manifest.
pub fn validate_patterns(item: &ManifestItem, defaults: &archive::Defaults) -> Result<()> {
    if let Some(select) = &item.select {
        if select.pattern.trim().is_empty() {
            bail!("select without pattern in {}", item.id);
        }
        build_glob(&select.pattern)
            .with_context(|| format!("invalid select pattern in {}", item.id))?;
        for extra in &select.extra {
            build_glob(extra)
                .with_context(|| format!("invalid extra pattern in {}: {extra}", item.id))?;
        }
        return Ok(());
    }
    let (allow, ignore) = item.patterns(defaults);
    build_globset(&allow).with_context(|| format!("invalid allow pattern in {}", item.id))?;
    build_globset(&ignore).with_context(|| format!("invalid ignore pattern in {}", item.id))?;
    Ok(())
}

pub fn resolve_files(
    item: &ManifestItem,
    defaults: &archive::Defaults,
    files: Vec<RepoFile>,
) -> Result<Vec<RepoFile>> {
    if files.is_empty() {
        bail!("no files found for {}", item.id);
    }
    let mut selected: BTreeMap<String, RepoFile> = if let Some(select) = &item.select {
        resolve_select(item, select, files.clone())?
            .into_iter()
            .map(|file| (file.path.clone(), file))
            .collect()
    } else {
        let (allow, ignore) = item.patterns(defaults);
        let allow = build_globset(&allow)?;
        let ignore = build_globset(&ignore)?;
        files
            .iter()
            .filter(|file| allow.is_match(&file.path) && !ignore.is_match(&file.path))
            .cloned()
            .map(|file| (file.path.clone(), file))
            .collect()
    };
    if selected.is_empty() {
        bail!("allow/ignore select no files for {}", item.id);
    }
    add_documentation(item, &files, &mut selected)?;
    Ok(selected.into_values().collect())
}

/// Licence and model-card files are part of the archival contract: always keep
/// them even when `allow` / `ignore` / `select` target only weights. `docs`
/// adds explicit paths or globs on top of the root-level defaults.
fn add_documentation(
    item: &ManifestItem,
    files: &[RepoFile],
    selected: &mut BTreeMap<String, RepoFile>,
) -> Result<()> {
    let patterns: Vec<_> = item
        .docs
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(|value| {
            build_glob(value)
                .map(|glob| glob.compile_matcher())
                .with_context(|| format!("invalid docs pattern in {}: {value}", item.id))
        })
        .collect::<Result<_>>()?;
    for file in files {
        if selected.contains_key(&file.path) {
            continue;
        }
        if is_root_documentation(&file.path)
            || patterns.iter().any(|matcher| matcher.is_match(&file.path))
        {
            selected.insert(file.path.clone(), file.clone());
        }
    }
    Ok(())
}

fn is_root_documentation(path: &str) -> bool {
    if path.contains('/') || path.contains('\\') {
        return false;
    }
    let name = path.to_ascii_uppercase();
    [
        "README",
        "LICENSE",
        "LICENCE",
        "COPYING",
        "NOTICE",
        "AUTHORS",
        "THIRD_PARTY",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

fn item_documentation_match(item: &ManifestItem, path: &str) -> bool {
    item.docs
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .any(|value| {
            build_glob(value)
                .map(|glob| glob.compile_matcher().is_match(path))
                .unwrap_or(false)
        })
}

fn resolve_select(
    item: &ManifestItem,
    select: &Select,
    files: Vec<RepoFile>,
) -> Result<Vec<RepoFile>> {
    if select.pattern.trim().is_empty() {
        bail!("select without pattern in {}", item.id);
    }
    let pattern = build_glob(&select.pattern)
        .with_context(|| format!("invalid select pattern in {}: {}", item.id, select.pattern))?;
    let mut matched: Vec<RepoFile> = files
        .iter()
        .filter(|file| pattern.compile_matcher().is_match(&file.path))
        .cloned()
        .collect();
    matched.sort_by(|a, b| a.path.cmp(&b.path));
    if matched.is_empty() {
        bail!(
            "select: no files for pattern {:?} in {}",
            select.pattern,
            item.repo
        );
    }
    let chosen: Vec<RepoFile> = if select.count > 0 && select.count < matched.len() {
        if select.spread && select.count > 1 {
            let mut indexes = BTreeSet::new();
            for i in 0..select.count {
                let raw = i as f64 * (matched.len() - 1) as f64 / (select.count - 1) as f64;
                indexes.insert(raw.round_ties_even() as usize);
            }
            indexes
                .into_iter()
                .map(|index| matched[index].clone())
                .collect()
        } else {
            matched.iter().take(select.count).cloned().collect()
        }
    } else {
        matched
    };
    let mut map: BTreeMap<String, RepoFile> = chosen
        .into_iter()
        .map(|file| (file.path.clone(), file))
        .collect();
    for extra in &select.extra {
        let glob = build_glob(extra)
            .with_context(|| format!("invalid extra pattern in {}: {extra}", item.id))?;
        let matcher = glob.compile_matcher();
        for file in &files {
            if matcher.is_match(&file.path) {
                map.insert(file.path.clone(), file.clone());
            }
        }
    }
    Ok(map.into_values().collect())
}

fn build_glob(pattern: &str) -> Result<Glob> {
    let mut builder = GlobBuilder::new(pattern);
    // Legacy patterns use case-insensitive matching on Windows: the same
    // patterns must keep selecting the same files.
    builder.case_insensitive(cfg!(windows));
    builder
        .build()
        .with_context(|| format!("invalid pattern: {pattern}"))
}

fn build_globset(patterns: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        builder.add(build_glob(pattern)?);
    }
    builder.build().context("invalid glob set")
}

pub fn safe_join(base: &Path, relative: &str) -> Result<PathBuf> {
    let relative = relative.replace('\\', "/");
    let path = Path::new(&relative);
    if !archive::safe_relative(path) {
        bail!("unsafe path: {relative}");
    }
    Ok(base.join(path))
}

pub fn lock_files_present(root: &Path, lock: &Lock) -> Result<bool> {
    let base = safe_join(root, &lock.target)?;
    for file in &lock.files {
        let path = safe_join(&base, &file.path)?;
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() == file.size => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Defaults, PatternSet};
    use serde_json::Value;

    fn item(id: &str, kind: &str, tier: &str, size_gb: f64) -> ManifestItem {
        ManifestItem {
            id: id.to_string(),
            family: String::new(),
            kind: kind.to_string(),
            repo: format!("demo/{id}"),
            category: "01_llm".to_string(),
            tier: tier.to_string(),
            format: "bf16".to_string(),
            size_gb,
            license: "mit".to_string(),
            gated: Value::Bool(false),
            redistributable: Value::Bool(true),
            target: format!("01_modelli/{id}"),
            revision: None,
            role: String::new(),
            notes: String::new(),
            tags: Vec::new(),
            allow: None,
            ignore: None,
            select: None,
            docs: Vec::new(),
            download_last: false,
            variant: String::new(),
        }
    }

    fn repo_file(path: &str) -> RepoFile {
        RepoFile {
            path: path.to_string(),
            size: 10,
            sha256: None,
        }
    }

    #[test]
    fn selects_cumulative_tiers_and_sorts() {
        let manifest = Manifest {
            schema: 1,
            archive: Default::default(),
            defaults: Defaults::default(),
            items: vec![
                item("b", "model", "core", 2.0),
                item("a", "model", "core", 5.0),
                item("c", "dataset", "extended", 1.0),
                item("d", "model", "optional", 9.0),
            ],
        };
        let selected = select_items(
            &manifest,
            &SelectionOptions {
                tier: "extended".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let ids: Vec<&str> = selected.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c"]);
    }

    #[test]
    fn only_reports_missing_ids() {
        let manifest = Manifest {
            schema: 1,
            archive: Default::default(),
            defaults: Defaults::default(),
            items: vec![item("a", "model", "core", 1.0)],
        };
        let err = select_items(
            &manifest,
            &SelectionOptions {
                only: vec!["a,missing".to_string()],
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("missing"));
    }

    #[test]
    fn allow_ignore_use_item_patterns() {
        let mut entry = item("a", "dataset", "core", 1.0);
        entry.allow = Some(vec!["data/*.parquet".to_string(), "README.md".to_string()]);
        let files = vec![
            repo_file("data/train.parquet"),
            repo_file("data/train.json"),
            repo_file("README.md"),
        ];
        let selected = resolve_files(&entry, &Defaults::default(), files).unwrap();
        let paths: Vec<&str> = selected.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec!["README.md", "data/train.parquet"]);
    }

    #[test]
    fn weights_only_selection_keeps_readme_and_licence() {
        let mut entry = item("a", "model", "core", 1.0);
        entry.allow = Some(vec!["*.safetensors".to_string()]);
        let files = vec![
            repo_file("model.safetensors"),
            repo_file("README.md"),
            repo_file("LICENSE"),
            repo_file("NOTICE.txt"),
            repo_file("sub/README.md"),
        ];
        let selected = resolve_files(&entry, &Defaults::default(), files).unwrap();
        let paths: Vec<&str> = selected.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["LICENSE", "NOTICE.txt", "README.md", "model.safetensors"]
        );
    }

    #[test]
    fn docs_field_adds_explicit_card_files() {
        let mut entry = item("a", "model", "core", 1.0);
        entry.allow = Some(vec!["*.safetensors".to_string()]);
        entry.ignore = Some(vec!["*.md".to_string()]);
        entry.docs = vec!["cards/*.md".to_string()];
        let files = vec![
            repo_file("model.safetensors"),
            repo_file("cards/model-card.md"),
            repo_file("other.md"),
        ];
        let selected = resolve_files(&entry, &Defaults::default(), files).unwrap();
        let paths: Vec<&str> = selected.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec!["cards/model-card.md", "model.safetensors"]);
    }

    #[test]
    fn explicit_allow_drops_default_ignore() {
        let mut entry = item("a", "model", "core", 1.0);
        entry.allow = Some(vec!["*.gguf".to_string()]);
        let defaults = Defaults {
            model: PatternSet {
                allow: vec!["*".to_string()],
                ignore: vec!["*.gguf".to_string()],
            },
            ..Default::default()
        };
        let files = vec![repo_file("model.gguf")];
        let selected = resolve_files(&entry, &defaults, files).unwrap();
        assert_eq!(selected.len(), 1);
    }

    #[test]
    fn globs_follow_platform_case_rules() {
        let mut entry = item("a", "model", "core", 1.0);
        entry.allow = Some(vec!["*.SAFETENSORS".to_string()]);
        let files = vec![
            repo_file("model.safetensors"),
            repo_file("sub/WEIGHTS.SAFETENSORS"),
        ];
        let selected = resolve_files(&entry, &Defaults::default(), files).unwrap();
        assert_eq!(selected.len(), if cfg!(windows) { 2 } else { 1 });
    }

    #[tokio::test]
    async fn download_stops_when_cancelled() {
        let root = mock_root("cancel");
        let config = mock_config(&root, "http://127.0.0.1:9".to_string());
        mock_manifest(&root);
        let options = DownloadOptions {
            cancel: Some(Arc::new(AtomicBool::new(true))),
            ..mock_options()
        };
        let err = download(&config, &options, no_progress())
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("canceled"));
    }

    #[test]
    fn select_spreads_shards_and_extras() {
        let mut entry = item("a", "dataset", "core", 1.0);
        entry.select = Some(Select {
            pattern: "data/*.parquet".to_string(),
            count: 3,
            spread: true,
            extra: vec!["README.md".to_string()],
        });
        let files = vec![
            repo_file("data/0.parquet"),
            repo_file("data/1.parquet"),
            repo_file("data/2.parquet"),
            repo_file("data/3.parquet"),
            repo_file("data/4.parquet"),
            repo_file("README.md"),
        ];
        let selected = resolve_files(&entry, &Defaults::default(), files).unwrap();
        let paths: Vec<&str> = selected.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "README.md",
                "data/0.parquet",
                "data/2.parquet",
                "data/4.parquet"
            ]
        );
    }

    #[test]
    fn plan_does_not_trust_lock_for_another_target() {
        let root = mock_root("plantarget");
        let config = mock_config(&root, "http://127.0.0.1:9".to_string());
        mock_manifest(&root);
        let other = root.join("01_modelli/old");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("README.md"), b"demo").unwrap();
        let mut lock = Lock {
            id: "demo".to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: archive::now_iso(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/old".to_string(),
            total_bytes: 4,
            files: vec![FileEntry {
                path: "README.md".to_string(),
                size: 4,
                sha256: String::new(),
            }],
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        };
        lock.write(&root).unwrap();

        let report = plan(&config, &SelectionOptions::default(), None, None).unwrap();
        assert_eq!(report.rows.len(), 1);
        assert_eq!(report.rows[0].status, PlanStatus::Planned);
        assert!(report.rows[0].detail.contains("another target"));
    }

    #[test]
    fn plan_uses_the_requested_reserve() {
        let root = mock_root("planreserve");
        let config = mock_config(&root, "http://127.0.0.1:9".to_string());
        mock_manifest(&root);

        let report = plan(&config, &SelectionOptions::default(), None, Some(1800.0)).unwrap();
        assert_eq!(report.reserve_bytes, 1_800_000_000_000);

        let report = plan(&config, &SelectionOptions::default(), None, None).unwrap();
        assert_eq!(report.reserve_bytes, 0);
    }

    #[test]
    fn retries_only_transient_download_errors() {
        assert!(retryable_download_error("HTTP 500"));
        assert!(retryable_download_error("I/O operation aborted"));
        assert!(!retryable_download_error("access denied: gated repo"));
        assert!(!retryable_download_error("file not found on Hugging Face"));
        assert!(!retryable_download_error("wrong SHA256"));
        assert!(!retryable_download_error("received 7 bytes instead of 6"));
        assert!(!retryable_download_error("download canceled"));
    }

    #[test]
    fn safe_join_rejects_traversal() {
        assert!(safe_join(Path::new("D:/archive"), "a/b").is_ok());
        assert!(safe_join(Path::new("D:/archive"), r"a\b").is_ok());
        assert!(safe_join(Path::new("D:/archive"), "../x").is_err());
        assert!(safe_join(Path::new("D:/archive"), "C:/x").is_err());
        assert!(safe_join(Path::new("D:/archive"), r"C:\x").is_err());
        assert!(safe_join(Path::new("D:/archive"), r"\\server\share").is_err());
    }

    // ---- Native engine against a fake Hugging Face ----------------------

    use crate::config::{EngineConfig, VolumeConfig};
    use axum::body::Body;
    use axum::extract::{Path as AxumPath, State};
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::Router;
    use serde_json::json;
    use std::sync::Mutex;

    #[derive(Clone)]
    struct MockFile {
        path: &'static str,
        content: &'static [u8],
        lfs: bool,
    }

    #[derive(Clone)]
    struct MockState {
        files: Arc<Vec<MockFile>>,
        bad_lfs: bool,
        range_seen: Arc<Mutex<Option<String>>>,
    }

    async fn mock_info() -> impl IntoResponse {
        axum::Json(json!({"sha": "abc123"}))
    }

    async fn mock_tree(State(state): State<MockState>) -> impl IntoResponse {
        let entries: Vec<Value> = state
            .files
            .iter()
            .map(|file| {
                let mut entry = json!({
                    "type": "file",
                    "path": file.path,
                    "size": file.content.len(),
                });
                if file.lfs {
                    let sha = if state.bad_lfs {
                        "0".repeat(64)
                    } else {
                        crate::hf::hash_bytes(file.content)
                    };
                    entry["lfs"] = json!({"oid": sha});
                }
                entry
            })
            .collect();
        axum::Json(Value::Array(entries))
    }

    async fn mock_file(
        State(state): State<MockState>,
        headers: HeaderMap,
        AxumPath((_rev, path)): AxumPath<(String, String)>,
    ) -> Response {
        let Some(file) = state.files.iter().find(|file| file.path == path) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let range = headers
            .get(header::RANGE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        if let Some(value) = &range {
            *state.range_seen.lock().unwrap() = Some(value.clone());
        }
        let total = file.content.len();
        let start = range
            .as_deref()
            .and_then(|value| value.strip_prefix("bytes="))
            .and_then(|value| value.split('-').next())
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|start| *start <= total)
            .unwrap_or(0);
        let body = file.content[start..].to_vec();
        let mut response = Response::new(Body::from(body));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        if start > 0 {
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            response.headers_mut().insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes {start}-{}/{total}", total - 1)).unwrap(),
            );
        }
        response
    }

    async fn start_mock(bad_lfs: bool) -> (String, MockState) {
        let state = MockState {
            files: Arc::new(vec![
                MockFile {
                    path: "model.safetensors",
                    content: b"fake-weights-for-the-native-engine-test",
                    lfs: true,
                },
                MockFile {
                    path: "README.md",
                    content: b"# demo\n",
                    lfs: false,
                },
            ]),
            bad_lfs,
            range_seen: Arc::new(Mutex::new(None)),
        };
        let app = Router::new()
            .route("/api/models/demo/tiny/revision/{rev}", get(mock_info))
            .route("/api/models/demo/tiny/tree/{rev}", get(mock_tree))
            .route("/demo/tiny/resolve/{rev}/{*path}", get(mock_file))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), state)
    }

    fn mock_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-engine-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn mock_config(root: &Path, endpoint: String) -> Config {
        Config {
            server: Default::default(),
            admin: Default::default(),
            engine: EngineConfig {
                hf_endpoint: endpoint,
                hf_token: String::new(),
                hf_token_env: "ARCA_TEST_TOKEN_UNUSED".to_string(),
                download_jobs: 2,
                reserve_gb: 0.0,
            },
            sharing: Default::default(),
            registry: Default::default(),
            trust: Default::default(),
            volumes: vec![VolumeConfig {
                id: "v".to_string(),
                root: root.to_path_buf(),
                read_only: false,
            }],
        }
    }

    fn mock_manifest(root: &Path) -> Manifest {
        let mut manifest = Manifest::empty(root, "Test");
        let mut entry = item("demo", "model", "core", 0.0);
        entry.repo = "demo/tiny".to_string();
        entry.target = "01_modelli/demo".to_string();
        entry.allow = Some(vec!["*".to_string()]);
        manifest.items.push(entry);
        manifest.save(root).unwrap();
        manifest
    }

    fn mock_options() -> DownloadOptions {
        DownloadOptions {
            selection: SelectionOptions {
                only: vec!["demo".to_string()],
                ..Default::default()
            },
            jobs: Some(2),
            reserve_gb: Some(0.0),
            ..Default::default()
        }
    }

    fn no_progress() -> ProgressFn {
        Arc::new(|_: FileProgress| {})
    }

    #[tokio::test]
    async fn verify_skips_manual_items_and_checks_git_repo() {
        let root = mock_root("verifykinds");
        let config = mock_config(&root, "http://127.0.0.1:9".to_string());
        let mut manifest = Manifest::empty(&root, "Test");
        let mut git = item("repo", "git", "core", 0.0);
        git.repo = "https://example.invalid/repo.git".to_string();
        git.target = "03_software/repo".to_string();
        let mut manual = item("wheels", "manual", "core", 0.0);
        manual.target = "03_software/wheels".to_string();
        manifest.items.extend([git, manual]);
        manifest.save(&root).unwrap();

        let target = root.join("03_software/repo");
        std::fs::create_dir_all(target.join(".git")).unwrap();
        let mut lock = Lock {
            id: "repo".to_string(),
            repo: "https://example.invalid/repo.git".to_string(),
            repo_type: "git".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: archive::now_iso(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "03_software/repo".to_string(),
            total_bytes: 0,
            files: Vec::new(),
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        };
        lock.write(&root).unwrap();

        let report = verify(&config, &[], false, None).await.unwrap();
        assert_eq!(report.errors, 0);
        assert_eq!(report.items.len(), 1);
        assert_eq!(report.items[0].id, "repo");

        let manual = verify(&config, &["wheels".to_string()], false, None)
            .await
            .unwrap();
        assert_eq!(manual.errors, 0);
        assert!(manual.items.is_empty());

        std::fs::remove_dir(target.join(".git")).unwrap();
        let broken = verify(&config, &["repo".to_string()], false, None)
            .await
            .unwrap();
        assert_eq!(broken.errors, 1);
        assert!(broken.items[0].errors[0].contains("git"));
    }

    #[tokio::test]
    async fn native_download_writes_lock_and_skips_on_second_run() {
        let (endpoint, _state) = start_mock(false).await;
        let root = mock_root("download");
        let config = mock_config(&root, endpoint);
        mock_manifest(&root);

        let report = download(&config, &mock_options(), no_progress())
            .await
            .unwrap();
        assert_eq!(report.done, 1, "{:?}", report.errors);
        assert_eq!(report.failed, 0, "{:?}", report.errors);
        assert_eq!(report.errors.len(), 0);

        let lock = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(lock.commit, "abc123");
        assert_eq!(lock.files.len(), 2);
        assert_eq!(
            lock.total_bytes,
            lock.files.iter().map(|file| file.size).sum::<u64>()
        );
        for file in &lock.files {
            assert_eq!(file.sha256.len(), 64);
            let path = root.join(&lock.target).join(&file.path);
            let metadata = std::fs::metadata(&path).unwrap();
            assert_eq!(metadata.len(), file.size);
        }
        let checksums =
            std::fs::read_to_string(root.join("00_meta/checksums/demo.sha256")).unwrap();
        assert_eq!(checksums.lines().count(), 2);

        let verified = verify(&config, &["demo".to_string()], true, None)
            .await
            .unwrap();
        assert_eq!(verified.errors, 0);

        let again = download(&config, &mock_options(), no_progress())
            .await
            .unwrap();
        assert_eq!(again.done, 0);
        assert_eq!(again.skipped, 1);
    }

    #[tokio::test]
    async fn strict_download_refuses_unsigned_content_before_writing_the_lock() {
        let (endpoint, _state) = start_mock(false).await;
        let root = mock_root("download-trust-strict");
        let mut config = mock_config(&root, endpoint);
        config.admin.state_dir = root.join("state");
        config.trust.mode = "strict".to_string();
        config.trust.keys_file = root.join("trust-keys.toml");
        crate::trust::test_support::write_keys_file(
            &config.trust.keys_file,
            &["seeding", "runner", "import"],
        );
        mock_manifest(&root);
        let report = download(&config, &mock_options(), no_progress())
            .await
            .unwrap();
        assert_eq!(report.done, 0);
        assert_eq!(report.failed, 1);
        let message = format!("{:?}", report.errors);
        assert!(message.contains("trust policy denied import"), "{message}");
        assert!(message.contains("unsigned"), "{message}");
        assert!(Lock::load(&root, "demo").unwrap().is_none());
        assert!(crate::trust::audit_events(config.state_dir())
            .unwrap()
            .iter()
            .any(|event| event.action == "denied"));
    }

    #[tokio::test]
    async fn native_download_resumes_partial_file_with_range() {
        let (endpoint, state) = start_mock(false).await;
        let root = mock_root("resume");
        let config = mock_config(&root, endpoint);
        mock_manifest(&root);
        let target = root.join("01_modelli/demo/model.safetensors");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let content = b"fake-weights-for-the-native-engine-test";
        std::fs::write(crate::hf::part_path(&target), &content[..10]).unwrap();

        let report = download(&config, &mock_options(), no_progress())
            .await
            .unwrap();
        assert_eq!(report.done, 1);
        assert_eq!(std::fs::read(&target).unwrap(), content);
        assert!(!crate::hf::part_path(&target).exists());
        assert_eq!(
            state.range_seen.lock().unwrap().as_deref(),
            Some("bytes=10-")
        );
    }

    #[tokio::test]
    async fn native_download_reports_resume_and_hash_progress() {
        let (endpoint, _state) = start_mock(false).await;
        let root = mock_root("resume-progress");
        let config = mock_config(&root, endpoint);
        mock_manifest(&root);
        let target = root.join("01_modelli/demo/model.safetensors");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let content = b"fake-weights-for-the-native-engine-test";
        std::fs::write(crate::hf::part_path(&target), &content[..10]).unwrap();

        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let collected = events.clone();
        let progress: ProgressFn = Arc::new(move |update: FileProgress| {
            collected.lock().unwrap().push(update);
        });
        let report = download(&config, &mock_options(), progress).await.unwrap();
        assert_eq!(report.done, 1);

        let expected = content.len() as u64 + b"# demo\n".len() as u64;
        let events = events.lock().unwrap();
        let resume = events
            .iter()
            .position(|event| event.phase == "resume")
            .expect("resume snapshot");
        let hash = events
            .iter()
            .position(|event| event.phase == "hash")
            .expect("hash progress");
        let downloaded = events
            .iter()
            .position(|event| event.phase == "download" && event.bytes_done == expected)
            .expect("download progress");
        assert!(resume < hash && hash < downloaded);
        assert_eq!(events[resume].bytes_done, 10);
        assert_eq!(events[resume].bytes_total, expected);
        assert_eq!(events[hash].bytes_done, 10);
        assert_eq!(events[hash].bytes_total, 10);
        assert_eq!(events[downloaded].bytes_total, expected);
    }

    #[tokio::test]
    async fn force_replaces_existing_files_of_wrong_size_or_hash() {
        let (endpoint, _state) = start_mock(false).await;
        let root = mock_root("force");
        let config = mock_config(&root, endpoint);
        mock_manifest(&root);
        let target_dir = root.join("01_modelli/demo");
        std::fs::create_dir_all(&target_dir).unwrap();
        let content = b"fake-weights-for-the-native-engine-test";
        std::fs::write(
            target_dir.join("model.safetensors"),
            vec![b'x'; content.len()],
        )
        .unwrap();
        std::fs::write(target_dir.join("README.md"), b"x").unwrap();

        let mut options = mock_options();
        options.force = true;
        let report = download(&config, &options, no_progress()).await.unwrap();
        assert_eq!(report.done, 1);
        assert_eq!(
            std::fs::read(target_dir.join("model.safetensors")).unwrap(),
            content
        );
        assert_eq!(
            std::fs::read(target_dir.join("README.md")).unwrap(),
            b"# demo\n"
        );
        let bad = std::fs::read_dir(&target_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".bad-"))
            .count();
        assert_eq!(bad, 2);
        assert!(Lock::load(&root, "demo").unwrap().is_some());
    }

    #[tokio::test]
    async fn native_download_rejects_bad_hash_and_leaves_no_lock() {
        let (endpoint, _state) = start_mock(true).await;
        let root = mock_root("badhash");
        let config = mock_config(&root, endpoint);
        mock_manifest(&root);

        let report = download(&config, &mock_options(), no_progress())
            .await
            .unwrap();
        assert_eq!(report.done, 0);
        assert_eq!(report.failed, 1);
        assert!(report.errors[0].1.contains("wrong SHA256"));
        assert!(Lock::load(&root, "demo").unwrap().is_none());
        let target = root.join("01_modelli/demo/model.safetensors");
        assert!(!target.exists());
        let has_bad_part = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .any(|entry| entry.file_name().to_string_lossy().contains(".bad-"));
        assert!(has_bad_part);
    }
}
