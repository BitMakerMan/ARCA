use crate::archive::{self, Lock, Manifest, ManifestItem};
use crate::config::Config;
use anyhow::{Context, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

pub use crate::archive::FileEntry;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveIndex {
    pub schema: u32,
    pub generated_at: String,
    pub volumes: Vec<VolumeInfo>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeInfo {
    pub id: String,
    pub root: String,
    pub items: usize,
    pub complete: usize,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub kind: String,
    pub repo: String,
    #[serde(default)]
    pub repo_type: String,
    pub revision: String,
    #[serde(default)]
    pub revision_requested: String,
    #[serde(default)]
    pub downloaded_at: String,
    /// Canonical upstream page and revision permalink captured with the lock.
    /// Old caches and locks derive them from repo and commit on the fly.
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub source_revision_url: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub license: String,
    /// `manifest` or `repository`: where the effective licence came from.
    #[serde(default)]
    pub license_source: String,
    /// README, licence and notice files archived with the item.
    #[serde(default)]
    pub license_files: Vec<String>,
    #[serde(default = "default_false")]
    pub gated: Value,
    #[serde(default = "default_true")]
    pub redistributable: Value,
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub volume: String,
    pub target: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub size_gb: f64,
    #[serde(default)]
    pub file_count: usize,
    pub complete: bool,
    #[serde(default)]
    pub files: Vec<FileEntry>,
    /// Current immutable release derived from the lock. Additive: old caches,
    /// old clients and the public file routes keep working without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<crate::release::ReleaseSummary>,
    /// Release history found on the volumes, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub releases: Vec<crate::release::ReleaseSummary>,
    /// Mutable aliases (`latest`, requested revision, tag) for this artifact.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub release_warning: String,
    #[serde(skip)]
    pub order: usize,
}

/// User-approved curation overlay. Does not rewrite the manifest:
/// Arca applies it to the catalog, so it is reversible and safe.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Curation {
    #[serde(default = "default_curation_schema")]
    pub schema: u32,
    #[serde(default)]
    pub items: BTreeMap<String, CuratedItem>,
}

fn default_curation_schema() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CuratedItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub source: String,
}

pub fn load_curation(state_dir: &Path) -> Curation {
    let path = state_dir.join("curation.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Curation::default();
    };
    let raw = raw.trim_start_matches('\u{feff}');
    serde_json::from_str(raw).unwrap_or_default()
}

pub fn write_curation(state_dir: &Path, curation: &Curation) -> Result<()> {
    let data = serde_json::to_vec_pretty(curation).context("serializing curation.json")?;
    crate::control::write_atomic(&state_dir.join("curation.json"), &data)
}

#[derive(Debug, Clone, Default)]
pub struct CurationUpdate<'a> {
    pub tags: Option<Vec<String>>,
    pub category: Option<String>,
    pub role: Option<String>,
    pub family: Option<String>,
    pub notes: Option<String>,
    pub source: &'a str,
}

pub fn apply_curation(config: &Config, id: &str, update: CurationUpdate<'_>) -> Result<()> {
    let state_dir = config.state_dir();
    let mut curation = load_curation(state_dir);
    let entry = curation.items.entry(id.to_string()).or_default();
    if let Some(tags) = update.tags.filter(|tags| !tags.is_empty()) {
        entry.tags = Some(tags);
    }
    if let Some(value) = update.category.filter(|v| !v.trim().is_empty()) {
        entry.category = Some(value);
    }
    if let Some(value) = update.role.filter(|v| !v.trim().is_empty()) {
        entry.role = Some(value);
    }
    if let Some(value) = update.family.filter(|v| !v.trim().is_empty()) {
        entry.family = Some(value);
    }
    if let Some(value) = update.notes.filter(|v| !v.trim().is_empty()) {
        entry.notes = Some(value);
    }
    entry.updated_at = Local::now().to_rfc3339();
    entry.source = update.source.to_string();
    curation.schema = 1;
    write_curation(state_dir, &curation)
}

pub fn build(config: &Config) -> Result<ArchiveIndex> {
    let mut built: Vec<Vec<Item>> = Vec::new();
    let mut release_sets: Vec<crate::release::ReleaseSet> = Vec::new();

    for volume in &config.volumes {
        release_sets.push(crate::release::ReleaseSet::load(&volume.root));
        let manifest = Manifest::load(&volume.root)?;
        let mut locks = archive::Lock::load_all(&volume.root)?;
        let mut volume_items: Vec<Item> = Vec::new();
        let mut local_seen: HashSet<String> = HashSet::new();

        for (order, item) in manifest.items.into_iter().enumerate() {
            if !local_seen.insert(item.id.clone()) {
                continue;
            }
            let lock = locks.remove(&item.id);
            volume_items.push(from_manifest(&volume.id, item, lock, order));
        }

        let extra: Vec<Lock> = locks.into_values().collect();
        for (n, lock) in extra.into_iter().enumerate() {
            if !local_seen.insert(lock.id.clone()) {
                continue;
            }
            volume_items.push(from_lock(&volume.id, lock, 100_000 + n));
        }

        volume_items.sort_by_key(|i| (kind_rank(&i.kind), tier_rank(&i.tier), i.order));
        built.push(volume_items);
    }

    // If the same id appears on multiple volumes, the complete copy wins.
    // On a tie, the volume that appears first in the configuration wins.
    let mut selected_volume: HashMap<String, usize> = HashMap::new();
    let mut selected_complete: HashMap<String, bool> = HashMap::new();
    for (volume_index, items) in built.iter().enumerate() {
        for item in items {
            let existing = selected_volume.get(&item.id).copied();
            let existing_complete = selected_complete.get(&item.id).copied().unwrap_or(false);
            if existing.is_none() || (!existing_complete && item.complete) {
                selected_volume.insert(item.id.clone(), volume_index);
                selected_complete.insert(item.id.clone(), item.complete);
            }
        }
    }

    let mut all_items: Vec<Item> = Vec::new();
    let mut volumes: Vec<VolumeInfo> = Vec::new();
    for (volume_index, volume) in config.volumes.iter().enumerate() {
        let volume_items: Vec<Item> = built[volume_index]
            .drain(..)
            .filter(|item| selected_volume.get(&item.id) == Some(&volume_index))
            .collect();
        let mut volume_items = volume_items;
        for item in &mut volume_items {
            attach_release(&release_sets, volume_index, item);
        }
        let complete = volume_items.iter().filter(|item| item.complete).count();
        volumes.push(VolumeInfo {
            id: volume.id.clone(),
            root: volume.root.display().to_string(),
            items: volume_items.len(),
            complete,
            read_only: volume.read_only,
        });
        all_items.extend(volume_items);
    }

    let curation = load_curation(config.state_dir());
    for item in &mut all_items {
        let Some(curated) = curation.items.get(&item.id) else {
            continue;
        };
        if let Some(tags) = &curated.tags {
            item.tags = tags.clone();
        }
        if let Some(category) = &curated.category {
            item.category = category.clone();
        }
        if let Some(role) = &curated.role {
            item.role = role.clone();
        }
        if let Some(family) = &curated.family {
            item.family = family.clone();
        }
        if let Some(notes) = &curated.notes {
            item.notes = notes.clone();
        }
    }

    Ok(ArchiveIndex {
        schema: 1,
        generated_at: Local::now().to_rfc3339(),
        volumes,
        items: all_items,
    })
}

impl ArchiveIndex {
    pub fn complete_count(&self) -> usize {
        self.items.iter().filter(|i| i.complete).count()
    }

    pub fn total_bytes_complete(&self) -> u64 {
        self.items
            .iter()
            .filter(|i| i.complete)
            .map(|i| i.size_bytes)
            .sum()
    }

    /// Stable fingerprint to tell whether the index really changed.
    pub fn signature(&self) -> String {
        serde_json::to_string(&(&self.volumes, &self.items)).unwrap_or_default()
    }
}

pub fn write_cache(index: &ArchiveIndex, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
    }
    let data = serde_json::to_vec_pretty(index).context("serializing index")?;
    std::fs::write(path, data).with_context(|| format!("cannot write cache {}", path.display()))?;
    Ok(())
}

pub fn human_bytes(n: u64) -> String {
    const TB: f64 = 1_000_000_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    const MB: f64 = 1_000_000.0;
    let v = n as f64;
    if v >= TB {
        format!("{:.2} TB", v / TB)
    } else if v >= GB {
        format!("{:.1} GB", v / GB)
    } else if v >= MB {
        format!("{:.1} MB", v / MB)
    } else {
        format!("{n} B")
    }
}

fn attach_release(sets: &[crate::release::ReleaseSet], volume_index: usize, item: &mut Item) {
    if !item.complete {
        return;
    }
    let source_type = crate::release::source_type_for(&item.kind, &item.repo_type, &item.repo);
    let mut resolved = {
        let view = crate::release::LockView {
            volume: &item.volume,
            artifact: &item.id,
            kind: &item.kind,
            source_type,
            repo: &item.repo,
            repo_type: &item.repo_type,
            revision: &item.revision,
            revision_requested: &item.revision_requested,
            downloaded_at: &item.downloaded_at,
            source_url: &item.source_url,
            target: &item.target,
            total_bytes: item.size_bytes,
            files: &item.files,
            complete: item.complete,
        };
        sets[volume_index].resolve(&view)
    };
    for (index, set) in sets.iter().enumerate() {
        if index != volume_index {
            set.merge_volume(&mut resolved, &item.id);
        }
    }
    item.release = resolved.current;
    item.releases = resolved.releases;
    item.aliases = resolved.aliases;
    item.release_warning = resolved.warning;
}

fn from_manifest(volume: &str, m: ManifestItem, lock: Option<Lock>, order: usize) -> Item {
    let l = lock.as_ref();
    let target = l
        .map(|x| x.target.clone())
        .filter(|x| !x.is_empty())
        .unwrap_or(m.target);
    let size_bytes = l
        .map(|x| x.total_bytes)
        .filter(|x| *x > 0)
        .unwrap_or_else(|| (m.size_gb * 1_000_000_000.0).round() as u64);
    let files: Vec<FileEntry> = l
        .map(|x| x.files.iter().map(normalize_entry).collect())
        .unwrap_or_default();
    let repo_meta = l.and_then(|x| x.repo_meta.as_ref());
    let manifest_license = m.license.trim().to_string();
    let repository_license = repo_meta
        .map(|meta| meta.license.trim().to_string())
        .unwrap_or_default();
    let (license, license_source) = if archive::is_declared_license(&manifest_license) {
        (m.license.clone(), "manifest".to_string())
    } else if archive::is_declared_license(&repository_license) {
        (repository_license, "repository".to_string())
    } else if !manifest_license.is_empty() {
        (m.license.clone(), String::new())
    } else {
        (repository_license, String::new())
    };
    let gated = if archive::gated_flag(&m.gated) {
        m.gated.clone()
    } else {
        repo_meta
            .map(|meta| meta.gated.clone())
            .unwrap_or_else(|| m.gated.clone())
    };
    let license_files = documentation_files(repo_meta, &files);
    let mut item = Item {
        id: m.id,
        kind: m.kind,
        repo: if m.repo.is_empty() {
            l.map(|x| x.repo.clone()).unwrap_or_default()
        } else {
            m.repo
        },
        repo_type: l
            .map(|x| x.repo_type.clone())
            .filter(|x| !x.is_empty())
            .unwrap_or_default(),
        revision: l
            .map(|x| x.commit.clone())
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| m.revision.unwrap_or_default()),
        revision_requested: l.map(|x| x.revision_requested.clone()).unwrap_or_default(),
        downloaded_at: l.map(|x| x.downloaded_at.clone()).unwrap_or_default(),
        source_url: String::new(),
        source_revision_url: String::new(),
        tier: m.tier,
        category: m.category,
        format: m.format,
        license,
        license_source,
        license_files,
        gated,
        redistributable: m.redistributable,
        family: m.family,
        role: m.role,
        notes: m.notes,
        tags: m.tags,
        volume: volume.to_string(),
        target,
        size_bytes,
        size_gb: m.size_gb,
        file_count: files.len(),
        complete: l.is_some(),
        files,
        release: None,
        releases: Vec::new(),
        aliases: BTreeMap::new(),
        release_warning: String::new(),
        order,
    };
    let (source_url, source_revision_url) = item_source_links(&item);
    item.source_url = l
        .map(|lock| lock.source_url.clone())
        .filter(|value| !value.is_empty())
        .unwrap_or(source_url);
    item.source_revision_url = l
        .map(|lock| lock.source_revision_url.clone())
        .filter(|value| !value.is_empty())
        .unwrap_or(source_revision_url);
    item
}

/// Locks written before source links existed still get a useful upstream
/// address. Planned datasets have no lock, so fall back to their kind.
fn item_source_links(item: &Item) -> (String, String) {
    let repo_type = if !item.repo_type.is_empty() {
        item.repo_type.as_str()
    } else if item.kind.eq_ignore_ascii_case("dataset") {
        "dataset"
    } else {
        ""
    };
    archive::source_links(&item.repo, repo_type, &item.revision)
}

fn from_lock(volume: &str, lock: Lock, order: usize) -> Item {
    let files: Vec<FileEntry> = lock.files.iter().map(normalize_entry).collect();
    let size_bytes = lock.source_bytes();
    let repo_meta = lock.repo_meta.clone();
    let (derived_source_url, derived_source_revision_url) =
        archive::source_links(&lock.repo, &lock.repo_type, &lock.commit);
    let source_url = if lock.source_url.is_empty() {
        derived_source_url
    } else {
        lock.source_url.clone()
    };
    let source_revision_url = if lock.source_revision_url.is_empty() {
        derived_source_revision_url
    } else {
        lock.source_revision_url.clone()
    };
    Item {
        id: lock.id,
        kind: if lock.repo_type.is_empty() {
            "model".to_string()
        } else {
            lock.repo_type.clone()
        },
        repo: lock.repo,
        repo_type: lock.repo_type,
        revision: lock.commit,
        revision_requested: lock.revision_requested,
        downloaded_at: lock.downloaded_at,
        source_url,
        source_revision_url,
        tier: String::new(),
        category: String::new(),
        format: String::new(),
        license: repo_meta
            .as_ref()
            .map(|meta| meta.license.clone())
            .unwrap_or_default(),
        license_source: repo_meta
            .as_ref()
            .filter(|meta| archive::is_declared_license(&meta.license))
            .map(|_| "repository".to_string())
            .unwrap_or_default(),
        license_files: documentation_files(repo_meta.as_ref(), &files),
        gated: repo_meta
            .as_ref()
            .map(|meta| meta.gated.clone())
            .unwrap_or(Value::Bool(false)),
        redistributable: Value::String("unknown".to_string()),
        family: String::new(),
        role: String::new(),
        notes: String::new(),
        tags: Vec::new(),
        volume: volume.to_string(),
        target: lock.target,
        size_bytes,
        size_gb: size_bytes as f64 / 1_000_000_000.0,
        file_count: files.len(),
        complete: true,
        files,
        release: None,
        releases: Vec::new(),
        aliases: BTreeMap::new(),
        release_warning: String::new(),
        order,
    }
}

/// Lock metadata is the primary source; locks written before it existed fall
/// back to the archived file list so the UI still shows the evidence.
fn documentation_files(
    repo_meta: Option<&archive::RepoMetadata>,
    files: &[FileEntry],
) -> Vec<String> {
    let from_meta = repo_meta
        .map(|meta| meta.documentation.clone())
        .unwrap_or_default();
    if !from_meta.is_empty() {
        return from_meta;
    }
    files
        .iter()
        .filter(|file| archive::is_documentation_path(&file.path))
        .map(|file| file.path.clone())
        .collect()
}

fn normalize_entry(f: &FileEntry) -> FileEntry {
    FileEntry {
        path: f.path.replace('\\', "/"),
        size: f.size,
        sha256: f.sha256.trim().to_lowercase(),
    }
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "model" => 0,
        "dataset" => 1,
        "software" => 2,
        _ => 3,
    }
}

fn default_false() -> Value {
    Value::Bool(false)
}

fn default_true() -> Value {
    Value::Bool(true)
}

fn tier_rank(tier: &str) -> u8 {
    match tier {
        "core" => 0,
        "extended" => 1,
        "optional" => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size: 1,
            sha256: String::new(),
        }
    }

    #[test]
    fn documentation_files_falls_back_to_locked_files() {
        let files = [file("README.md"), file("weights.safetensors")];
        assert_eq!(
            documentation_files(None, &files),
            vec!["README.md".to_string()]
        );
    }

    #[test]
    fn source_links_are_derived_for_old_locks_and_planned_datasets() {
        let planned: ManifestItem = serde_json::from_value(serde_json::json!({
            "id": "arc",
            "kind": "dataset",
            "repo": "allenai/ai2_arc",
            "revision": "main",
            "target": "02_dataset/arc"
        }))
        .unwrap();
        let item = from_manifest("main", planned, None, 0);
        assert_eq!(
            item.source_url,
            "https://huggingface.co/datasets/allenai/ai2_arc"
        );
        assert_eq!(
            item.source_revision_url,
            "https://huggingface.co/datasets/allenai/ai2_arc/tree/main"
        );

        let lock: Lock = serde_json::from_value(serde_json::json!({
            "id": "repo",
            "repo": "https://github.com/ggml-org/llama.cpp.git",
            "repo_type": "git",
            "commit": "abc123",
            "target": "03_software/llama.cpp",
            "files": []
        }))
        .unwrap();
        let indexed = from_lock("main", lock, 0);
        assert_eq!(indexed.source_url, "https://github.com/ggml-org/llama.cpp");
        assert_eq!(
            indexed.source_revision_url,
            "https://github.com/ggml-org/llama.cpp/commit/abc123"
        );
    }

    #[test]
    fn documentation_files_prefers_captured_metadata() {
        let meta = archive::RepoMetadata {
            documentation: vec!["cards/model-card.md".to_string()],
            ..Default::default()
        };
        let files = [file("README.md"), file("weights.safetensors")];
        assert_eq!(
            documentation_files(Some(&meta), &files),
            vec!["cards/model-card.md".to_string()]
        );
    }

    #[test]
    fn repository_license_replaces_a_placeholder_manifest_value() {
        let item: ManifestItem = serde_json::from_value(serde_json::json!({
            "id": "demo",
            "kind": "model",
            "repo": "demo/repo",
            "target": "01_modelli/demo",
            "license": "unknown",
            "redistributable": true
        }))
        .unwrap();
        let lock: Lock = serde_json::from_value(serde_json::json!({
            "id": "demo",
            "repo": "demo/repo",
            "repo_type": "model",
            "commit": "abc",
            "target": "01_modelli/demo",
            "total_bytes": 3,
            "files": [{"path": "README.md", "size": 3, "sha256": "ABC"}],
            "repo_meta": {
                "license": "apache-2.0",
                "license_source": "huggingface-card",
                "documentation": ["README.md"]
            }
        }))
        .unwrap();
        let indexed = from_manifest("main", item, Some(lock), 0);
        assert_eq!(indexed.license, "apache-2.0");
        assert_eq!(indexed.license_source, "repository");
        assert_eq!(indexed.license_files, vec!["README.md".to_string()]);
    }

    #[test]
    fn build_derives_a_release_for_an_old_lock_without_writing() {
        let root =
            std::env::temp_dir().join(format!("arca-index-release-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut manifest = Manifest::empty(&root, "Test");
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "demo",
                "kind": "model",
                "repo": "org/demo",
                "target": "01_modelli/demo",
                "size_gb": 0.00000001
            }))
            .unwrap(),
        );
        manifest.save(&root).unwrap();
        let mut lock: Lock = serde_json::from_value(serde_json::json!({
            "id": "demo",
            "repo": "org/demo",
            "repo_type": "model",
            "commit": "abc123",
            "revision_requested": "main",
            "downloaded_at": "2026-01-02T03:04:05+00:00",
            "target": "01_modelli/demo",
            "total_bytes": 3,
            "files": [{"path": "README.md", "size": 3, "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]
        }))
        .unwrap();
        lock.write(&root).unwrap();

        let config_path = root.join("arca.toml");
        let root_toml = root.display().to_string().replace('\\', "/");
        std::fs::write(
            &config_path,
            format!(
                "[admin]\nstate_dir = \"{root_toml}/state\"\n[[volumes]]\nid = \"main\"\nroot = \"{root_toml}\"\n"
            ),
        )
        .unwrap();
        let config = Config::load(&config_path).unwrap();
        let index = build(&config).unwrap();
        let item = index.items.iter().find(|item| item.id == "demo").unwrap();
        let release = item.release.as_ref().expect("synthetic release");
        assert_eq!(release.release, "abc123");
        assert!(release.synthetic);
        assert_eq!(item.aliases.get("latest"), Some(&"abc123".to_string()));
        assert!(!root.join("00_meta").join("releases").exists());
    }
}
