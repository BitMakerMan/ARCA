//! Safe volume administration.
//!
//! A volume is an independent Arca archive, not just a destination folder.
//! Adding one therefore validates the directory, the archive layout or
//! manifest, write access and path conflicts before editing `arca.toml`.
//! The configuration is written with a backup, a base-hash guard and a
//! full-file validation through the normal startup loader. The running
//! process keeps its immutable configuration: the caller must restart arcad.

use crate::archive::{safe_id, Manifest};
use crate::config::Config;
use crate::control::write_atomic;
use crate::index::ArchiveIndex;
use anyhow::{bail, Context, Result};
use chrono::Local;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item};

#[derive(Debug, Clone, Serialize)]
pub struct VolumeKindView {
    pub kind: String,
    pub items: usize,
    pub complete: usize,
    pub bytes: u64,
    pub planned_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct VolumeView {
    pub id: String,
    pub root: String,
    pub read_only: bool,
    pub available: bool,
    pub manifest: bool,
    pub archive_name: String,
    pub items: usize,
    pub complete: usize,
    pub archive_bytes: u64,
    pub planned_bytes: u64,
    pub kinds: Vec<VolumeKindView>,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VolumeCheck {
    pub id: String,
    pub root: String,
    pub mode: String,
    pub read_only: bool,
    pub available: bool,
    pub will_create: bool,
    pub empty: bool,
    pub manifest: bool,
    pub archive_name: String,
    pub items: usize,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VolumeSaved {
    pub path: String,
    pub sha256: String,
    pub backup: String,
    pub restart_required: bool,
    pub volume: VolumeView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeMode {
    New,
    Adopt,
}

impl VolumeMode {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "new" => Ok(Self::New),
            "adopt" | "existing" => Ok(Self::Adopt),
            other => bail!("volume mode must be new or adopt (got {other:?})"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Adopt => "adopt",
        }
    }
}

pub fn list(config: &Config, index: &ArchiveIndex) -> Vec<VolumeView> {
    config
        .volumes
        .iter()
        .map(|volume| view(volume, index))
        .collect()
}

fn view(volume: &crate::config::VolumeConfig, index: &ArchiveIndex) -> VolumeView {
    let root = volume.root.as_path();
    let available = root.is_dir();
    let manifest = Manifest::load(root).ok();
    let error = if available {
        String::new()
    } else {
        format!("root is not available: {}", root.display())
    };
    let summary = index.volumes.iter().find(|entry| entry.id == volume.id);
    let (archive_bytes, planned_bytes, kinds) = aggregate(index, &volume.id);
    let (free_bytes, total_bytes) = if available {
        (
            fs2::available_space(root).unwrap_or(0),
            fs2::total_space(root).unwrap_or(0),
        )
    } else {
        (0, 0)
    };
    VolumeView {
        id: volume.id.clone(),
        root: root.display().to_string(),
        read_only: volume.read_only,
        available,
        manifest: manifest
            .as_ref()
            .map(|_| Manifest::path(root).is_file())
            .unwrap_or(false),
        archive_name: manifest
            .as_ref()
            .map(|value| value.archive.name.clone())
            .unwrap_or_default(),
        items: summary.map(|value| value.items).unwrap_or(0),
        complete: summary.map(|value| value.complete).unwrap_or(0),
        archive_bytes,
        planned_bytes,
        kinds,
        free_bytes,
        total_bytes,
        error,
    }
}

/// Logical size of the complete items, the planned size of incomplete ones and
/// the per-kind split. The index already applies curation and volume ownership,
/// so this stays consistent with the catalog and with `arcad plan`.
fn aggregate(index: &ArchiveIndex, volume_id: &str) -> (u64, u64, Vec<VolumeKindView>) {
    let mut kinds: BTreeMap<String, VolumeKindView> = BTreeMap::new();
    let mut archive_bytes = 0u64;
    let mut planned_bytes = 0u64;
    for item in index.items.iter().filter(|item| item.volume == volume_id) {
        let kind = if item.kind.trim().is_empty() {
            "manual".to_string()
        } else {
            item.kind.trim().to_ascii_lowercase()
        };
        let entry = kinds.entry(kind.clone()).or_insert_with(|| VolumeKindView {
            kind,
            items: 0,
            complete: 0,
            bytes: 0,
            planned_bytes: 0,
        });
        entry.items += 1;
        if item.complete {
            entry.complete += 1;
            entry.bytes = entry.bytes.saturating_add(item.size_bytes);
            archive_bytes = archive_bytes.saturating_add(item.size_bytes);
        } else {
            entry.planned_bytes = entry.planned_bytes.saturating_add(item.size_bytes);
            planned_bytes = planned_bytes.saturating_add(item.size_bytes);
        }
    }
    let mut kinds: Vec<VolumeKindView> = kinds.into_values().collect();
    kinds.sort_by(|left, right| {
        kind_rank(&left.kind)
            .cmp(&kind_rank(&right.kind))
            .then_with(|| left.kind.cmp(&right.kind))
    });
    (archive_bytes, planned_bytes, kinds)
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "model" => 0,
        "dataset" => 1,
        "git" => 2,
        "manual" => 3,
        _ => 4,
    }
}

/// Read-only dry run used by the Add volume dialog.
pub fn check(
    config: &Config,
    id: &str,
    root: &Path,
    mode: VolumeMode,
    create: bool,
    read_only: bool,
) -> Result<VolumeCheck> {
    let id = id.trim();
    if !id.is_empty() && !safe_id(id) {
        bail!("volume id may only contain letters, numbers, dot, hyphen and underscore");
    }
    let root = normalize_root(root)?;
    let configured = config
        .volumes
        .iter()
        .find(|volume| same_path(&volume.root, &root));
    if let Some(volume) = configured {
        bail!(
            "folder {} is already used by volume {}",
            root.display(),
            volume.id
        );
    }
    for volume in &config.volumes {
        if nested(&volume.root, &root) {
            bail!(
                "folder {} overlaps volume {} at {}: volumes cannot be nested",
                root.display(),
                volume.id,
                volume.root.display()
            );
        }
    }
    if !id.is_empty() && config.volume(id).is_some() {
        bail!("volume {id} is already configured");
    }

    let exists = root.is_dir();
    let mut warnings = Vec::new();
    match mode {
        VolumeMode::New => {
            if root.exists() && !root.is_dir() {
                bail!("{} exists but is not a directory", root.display());
            }
            if Manifest::path(&root).is_file() {
                bail!(
                    "{} already contains manifest.json: use Adopt existing archive",
                    root.display()
                );
            }
            if exists && !empty_for_new(&root)? {
                bail!(
                    "{} is not empty: use Adopt existing archive or choose an empty folder",
                    root.display()
                );
            }
            if !exists && !create {
                bail!("folder does not exist: {}", root.display());
            }
            if read_only {
                warnings.push(
                    "a new volume is writable; read-only is available for adopted archives"
                        .to_string(),
                );
            }
        }
        VolumeMode::Adopt => {
            if !exists {
                bail!("folder not accessible: {}", root.display());
            }
            let manifest_path = Manifest::path(&root);
            if !manifest_path.is_file() {
                bail!(
                    "{} does not contain manifest.json: use New volume or Import",
                    root.display()
                );
            }
            let manifest = Manifest::load(&root)?;
            let errors = manifest.validate();
            if !errors.is_empty() {
                bail!("invalid manifest: {}", errors.join("; "));
            }
            if !read_only {
                warnings.push(
                    "writing on an adopted archive requires exclusive ownership: one writer per volume"
                        .to_string(),
                );
            }
        }
    }
    // A brand-new archive is always writable: read-only is a property of an
    // adopted archive, and silently saving a new volume as read-only would
    // make the first download fail after a restart.
    let read_only = mode == VolumeMode::Adopt && read_only;

    if !read_only && exists {
        write_probe(&root)?;
    }
    let (free_bytes, total_bytes) = if exists {
        (
            fs2::available_space(&root).unwrap_or(0),
            fs2::total_space(&root).unwrap_or(0),
        )
    } else {
        (0, 0)
    };
    let manifest = Manifest::load(&root).ok();
    Ok(VolumeCheck {
        id: id.to_string(),
        root: plain_path(&root).display().to_string(),
        mode: mode.as_str().to_string(),
        read_only,
        available: exists,
        will_create: !exists,
        empty: !exists || empty_for_new(&root)?,
        manifest: manifest
            .as_ref()
            .map(|_| Manifest::path(&root).is_file())
            .unwrap_or(false),
        archive_name: manifest
            .as_ref()
            .map(|value| value.archive.name.clone())
            .unwrap_or_default(),
        items: manifest
            .as_ref()
            .map(|value| value.items.len())
            .unwrap_or(0),
        free_bytes,
        total_bytes,
        warnings,
    })
}

/// Append a `[[volumes]]` block after validating the complete candidate.
/// The caller must hold the shared configuration lock.
#[allow(clippy::too_many_arguments)]
pub fn add(
    config_path: &Path,
    base_sha256: &str,
    id: &str,
    root: &Path,
    mode: VolumeMode,
    create: bool,
    read_only: bool,
    archive_name: &str,
) -> Result<VolumeSaved> {
    let id = id.trim();
    if id.is_empty() {
        bail!("a volume id is required");
    }
    if !safe_id(id) {
        bail!("volume id may only contain letters, numbers, dot, hyphen and underscore");
    }
    let root = normalize_root(root)?;
    let raw = std::fs::read_to_string(config_path)
        .with_context(|| format!("cannot read {}", config_path.display()))?;
    let sha = sha256(raw.as_bytes());
    if !base_sha256.trim().is_empty() && base_sha256.trim() != sha {
        bail!("the configuration changed on disk: reload the volumes and retry");
    }
    let config = Config::load(config_path)?;
    let checked = check(&config, id, &root, mode, create, read_only)?;

    if mode == VolumeMode::New {
        std::fs::create_dir_all(&root)
            .with_context(|| format!("cannot create {}", root.display()))?;
        if !empty_for_new(&root)? {
            bail!(
                "{} is not empty: use Adopt existing archive or choose an empty folder",
                root.display()
            );
        }
        let name = if archive_name.trim().is_empty() {
            root.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Arca")
                .to_string()
        } else {
            archive_name.trim().to_string()
        };
        crate::init::ensure_archive_layout(&root, &name)?;
    }

    let mut text = raw;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&volume_block(id, &root, checked.read_only));
    validate_candidate(config_path, &text)?;
    let backup = backup_config(config_path)?;
    write_atomic(config_path, text.as_bytes())?;
    let saved_sha = sha256(text.as_bytes());
    let saved_config = Config::load(config_path)?;
    let volume = saved_config
        .volume(id)
        .with_context(|| format!("volume {id} not present after save"))?;
    let empty_index = ArchiveIndex {
        schema: 1,
        generated_at: String::new(),
        volumes: Vec::new(),
        items: Vec::new(),
    };
    Ok(VolumeSaved {
        path: config_path.display().to_string(),
        sha256: saved_sha,
        backup: backup.display().to_string(),
        restart_required: true,
        volume: view(volume, &empty_index),
    })
}

/// Toggle read-only without touching any other `[[volumes]]` field.
pub fn set_read_only(
    config_path: &Path,
    base_sha256: &str,
    id: &str,
    read_only: bool,
) -> Result<VolumeSaved> {
    let raw = std::fs::read_to_string(config_path)
        .with_context(|| format!("cannot read {}", config_path.display()))?;
    let sha = sha256(raw.as_bytes());
    if !base_sha256.trim().is_empty() && base_sha256.trim() != sha {
        bail!("the configuration changed on disk: reload the volumes and retry");
    }
    let mut doc: DocumentMut = raw.parse().context("invalid TOML configuration")?;
    let Some(volumes) = doc
        .get_mut("volumes")
        .and_then(Item::as_array_of_tables_mut)
    else {
        bail!("no [[volumes]] blocks found");
    };
    let mut found = false;
    for table in volumes.iter_mut() {
        if table.get("id").and_then(Item::as_str) == Some(id) {
            table["read_only"] = toml_edit::value(read_only);
            found = true;
            break;
        }
    }
    if !found {
        bail!("volume {id} not found in the configuration");
    }
    let text = doc.to_string();
    validate_candidate(config_path, &text)?;
    let backup = backup_config(config_path)?;
    write_atomic(config_path, text.as_bytes())?;
    let config = Config::load(config_path)?;
    let volume = config
        .volume(id)
        .with_context(|| format!("volume {id} not present after save"))?;
    let empty_index = ArchiveIndex {
        schema: 1,
        generated_at: String::new(),
        volumes: Vec::new(),
        items: Vec::new(),
    };
    Ok(VolumeSaved {
        path: config_path.display().to_string(),
        sha256: sha256(text.as_bytes()),
        backup: backup.display().to_string(),
        restart_required: true,
        volume: view(volume, &empty_index),
    })
}

fn normalize_root(root: &Path) -> Result<PathBuf> {
    if root.as_os_str().is_empty() {
        bail!("missing volume path");
    }
    if !root.is_absolute() {
        bail!(
            "the volume path must be absolute; received {}",
            root.display()
        );
    }
    if root.exists() {
        return std::fs::canonicalize(root)
            .with_context(|| format!("cannot resolve {}", root.display()));
    }
    let parent = root
        .parent()
        .with_context(|| format!("invalid volume path: {}", root.display()))?;
    let parent = std::fs::canonicalize(parent)
        .with_context(|| format!("parent folder not accessible: {}", parent.display()))?;
    let name = root
        .file_name()
        .with_context(|| format!("invalid volume path: {}", root.display()))?;
    Ok(parent.join(name))
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = std::fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = std::fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

fn nested(configured: &Path, candidate: &Path) -> bool {
    let configured = std::fs::canonicalize(configured).unwrap_or_else(|_| configured.to_path_buf());
    let candidate = std::fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    if same_path(&configured, &candidate) {
        return true;
    }
    let left = comparable(&configured);
    let right = comparable(&candidate);
    let sep = std::path::MAIN_SEPARATOR;
    right.starts_with(&format!("{left}{sep}")) || left.starts_with(&format!("{right}{sep}"))
}

fn comparable(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text
    }
}

fn empty_for_new(root: &Path) -> Result<bool> {
    for entry in
        std::fs::read_dir(root).with_context(|| format!("cannot read {}", root.display()))?
    {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(
            name.to_ascii_lowercase().as_str(),
            ".ds_store" | "thumbs.db" | "desktop.ini"
        ) {
            continue;
        }
        if name == "00_meta" && entry.file_type()?.is_dir() && meta_tree_empty(&entry.path())? {
            continue;
        }
        return Ok(false);
    }
    Ok(true)
}

fn meta_tree_empty(root: &Path) -> Result<bool> {
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            if !meta_tree_empty(&entry.path())? {
                return Ok(false);
            }
        } else {
            return Ok(false);
        }
    }
    Ok(true)
}

fn write_probe(root: &Path) -> Result<()> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let probe = root.join(format!(".arca-write-test-{}-{stamp}", std::process::id()));
    let result = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .and_then(|mut file| file.write_all(b"arca"));
    let _ = std::fs::remove_file(&probe);
    result.with_context(|| format!("folder is not writable: {}", root.display()))
}

fn validate_candidate(config_path: &Path, candidate: &str) -> Result<()> {
    let parent = config_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = config_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("arca.toml");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{name}.volumes-{}-{stamp}", std::process::id()));
    std::fs::write(&tmp, candidate)
        .with_context(|| format!("cannot write validation file {}", tmp.display()))?;
    let result = Config::load(&tmp);
    let _ = std::fs::remove_file(&tmp);
    result
        .map(|_| ())
        .with_context(|| "the new volume configuration is not valid")
}

fn backup_config(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("arca.toml");
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f");
    let mut target = path.with_file_name(format!("{name}.bak-{stamp}"));
    let mut counter = 1;
    while target.exists() {
        target = path.with_file_name(format!("{name}.bak-{stamp}-{counter}"));
        counter += 1;
    }
    std::fs::copy(path, &target)
        .with_context(|| format!("copy of {} to {}", path.display(), target.display()))?;
    Ok(target)
}

fn volume_block(id: &str, root: &Path, read_only: bool) -> String {
    format!(
        "\n# Volume added from the admin console on {} ({}).\n[[volumes]]\nid = {}\nroot = {}\nread_only = {}\n",
        Local::now().format("%Y-%m-%d %H:%M"),
        if read_only { "read-only" } else { "writable" },
        toml_string(id),
        toml_string(&plain_path(root).display().to_string()),
        read_only
    )
}

/// Windows canonicalization adds the `\\?\` verbatim prefix (and
/// `\\?\UNC\` for network shares). It is correct for the filesystem but
/// confusing in the configuration file and in the console, so the stored and
/// displayed path drops it while the server keeps using the canonical form.
#[cfg(windows)]
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest.to_string())
    } else {
        path.to_path_buf()
    }
}

#[cfg(not(windows))]
fn plain_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

fn toml_string(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

fn sha256(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

pub fn config_sha256(path: &Path) -> Result<String> {
    let raw = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    Ok(sha256(&raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "arca-volumes-{name}-{}-{stamp}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn base_config(dir: &Path) -> PathBuf {
        let archive = dir.join("archivio");
        std::fs::create_dir_all(&archive).unwrap();
        crate::init::ensure_archive_layout(&archive, "Main").unwrap();
        let config = dir.join("arca.toml");
        std::fs::write(
            &config,
            format!(
                "[server]\nbind = \"127.0.0.1:8080\"\n\n[[volumes]]\nid = \"main\"\nroot = {}\n",
                toml_string(&archive.display().to_string())
            ),
        )
        .unwrap();
        config
    }

    #[test]
    fn aggregates_complete_and_planned_bytes_by_kind() {
        use serde_json::json;
        let index: ArchiveIndex = serde_json::from_value(json!({
            "schema": 1,
            "generated_at": "",
            "volumes": [],
            "items": [
                {"id": "m1", "kind": "model", "repo": "r", "revision": "main", "volume": "main", "target": "m1", "size_bytes": 100, "complete": true},
                {"id": "m2", "kind": "model", "repo": "r", "revision": "main", "volume": "main", "target": "m2", "size_bytes": 50, "complete": false},
                {"id": "d1", "kind": "dataset", "repo": "r", "revision": "main", "volume": "main", "target": "d1", "size_bytes": 25, "complete": true},
                {"id": "g1", "kind": "git", "repo": "r", "revision": "main", "volume": "other", "target": "g1", "size_bytes": 999, "complete": true}
            ]
        }))
        .unwrap();
        let (archive_bytes, planned_bytes, kinds) = aggregate(&index, "main");
        assert_eq!(archive_bytes, 125);
        assert_eq!(planned_bytes, 50);
        assert_eq!(kinds.len(), 2);
        assert_eq!(kinds[0].kind, "model");
        assert_eq!(kinds[0].items, 2);
        assert_eq!(kinds[0].complete, 1);
        assert_eq!(kinds[0].bytes, 100);
        assert_eq!(kinds[0].planned_bytes, 50);
        assert_eq!(kinds[1].kind, "dataset");
        assert_eq!(kinds[1].bytes, 25);
    }

    #[test]
    fn creates_empty_volume_and_requires_restart() {
        let dir = temp_dir("new");
        let config_path = base_config(&dir);
        let raw = std::fs::read_to_string(&config_path).unwrap();
        let root = dir.join("secondo");
        let saved = add(
            &config_path,
            &sha256(raw.as_bytes()),
            "secondo",
            &root,
            VolumeMode::New,
            true,
            false,
            "Secondo",
        )
        .unwrap();
        assert!(saved.restart_required);
        assert!(!saved.volume.read_only);
        assert!(root.join("manifest.json").is_file());
        assert!(root.join("00_meta").is_dir());
        let cfg = Config::load(&config_path).unwrap();
        assert_eq!(cfg.volumes.len(), 2);
        assert!(cfg.volume("secondo").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_non_empty_new_volume_and_duplicate_root() {
        let dir = temp_dir("reject");
        let config_path = base_config(&dir);
        let raw = std::fs::read_to_string(&config_path).unwrap();
        let busy = dir.join("busy");
        std::fs::create_dir_all(&busy).unwrap();
        std::fs::write(busy.join("file.txt"), "x").unwrap();
        assert!(add(
            &config_path,
            &sha256(raw.as_bytes()),
            "busy",
            &busy,
            VolumeMode::New,
            true,
            false,
            "Busy",
        )
        .is_err());
        let main = dir.join("archivio");
        assert!(add(
            &config_path,
            &sha256(raw.as_bytes()),
            "other",
            &main,
            VolumeMode::Adopt,
            false,
            true,
            "",
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adopts_existing_archive_read_only_and_guards_base_hash() {
        let dir = temp_dir("adopt");
        let config_path = base_config(&dir);
        let raw = std::fs::read_to_string(&config_path).unwrap();
        let legacy = dir.join("legacy");
        std::fs::create_dir_all(&legacy).unwrap();
        crate::init::ensure_archive_layout(&legacy, "Legacy").unwrap();
        let saved = add(
            &config_path,
            &sha256(raw.as_bytes()),
            "legacy",
            &legacy,
            VolumeMode::Adopt,
            false,
            true,
            "",
        )
        .unwrap();
        assert!(saved.volume.read_only);
        let cfg = Config::load(&config_path).unwrap();
        assert!(cfg.volume("legacy").unwrap().read_only);
        assert!(add(
            &config_path,
            &sha256(raw.as_bytes()),
            "stale",
            &dir.join("stale"),
            VolumeMode::New,
            true,
            false,
            "",
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toggles_read_only_in_place() {
        let dir = temp_dir("toggle");
        let config_path = base_config(&dir);
        let raw = std::fs::read_to_string(&config_path).unwrap();
        let saved = set_read_only(&config_path, &sha256(raw.as_bytes()), "main", true).unwrap();
        assert!(saved.volume.read_only);
        let cfg = Config::load(&config_path).unwrap();
        assert!(cfg.volume("main").unwrap().read_only);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
