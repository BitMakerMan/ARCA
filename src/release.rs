use crate::archive::{self, FileEntry, Lock, Manifest, ManifestItem};
use crate::config::VolumeConfig;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};

pub const RELEASE_SCHEMA: u32 = 1;
pub const ALIAS_SCHEMA: u32 = 1;

/// A release descriptor is an immutable, derived sidecar. The lock remains the
/// completion proof; a descriptor can be rebuilt from it at any time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReleaseDescriptor {
    pub schema: u32,
    pub artifact: String,
    pub release: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub source: ReleaseSource,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub format: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quantization: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parameters: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license_source: String,
    #[serde(default)]
    pub gated: bool,
    #[serde(default = "default_redistributable")]
    pub redistributable: Value,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub files: Vec<ReleaseFile>,
    #[serde(default)]
    pub available: bool,
    /// Pinned releases are never removed by retention pruning. The content is
    /// still kept in place; pinning is an operator promise, not a copy.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    #[serde(default)]
    pub materialization: Materialization,
    #[serde(default)]
    pub compatibility: Compatibility,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ReleaseSource {
    #[serde(default)]
    pub r#type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manifest_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReleaseFile {
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default = "default_role")]
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub blob: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Materialization {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub volume: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    #[serde(default = "default_materialization_mode")]
    pub mode: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Compatibility {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub item: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lock: String,
}

fn default_role() -> String {
    "other".to_string()
}

fn default_materialization_mode() -> String {
    "target".to_string()
}

fn default_redistributable() -> Value {
    Value::String("unknown".to_string())
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A release as exposed by the item API. It is a summary, not the descriptor:
/// the public API never grows a second file list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReleaseSummary {
    pub release: String,
    #[serde(default)]
    pub source_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub format: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quantization: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parameters: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub materialization: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub volume: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub synthetic: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AliasMap {
    #[serde(default = "default_release_schema")]
    pub schema: u32,
    #[serde(default)]
    pub artifact: String,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub updated_at: String,
}

fn default_release_schema() -> u32 {
    RELEASE_SCHEMA
}

/// The subset of an item or lock needed to derive a release without moving
/// bytes. Index build constructs it from an `Item`; download/import construct
/// it from a `Lock`.
#[derive(Debug, Clone, Copy)]
pub struct LockView<'a> {
    pub volume: &'a str,
    pub artifact: &'a str,
    pub kind: &'a str,
    pub source_type: &'a str,
    pub repo: &'a str,
    pub repo_type: &'a str,
    pub revision: &'a str,
    pub revision_requested: &'a str,
    pub downloaded_at: &'a str,
    pub source_url: &'a str,
    pub target: &'a str,
    pub total_bytes: u64,
    pub files: &'a [FileEntry],
    pub complete: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedRelease {
    pub current: Option<ReleaseSummary>,
    pub releases: Vec<ReleaseSummary>,
    pub aliases: BTreeMap<String, String>,
    pub warning: String,
}

/// Metadata captured by the download/import path. It enriches the descriptor
/// but never changes the release ID.
#[derive(Debug, Clone)]
pub struct ReleaseMeta {
    pub source_type: String,
    pub format: String,
    pub quantization: String,
    pub parameters: String,
    pub context_length: Option<u64>,
    pub license: String,
    pub license_source: String,
    pub gated: bool,
    pub redistributable: Value,
    pub manifest_digest: String,
    pub materialization_mode: String,
}

impl Default for ReleaseMeta {
    fn default() -> Self {
        Self {
            source_type: "import".to_string(),
            format: String::new(),
            quantization: String::new(),
            parameters: String::new(),
            context_length: None,
            license: String::new(),
            license_source: String::new(),
            gated: false,
            redistributable: default_redistributable(),
            manifest_digest: String::new(),
            materialization_mode: "target".to_string(),
        }
    }
}

impl ReleaseMeta {
    pub fn from_item(item: &ManifestItem) -> Self {
        Self {
            source_type: source_type_for(&item.kind, item.repo_type(), &item.repo).to_string(),
            format: item.format.clone(),
            ..Self::default()
        }
    }

    pub fn from_item_and_lock(item: &ManifestItem, lock: &Lock) -> Self {
        let mut meta = Self::from_item(item);
        // A lock is more specific than a manifest entry: an Ollama item keeps
        // kind `model` for old readers but its lock proves the Ollama source.
        meta.source_type = source_type_for(&item.kind, &lock.repo_type, &lock.repo).to_string();
        meta.quantization = infer_quantization(&lock.files);
        if meta.format.trim().is_empty() {
            meta.format = infer_format(&item.kind, &lock.files);
        }
        if let Some(bundle) = lock
            .repo_meta
            .as_ref()
            .and_then(|repo| repo.bundle.as_ref())
        {
            if !bundle.format.trim().is_empty() {
                meta.format = bundle.format.clone();
            }
            if !bundle.quantization.trim().is_empty() {
                meta.quantization = bundle.quantization.clone();
            }
            if !bundle.parameters.trim().is_empty() {
                meta.parameters = bundle.parameters.clone();
            }
            if bundle.context_length.is_some() {
                meta.context_length = bundle.context_length;
            }
            if !bundle.manifest_digest.trim().is_empty() {
                meta.manifest_digest = bundle.manifest_digest.clone();
            }
        }
        Self::apply_repository_license(&mut meta, item, lock);
        meta.gated = archive::gated_flag(&item.gated)
            || lock
                .repo_meta
                .as_ref()
                .map(|repo| archive::gated_flag(&repo.gated))
                .unwrap_or(false);
        meta.redistributable = item.redistributable.clone();
        meta
    }

    /// Metadata for an orphan lock whose manifest entry is missing. Derived
    /// fields still come from the lock, so a backfill does not discard the
    /// bundle facts captured by a download.
    pub fn from_lock(kind: &str, lock: &Lock) -> Self {
        let mut meta = Self {
            source_type: source_type_for(kind, &lock.repo_type, &lock.repo).to_string(),
            format: infer_format(kind, &lock.files),
            quantization: infer_quantization(&lock.files),
            ..Self::default()
        };
        if let Some(bundle) = lock
            .repo_meta
            .as_ref()
            .and_then(|repo| repo.bundle.as_ref())
        {
            if !bundle.format.trim().is_empty() {
                meta.format = bundle.format.clone();
            }
            if !bundle.quantization.trim().is_empty() {
                meta.quantization = bundle.quantization.clone();
            }
            if !bundle.parameters.trim().is_empty() {
                meta.parameters = bundle.parameters.clone();
            }
            meta.context_length = bundle.context_length;
            meta.manifest_digest = bundle.manifest_digest.clone();
        }
        if let Some(repo) = lock.repo_meta.as_ref() {
            let license = repo.license.trim().to_string();
            if archive::is_declared_license(&license) {
                meta.license = license;
                meta.license_source = if repo.license_source.trim().is_empty() {
                    "repository".to_string()
                } else {
                    repo.license_source.clone()
                };
            }
            meta.gated = archive::gated_flag(&repo.gated);
        }
        meta
    }

    fn apply_repository_license(meta: &mut Self, item: &ManifestItem, lock: &Lock) {
        let repository_license = lock
            .repo_meta
            .as_ref()
            .map(|repo| repo.license.trim().to_string())
            .unwrap_or_default();
        if archive::is_declared_license(&item.license) {
            meta.license = item.license.clone();
            meta.license_source = "manifest".to_string();
        } else if archive::is_declared_license(&repository_license) {
            meta.license = repository_license;
            meta.license_source = "repository".to_string();
        } else {
            meta.license = item.license.clone();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackfillItem {
    pub artifact: String,
    pub release: String,
    #[serde(default)]
    pub action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BackfillReport {
    pub volume: String,
    pub read_only: bool,
    pub apply: bool,
    pub eligible: usize,
    pub written: usize,
    pub existing: usize,
    pub repaired: usize,
    pub aliases_written: usize,
    pub skipped: usize,
    pub content_bytes: u64,
    pub items: Vec<BackfillItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PublishOutcome {
    pub descriptor: ReleaseDescriptor,
    pub descriptor_written: bool,
    pub aliases_written: bool,
    pub warnings: Vec<String>,
}

/// The source family used by descriptors and the catalog. It is deliberately
/// separate from `repo_type`, which describes the Hugging Face API shape.
pub fn source_type_for(kind: &str, repo_type: &str, repo: &str) -> &'static str {
    if repo_type.eq_ignore_ascii_case("ollama") || repo.trim_start().starts_with("ollama://") {
        return "ollama";
    }
    match kind {
        "manual" => "manual",
        "paper" => "paper",
        "git" => "git",
        _ if repo_type.eq_ignore_ascii_case("git") => "git",
        _ if repo.trim().is_empty() => "import",
        _ => "huggingface",
    }
}

pub fn artifact_key(artifact: &str) -> String {
    safe_key(artifact, "artifact")
}

pub fn release_key(release: &str) -> String {
    safe_key(release, "release")
}

fn safe_key(value: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let out = out.trim_matches(['-', '.']).to_string();
    let mut out = if out.is_empty() {
        fallback.to_string()
    } else {
        out
    };
    if out.len() > 120 {
        let digest = hex_sha256(value.as_bytes());
        out.truncate(96);
        out.push('-');
        out.push_str(&digest[..16]);
    }
    if !archive::safe_id(&out) {
        out.insert_str(0, "r-");
    }
    out
}

pub fn release_descriptor_path(root: &Path, artifact: &str, release: &str) -> PathBuf {
    root.join("00_meta")
        .join("releases")
        .join(artifact_key(artifact))
        .join(format!("{}.json", release_key(release)))
}

pub fn aliases_path(root: &Path, artifact: &str) -> PathBuf {
    root.join("00_meta")
        .join("aliases")
        .join(format!("{}.json", artifact_key(artifact)))
}

fn normalize_files(files: &[FileEntry]) -> Vec<(String, u64, String)> {
    let mut list: Vec<(String, u64, String)> = files
        .iter()
        .map(|file| {
            (
                file.path.replace('\\', "/"),
                file.size,
                file.sha256.trim().to_ascii_lowercase(),
            )
        })
        .collect();
    list.sort();
    list
}

/// A stable release ID for content without an upstream digest. Volatile fields
/// (timestamp, target, volume, materialization) are excluded on purpose.
pub fn content_release_id(artifact: &str, files: &[FileEntry]) -> String {
    #[derive(Serialize)]
    struct CanonicalFile<'a> {
        path: &'a str,
        size: u64,
        sha256: &'a str,
    }
    #[derive(Serialize)]
    struct Canonical<'a> {
        artifact: &'a str,
        files: Vec<CanonicalFile<'a>>,
    }
    let normalized = normalize_files(files);
    let canonical = Canonical {
        artifact,
        files: normalized
            .iter()
            .map(|(path, size, sha256)| CanonicalFile {
                path,
                size: *size,
                sha256,
            })
            .collect(),
    };
    let data = serde_json::to_vec(&canonical).unwrap_or_default();
    format!("sha256:{}", hex_sha256(&data))
}

pub fn release_id_for_view(view: &LockView<'_>) -> String {
    let revision = view.revision.trim();
    let upstream = matches!(view.source_type, "huggingface" | "git" | "ollama" | "paper");
    if upstream && !revision.is_empty() {
        return revision.to_string();
    }
    content_release_id(view.artifact, view.files)
}

pub fn role_for_path(path: &str) -> &'static str {
    let path = path.replace('\\', "/");
    let name = path
        .rsplit('/')
        .next()
        .unwrap_or(&path)
        .to_ascii_lowercase();
    let ext = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    if archive::is_documentation_path(&path) {
        return "license";
    }
    if name.starts_with("projector") {
        return "projector";
    }
    if name.starts_with("adapter") {
        return "adapter";
    }
    if matches!(
        name.as_str(),
        "template" | "template.mustache" | "system" | "params" | "parameters"
    ) {
        return match name.as_str() {
            "template" | "template.mustache" => "template",
            "system" => "system",
            _ => "params",
        };
    }
    if matches!(
        name.as_str(),
        "config.json" | "generation_config.json" | "adapter_config.json"
    ) {
        return "config";
    }
    if name.starts_with("tokenizer") || matches!(name.as_str(), "vocab.json" | "merges.txt") {
        return "tokenizer";
    }
    if name == "manifest.json" || name.ends_with(".manifest.json") {
        return "manifest";
    }
    match ext {
        "gguf" | "safetensors" | "bin" | "pt" | "pth" | "onnx" | "tflite" | "mlmodel" => "weights",
        "parquet" | "jsonl" | "arrow" | "csv" | "tsv" => "data",
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" => "source",
        "pdf" | "tex" | "bib" | "ris" => "metadata",
        "exe" | "msi" | "dll" | "so" | "dylib" | "appimage" => "binary",
        _ => "other",
    }
}

pub fn infer_format(kind: &str, files: &[FileEntry]) -> String {
    if kind.eq_ignore_ascii_case("git") {
        return "source".to_string();
    }
    let mut formats = BTreeSet::new();
    for file in files {
        let name = file.path.to_ascii_lowercase();
        let format = if name.ends_with(".gguf") {
            "gguf"
        } else if name.ends_with(".safetensors") {
            "safetensors"
        } else if name.ends_with(".onnx") {
            "onnx"
        } else if name.ends_with(".parquet") {
            "parquet"
        } else if name.ends_with(".jsonl") {
            "jsonl"
        } else if name.ends_with(".bin") || name.ends_with(".pt") || name.ends_with(".pth") {
            "pytorch"
        } else if name.ends_with(".zip") || name.ends_with(".tar") || name.ends_with(".gz") {
            "archive"
        } else {
            continue;
        };
        formats.insert(format);
    }
    formats
        .get("gguf")
        .or_else(|| formats.get("safetensors"))
        .or_else(|| formats.iter().next())
        .copied()
        .unwrap_or("")
        .to_string()
}

pub fn infer_quantization(files: &[FileEntry]) -> String {
    const KNOWN: [&str; 24] = [
        "q2_k", "q3_k_s", "q3_k_m", "q3_k_l", "q4_0", "q4_1", "q4_k_s", "q4_k_m", "q5_0", "q5_1",
        "q5_k_s", "q5_k_m", "q6_k", "q8_0", "iq1_s", "iq2_xxs", "iq2_xs", "iq2_s", "iq3_xxs",
        "iq3_xs", "iq3_s", "iq4_xs", "iq4_nl", "f16",
    ];
    for file in files {
        let lower = file.path.to_ascii_lowercase();
        for quant in ["fp16", "bf16"] {
            if lower.contains(quant) {
                return quant.to_ascii_uppercase();
            }
        }
        for token in KNOWN {
            if lower.contains(token) {
                return token.to_ascii_uppercase();
            }
        }
    }
    String::new()
}

fn release_file(file: &FileEntry) -> ReleaseFile {
    let sha = file.sha256.trim().to_ascii_lowercase();
    ReleaseFile {
        path: file.path.replace('\\', "/"),
        size: file.size,
        blob: if sha.is_empty() {
            String::new()
        } else {
            format!("sha256:{sha}")
        },
        sha256: sha,
        role: role_for_path(&file.path).to_string(),
    }
}

fn descriptor_from_view(
    view: &LockView<'_>,
    meta: &ReleaseMeta,
    mode: &str,
    available: bool,
) -> ReleaseDescriptor {
    let release = release_id_for_view(view);
    let (derived_url, _) = archive::source_links(view.repo, view.repo_type, view.revision);
    let source_url = if view.source_url.trim().is_empty() {
        derived_url
    } else {
        view.source_url.trim().to_string()
    };
    let format = if meta.format.trim().is_empty() {
        infer_format(view.kind, view.files)
    } else {
        meta.format.trim().to_string()
    };
    let quantization = if meta.quantization.trim().is_empty() {
        infer_quantization(view.files)
    } else {
        meta.quantization.trim().to_string()
    };
    let mut warnings = Vec::new();
    if view.complete && view.files.is_empty() && !view.kind.eq_ignore_ascii_case("git") {
        warnings.push("lock has no file list; release records source identity only".to_string());
    }
    ReleaseDescriptor {
        schema: RELEASE_SCHEMA,
        artifact: view.artifact.to_string(),
        release,
        kind: view.kind.to_string(),
        created_at: if view.downloaded_at.trim().is_empty() {
            archive::now_iso()
        } else {
            view.downloaded_at.to_string()
        },
        source: ReleaseSource {
            r#type: view.source_type.to_string(),
            url: source_url,
            repo: view.repo.to_string(),
            revision: if view.revision.trim().is_empty() {
                view.revision_requested.to_string()
            } else {
                view.revision.to_string()
            },
            manifest_digest: meta.manifest_digest.trim().to_string(),
        },
        format,
        quantization,
        parameters: meta.parameters.trim().to_string(),
        context_length: meta.context_length,
        license: meta.license.trim().to_string(),
        license_source: meta.license_source.trim().to_string(),
        gated: meta.gated,
        redistributable: meta.redistributable.clone(),
        total_bytes: if view.total_bytes > 0 {
            view.total_bytes
        } else {
            view.files.iter().map(|file| file.size).sum()
        },
        files: view.files.iter().map(release_file).collect(),
        available,
        pinned: false,
        materialization: Materialization {
            volume: view.volume.to_string(),
            target: view.target.to_string(),
            mode: mode.to_string(),
        },
        compatibility: Compatibility {
            item: view.artifact.to_string(),
            lock: format!("00_meta/locks/{}.json", view.artifact),
        },
        warnings,
    }
}

/// A descriptor for an existing lock with an explicit materialization target,
/// used by retention snapshots. Writing stays the caller's responsibility.
pub fn descriptor_for_lock(
    lock: &Lock,
    kind: &str,
    volume: &str,
    meta: &ReleaseMeta,
    mode: &str,
    target: &str,
) -> ReleaseDescriptor {
    let (derived_url, _) = archive::source_links(&lock.repo, &lock.repo_type, &lock.commit);
    let source_url = if lock.source_url.trim().is_empty() {
        derived_url
    } else {
        lock.source_url.clone()
    };
    let view = LockView {
        volume,
        artifact: &lock.id,
        kind,
        source_type: &meta.source_type,
        repo: &lock.repo,
        repo_type: &lock.repo_type,
        revision: &lock.commit,
        revision_requested: &lock.revision_requested,
        downloaded_at: &lock.downloaded_at,
        source_url: &source_url,
        target: &lock.target,
        total_bytes: lock.source_bytes(),
        files: &lock.files,
        complete: true,
    };
    let mut descriptor = descriptor_from_view(&view, meta, mode, true);
    descriptor.materialization.target = target.to_string();
    descriptor
}

fn summary_from_descriptor(
    descriptor: &ReleaseDescriptor,
    current: bool,
    synthetic: bool,
) -> ReleaseSummary {
    ReleaseSummary {
        release: descriptor.release.clone(),
        source_type: descriptor.source.r#type.clone(),
        source_url: descriptor.source.url.clone(),
        revision: descriptor.source.revision.clone(),
        format: descriptor.format.clone(),
        quantization: descriptor.quantization.clone(),
        parameters: descriptor.parameters.clone(),
        context_length: descriptor.context_length,
        created_at: descriptor.created_at.clone(),
        total_bytes: descriptor.total_bytes,
        file_count: descriptor.files.len(),
        available: descriptor.available,
        materialization: descriptor.materialization.mode.clone(),
        volume: descriptor.materialization.volume.clone(),
        target: descriptor.materialization.target.clone(),
        current,
        synthetic,
        pinned: descriptor.pinned,
    }
}

fn descriptor_is_current(descriptor: &ReleaseDescriptor, view: &LockView<'_>) -> bool {
    if descriptor.artifact != view.artifact || descriptor.release != release_id_for_view(view) {
        return false;
    }
    let expected = normalize_files(view.files);
    let actual: Vec<(String, u64, String)> = descriptor
        .files
        .iter()
        .map(|file| {
            (
                file.path.replace('\\', "/"),
                file.size,
                file.sha256.trim().to_ascii_lowercase(),
            )
        })
        .collect();
    expected == actual
}

/// All release sidecars found on one volume. Loading never writes: a read-only
/// volume produces the same view as a writable one.
#[derive(Debug, Clone, Default)]
pub struct ReleaseSet {
    pub descriptors: BTreeMap<String, Vec<ReleaseDescriptor>>,
    pub aliases: BTreeMap<String, AliasMap>,
    pub warnings: Vec<String>,
}

impl ReleaseSet {
    pub fn load(root: &Path) -> Self {
        let mut set = Self::default();
        let releases = root.join("00_meta").join("releases");
        if releases.is_dir() {
            let mut artifact_dirs: Vec<PathBuf> = std::fs::read_dir(&releases)
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            artifact_dirs.sort();
            for dir in artifact_dirs {
                let dir_name = dir
                    .file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or("")
                    .to_string();
                let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.extension().and_then(|value| value.to_str()) == Some("json")
                    })
                    .collect();
                paths.sort();
                for path in paths {
                    match read_descriptor(&path) {
                        Ok(descriptor) => {
                            if artifact_key(&descriptor.artifact) != dir_name
                                || release_key(&descriptor.release)
                                    != path
                                        .file_stem()
                                        .and_then(|value| value.to_str())
                                        .unwrap_or("")
                            {
                                set.warnings.push(format!(
                                    "release key mismatch in {}; descriptor ignored",
                                    path.display()
                                ));
                                continue;
                            }
                            set.descriptors
                                .entry(descriptor.artifact.clone())
                                .or_default()
                                .push(descriptor);
                        }
                        Err(err) => set.warnings.push(format!(
                            "invalid release descriptor {}: {err:#}",
                            path.display()
                        )),
                    }
                }
            }
        }
        for descriptors in set.descriptors.values_mut() {
            descriptors.sort_by(|left, right| {
                left.created_at
                    .cmp(&right.created_at)
                    .then_with(|| left.release.cmp(&right.release))
            });
        }

        let aliases_dir = root.join("00_meta").join("aliases");
        if aliases_dir.is_dir() {
            let mut paths: Vec<PathBuf> = std::fs::read_dir(&aliases_dir)
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("json"))
                .collect();
            paths.sort();
            for path in paths {
                match read_aliases(&path) {
                    Ok(Some(map)) => {
                        if map.artifact.trim().is_empty() {
                            set.warnings.push(format!(
                                "alias file {} has no artifact; ignored",
                                path.display()
                            ));
                            continue;
                        }
                        if artifact_key(&map.artifact)
                            != path
                                .file_stem()
                                .and_then(|value| value.to_str())
                                .unwrap_or("")
                        {
                            set.warnings.push(format!(
                                "alias key mismatch in {}; file ignored",
                                path.display()
                            ));
                            continue;
                        }
                        set.aliases.insert(map.artifact.clone(), map);
                    }
                    Ok(None) => {}
                    Err(err) => set
                        .warnings
                        .push(format!("invalid alias file {}: {err:#}", path.display())),
                }
            }
        }
        set
    }

    pub fn resolve(&self, view: &LockView<'_>) -> ResolvedRelease {
        let mut resolved = ResolvedRelease::default();
        if !view.complete {
            return resolved;
        }
        let mut warnings = Vec::new();
        let synthetic = descriptor_from_view(view, &ReleaseMeta::default(), "target", true);
        let mut current = synthetic.clone();
        let mut synthetic_current = true;
        let known = self.descriptors.get(view.artifact);
        if let Some(known) = known {
            let release = release_id_for_view(view);
            if let Some(descriptor) = known
                .iter()
                .find(|descriptor| descriptor.release == release)
            {
                if descriptor_is_current(descriptor, view) {
                    current = descriptor.clone();
                    synthetic_current = false;
                } else {
                    warnings.push(format!(
                        "release descriptor for {release} does not match the lock; the lock wins"
                    ));
                }
            }
        }

        let mut summaries: BTreeMap<String, ReleaseSummary> = BTreeMap::new();
        if let Some(known) = known {
            for descriptor in known {
                if descriptor.release == current.release {
                    continue;
                }
                summaries.insert(
                    descriptor.release.clone(),
                    summary_from_descriptor(descriptor, false, false),
                );
            }
        }
        summaries.insert(
            current.release.clone(),
            summary_from_descriptor(&current, true, synthetic_current),
        );
        let mut releases: Vec<ReleaseSummary> = summaries.into_values().collect();
        releases.sort_by(|left, right| {
            right
                .current
                .cmp(&left.current)
                .then_with(|| right.created_at.cmp(&left.created_at))
                .then_with(|| left.release.cmp(&right.release))
        });

        let mut aliases = self
            .aliases
            .get(view.artifact)
            .map(|map| map.aliases.clone())
            .unwrap_or_default();
        if aliases.is_empty() {
            aliases.insert("latest".to_string(), current.release.clone());
            if !view.revision_requested.trim().is_empty() {
                aliases.insert(
                    view.revision_requested.trim().to_string(),
                    current.release.clone(),
                );
            }
        } else if let Some(latest) = aliases.get("latest") {
            if latest != &current.release {
                warnings.push(format!(
                    "alias latest points to {latest}, not the current lock release {}",
                    current.release
                ));
            }
        } else {
            aliases.insert("latest".to_string(), current.release.clone());
        }

        resolved.current = Some(summary_from_descriptor(&current, true, synthetic_current));
        resolved.releases = releases;
        resolved.aliases = aliases;
        resolved.warning = warnings.join("; ");
        resolved
    }

    /// Merge historical releases and conflicting aliases from another volume.
    /// The selected volume stays authoritative for the current release.
    pub fn merge_volume(&self, resolved: &mut ResolvedRelease, artifact: &str) {
        if let Some(known) = self.descriptors.get(artifact) {
            for descriptor in known {
                if let Some(existing) = resolved
                    .releases
                    .iter_mut()
                    .find(|release| release.release == descriptor.release)
                {
                    if descriptor.available && !existing.available {
                        existing.available = true;
                        existing.materialization = descriptor.materialization.mode.clone();
                        existing.target = descriptor.materialization.target.clone();
                    }
                    continue;
                }
                resolved
                    .releases
                    .push(summary_from_descriptor(descriptor, false, false));
            }
            resolved.releases.sort_by(|left, right| {
                right
                    .current
                    .cmp(&left.current)
                    .then_with(|| right.created_at.cmp(&left.created_at))
                    .then_with(|| left.release.cmp(&right.release))
            });
        }
        if let Some(other) = self.aliases.get(artifact) {
            if let Some(current) = &resolved.current {
                let own = resolved.aliases.clone();
                if !other.aliases.is_empty() && !own.is_empty() && other.aliases != own {
                    let message = format!(
                        "aliases for {} differ on another volume; the selected volume wins",
                        current.release
                    );
                    if !resolved.warning.contains(&message) {
                        if !resolved.warning.is_empty() {
                            resolved.warning.push_str("; ");
                        }
                        resolved.warning.push_str(&message);
                    }
                }
            }
        }
    }
}

fn read_descriptor(path: &Path) -> Result<ReleaseDescriptor> {
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let raw = raw.trim_start_matches('\u{feff}');
    let descriptor: ReleaseDescriptor = serde_json::from_str(raw)
        .with_context(|| format!("invalid release JSON in {}", path.display()))?;
    if descriptor.schema != RELEASE_SCHEMA {
        bail!(
            "release schema {} not supported (expected {})",
            descriptor.schema,
            RELEASE_SCHEMA
        );
    }
    if descriptor.artifact.trim().is_empty() || descriptor.release.trim().is_empty() {
        bail!("release descriptor without artifact or release");
    }
    Ok(descriptor)
}

pub fn read_aliases(path: &Path) -> Result<Option<AliasMap>> {
    if !path.exists() {
        return Ok(None);
    }
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let raw = raw.trim_start_matches('\u{feff}');
    let map: AliasMap = serde_json::from_str(raw)
        .with_context(|| format!("invalid alias JSON in {}", path.display()))?;
    if map.schema != ALIAS_SCHEMA {
        bail!(
            "alias schema {} not supported (expected {})",
            map.schema,
            ALIAS_SCHEMA
        );
    }
    Ok(Some(map))
}

pub fn load_aliases(root: &Path, artifact: &str) -> Result<Option<AliasMap>> {
    read_aliases(&aliases_path(root, artifact))
}

/// Write a descriptor without overwriting a different immutable release.
pub fn write_descriptor(
    root: &Path,
    descriptor: &ReleaseDescriptor,
    overwrite: bool,
) -> Result<bool> {
    if descriptor.schema != RELEASE_SCHEMA {
        bail!("unsupported release schema {}", descriptor.schema);
    }
    if !archive::safe_id(&descriptor.artifact) {
        bail!("invalid artifact id {:?}", descriptor.artifact);
    }
    if descriptor.release.trim().is_empty() {
        bail!("release id is empty");
    }
    let path = release_descriptor_path(root, &descriptor.artifact, &descriptor.release);
    if path.exists() {
        match read_descriptor(&path) {
            Ok(existing) if existing == *descriptor => return Ok(false),
            Ok(_) if !overwrite => {
                bail!(
                    "release {} for {} already exists with different metadata",
                    descriptor.release,
                    descriptor.artifact
                )
            }
            Ok(_) | Err(_) => {}
        }
    }
    let data = serde_json::to_vec_pretty(descriptor).context("serializing release descriptor")?;
    crate::control::write_atomic(&path, &data)?;
    Ok(true)
}

pub fn write_aliases(root: &Path, map: &AliasMap) -> Result<()> {
    if map.artifact.trim().is_empty() {
        bail!("alias map without artifact");
    }
    let mut map = map.clone();
    map.schema = ALIAS_SCHEMA;
    map.updated_at = archive::now_iso();
    let data = serde_json::to_vec_pretty(&map).context("serializing alias map")?;
    crate::control::write_atomic(&aliases_path(root, &map.artifact), &data)
}

pub fn set_alias(root: &Path, artifact: &str, alias: &str, release: &str) -> Result<AliasMap> {
    let alias = alias.trim();
    if alias.is_empty() || alias.chars().any(char::is_control) {
        bail!("invalid alias name");
    }
    if release.trim().is_empty() {
        bail!("alias target is empty");
    }
    let mut map = load_aliases(root, artifact)?.unwrap_or_else(|| AliasMap {
        schema: ALIAS_SCHEMA,
        artifact: artifact.to_string(),
        ..AliasMap::default()
    });
    if !map.artifact.trim().is_empty() && map.artifact != artifact {
        bail!(
            "alias file for {} claims artifact {}",
            artifact,
            map.artifact
        );
    }
    map.artifact = artifact.to_string();
    map.aliases.insert(alias.to_string(), release.to_string());
    write_aliases(root, &map)?;
    Ok(map)
}

fn mark_replaced_descriptors(
    root: &Path,
    descriptor: &ReleaseDescriptor,
    warnings: &mut Vec<String>,
) {
    let dir = root
        .join("00_meta")
        .join("releases")
        .join(artifact_key(&descriptor.artifact));
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("json"))
        .collect();
    paths.sort();
    for path in paths {
        let Ok(mut existing) = read_descriptor(&path) else {
            continue;
        };
        if existing.release == descriptor.release {
            continue;
        }
        let same_target = !descriptor.materialization.target.is_empty()
            && existing.materialization.target == descriptor.materialization.target;
        let target_missing = !existing.materialization.target.is_empty() && {
            let target = root.join(&existing.materialization.target);
            !target.exists()
        };
        if (same_target || target_missing) && existing.available {
            existing.available = false;
            existing.materialization.mode = "metadata".to_string();
            let note = format!(
                "content replaced by release {}; descriptor kept as metadata",
                descriptor.release
            );
            if !existing.warnings.contains(&note) {
                existing.warnings.push(note);
            }
            let data = match serde_json::to_vec_pretty(&existing) {
                Ok(data) => data,
                Err(err) => {
                    warnings.push(format!("cannot serialize {}: {err}", path.display()));
                    continue;
                }
            };
            if let Err(err) = crate::control::write_atomic(&path, &data) {
                warnings.push(format!(
                    "cannot mark {} as metadata-only: {err:#}",
                    path.display()
                ));
            }
        }
    }
}

/// Publish a lock as a release. Called immediately after `Lock::write`, which
/// stays the completion proof. A descriptor or alias failure is reported to the
/// caller but never invalidates the completed download.
pub fn publish_lock(
    root: &Path,
    lock: &Lock,
    kind: &str,
    volume: &str,
    meta: &ReleaseMeta,
) -> Result<PublishOutcome> {
    let (derived_url, _) = archive::source_links(&lock.repo, &lock.repo_type, &lock.commit);
    let source_url = if lock.source_url.trim().is_empty() {
        derived_url
    } else {
        lock.source_url.clone()
    };
    let view = LockView {
        volume,
        artifact: &lock.id,
        kind,
        source_type: &meta.source_type,
        repo: &lock.repo,
        repo_type: &lock.repo_type,
        revision: &lock.commit,
        revision_requested: &lock.revision_requested,
        downloaded_at: &lock.downloaded_at,
        source_url: &source_url,
        target: &lock.target,
        total_bytes: lock.source_bytes(),
        files: &lock.files,
        complete: true,
    };
    let mut descriptor = descriptor_from_view(&view, meta, &meta.materialization_mode, true);
    if let Ok(existing) = read_descriptor(&release_descriptor_path(
        root,
        &descriptor.artifact,
        &descriptor.release,
    )) {
        if existing.release == descriptor.release {
            descriptor.pinned = existing.pinned;
        }
    }
    let mut warnings = Vec::new();
    let descriptor_written = match write_descriptor(root, &descriptor, false) {
        Ok(written) => written,
        Err(err) => {
            // A snapshot can rewrite the descriptor for this release before a
            // forced re-download that produces identical content. The release
            // identity is the same, so only its materialization changed:
            // updating the derived sidecar is safe.
            let path = release_descriptor_path(root, &descriptor.artifact, &descriptor.release);
            if read_descriptor(&path)
                .map(|existing| {
                    existing.artifact == descriptor.artifact
                        && existing.release == descriptor.release
                })
                .unwrap_or(false)
            {
                match write_descriptor(root, &descriptor, true) {
                    Ok(written) => written,
                    Err(err) => {
                        warnings.push(format!("release descriptor not written: {err:#}"));
                        false
                    }
                }
            } else {
                warnings.push(format!("release descriptor not written: {err:#}"));
                false
            }
        }
    };
    let descriptor_path = release_descriptor_path(root, &descriptor.artifact, &descriptor.release);
    let descriptor_present = descriptor_written
        || (descriptor_path.exists()
            && read_descriptor(&descriptor_path)
                .map(|existing| existing == descriptor)
                .unwrap_or(false));
    if descriptor_present {
        mark_replaced_descriptors(root, &descriptor, &mut warnings);
    }
    let mut aliases_written = false;
    if descriptor_present {
        let mut aliases = vec![("latest", descriptor.release.as_str())];
        let requested = lock.revision_requested.trim();
        if !requested.is_empty() && requested != "latest" {
            aliases.push((requested, descriptor.release.as_str()));
        }
        for (alias, release) in aliases {
            match set_alias(root, &descriptor.artifact, alias, release) {
                Ok(_) => aliases_written = true,
                Err(err) => warnings.push(format!("alias {alias} not written: {err:#}")),
            }
        }
    }
    if let Err(err) = append_audit(
        root,
        json!({
            "at": archive::now_iso(),
            "action": "release.publish",
            "artifact": descriptor.artifact,
            "release": descriptor.release,
            "volume": volume,
            "descriptor_written": descriptor_written,
            "aliases_written": aliases_written,
        }),
    ) {
        warnings.push(format!("release audit not written: {err:#}"));
    }
    Ok(PublishOutcome {
        descriptor,
        descriptor_written,
        aliases_written,
        warnings,
    })
}

pub fn append_audit(root: &Path, entry: Value) -> Result<()> {
    let dir = root.join("00_meta");
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let path = dir.join("audit.jsonl");
    let line = serde_json::to_string(&entry).context("audit serialization")?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    writeln!(file, "{line}").with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Derive descriptors for existing locks. Preview is always read-only; apply
/// refuses a read-only volume and writes an audit record.
pub fn backfill_volume(volume: &VolumeConfig, apply: bool) -> Result<BackfillReport> {
    if apply && volume.read_only {
        bail!(
            "volume {} is read-only; release backfill cannot write",
            volume.id
        );
    }
    let manifest = Manifest::load(&volume.root)?;
    let locks = Lock::load_all(&volume.root)?;
    let mut report = BackfillReport {
        volume: volume.id.clone(),
        read_only: volume.read_only,
        apply,
        ..BackfillReport::default()
    };
    let mut items_by_id: BTreeMap<&str, &ManifestItem> = BTreeMap::new();
    for item in &manifest.items {
        items_by_id.entry(item.id.as_str()).or_insert(item);
    }
    let mut alias_entries: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (id, lock) in &locks {
        report.eligible += 1;
        report.content_bytes = report.content_bytes.saturating_add(lock.source_bytes());
        let item = items_by_id.get(id.as_str()).copied();
        let kind = item
            .map(|item| item.kind.as_str())
            .filter(|kind| !kind.is_empty())
            .unwrap_or(if lock.repo_type.is_empty() {
                "model"
            } else {
                lock.repo_type.as_str()
            });
        let mut meta = item
            .map(|item| ReleaseMeta::from_item_and_lock(item, lock))
            .unwrap_or_else(|| ReleaseMeta::from_lock(kind, lock));
        if meta.source_type.trim().is_empty() {
            meta.source_type = source_type_for(kind, &lock.repo_type, &lock.repo).to_string();
        }
        let (derived_url, _) = archive::source_links(&lock.repo, &lock.repo_type, &lock.commit);
        let source_url = if lock.source_url.trim().is_empty() {
            derived_url
        } else {
            lock.source_url.clone()
        };
        let view = LockView {
            volume: &volume.id,
            artifact: &lock.id,
            kind,
            source_type: &meta.source_type,
            repo: &lock.repo,
            repo_type: &lock.repo_type,
            revision: &lock.commit,
            revision_requested: &lock.revision_requested,
            downloaded_at: &lock.downloaded_at,
            source_url: &source_url,
            target: &lock.target,
            total_bytes: lock.source_bytes(),
            files: &lock.files,
            complete: true,
        };
        let descriptor = descriptor_from_view(&view, &meta, "target", true);
        let path = release_descriptor_path(&volume.root, &descriptor.artifact, &descriptor.release);
        let mut action = "create";
        if path.exists() {
            match read_descriptor(&path) {
                Ok(existing) if existing == descriptor => {
                    report.existing += 1;
                    let aliases = alias_entries
                        .entry(descriptor.artifact.clone())
                        .or_default();
                    aliases.insert("latest".to_string(), descriptor.release.clone());
                    if !lock.revision_requested.trim().is_empty() {
                        aliases.insert(
                            lock.revision_requested.trim().to_string(),
                            descriptor.release.clone(),
                        );
                    }
                    report.items.push(BackfillItem {
                        artifact: descriptor.artifact.clone(),
                        release: descriptor.release.clone(),
                        action: "existing".to_string(),
                        reason: String::new(),
                    });
                    continue;
                }
                Ok(_) | Err(_) => {
                    action = "repair";
                }
            }
        }
        if apply {
            if let Err(err) = write_descriptor(&volume.root, &descriptor, true) {
                report.skipped += 1;
                report.warnings.push(format!(
                    "release {} for {} not written: {err:#}",
                    descriptor.release, descriptor.artifact
                ));
                report.items.push(BackfillItem {
                    artifact: descriptor.artifact.clone(),
                    release: descriptor.release.clone(),
                    action: "skip".to_string(),
                    reason: format!("{err:#}"),
                });
                continue;
            }
            let aliases = alias_entries
                .entry(descriptor.artifact.clone())
                .or_default();
            aliases.insert("latest".to_string(), descriptor.release.clone());
            if !lock.revision_requested.trim().is_empty() {
                aliases.insert(
                    lock.revision_requested.trim().to_string(),
                    descriptor.release.clone(),
                );
            }
            if action == "repair" {
                report.repaired += 1;
            } else {
                report.written += 1;
            }
        } else if action == "repair" {
            report.repaired += 1;
        } else {
            report.written += 1;
        }
        report.items.push(BackfillItem {
            artifact: descriptor.artifact,
            release: descriptor.release,
            action: action.to_string(),
            reason: String::new(),
        });
    }

    if apply {
        for (artifact, entries) in alias_entries {
            let mut map = load_aliases(&volume.root, &artifact)?.unwrap_or_else(|| AliasMap {
                schema: ALIAS_SCHEMA,
                artifact: artifact.clone(),
                ..AliasMap::default()
            });
            map.artifact = artifact.clone();
            let before = map.aliases.clone();
            map.aliases.extend(entries);
            if map.aliases == before {
                continue;
            }
            match write_aliases(&volume.root, &map) {
                Ok(()) => report.aliases_written += 1,
                Err(err) => report
                    .warnings
                    .push(format!("aliases for {artifact} not written: {err:#}")),
            }
        }
        if report.written > 0 || report.repaired > 0 || report.aliases_written > 0 {
            let entry = json!({
                "at": archive::now_iso(),
                "action": "release.backfill",
                "volume": volume.id,
                "written": report.written,
                "repaired": report.repaired,
                "aliases_written": report.aliases_written,
                "existing": report.existing,
                "items": report.items.iter().filter(|item| item.action != "existing")
                    .map(|item| item.artifact.clone()).collect::<Vec<_>>(),
                "actor": "admin",
            });
            if let Err(err) = append_audit(&volume.root, entry) {
                report.warnings.push(format!("audit not written: {err:#}"));
            }
        }
    }
    Ok(report)
}

fn hex_sha256(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-release-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn file(path: &str, size: u64, sha: &str) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size,
            sha256: sha.to_string(),
        }
    }

    fn lock(id: &str, commit: &str) -> Lock {
        Lock {
            id: id.to_string(),
            repo: "org/model".to_string(),
            repo_type: "model".to_string(),
            commit: commit.to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-02T03:04:05+00:00".to_string(),
            source_url: "https://huggingface.co/org/model".to_string(),
            source_revision_url: String::new(),
            target: format!("01_modelli/{id}"),
            total_bytes: 10,
            files: vec![
                file("README.md", 2, &"a".repeat(64)),
                file("model.gguf", 8, &"b".repeat(64)),
            ],
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        }
    }

    fn manifest_item() -> ManifestItem {
        ManifestItem {
            id: "demo".to_string(),
            family: String::new(),
            kind: "model".to_string(),
            repo: "ollama://library/demo".to_string(),
            category: String::new(),
            tier: "core".to_string(),
            format: String::new(),
            size_gb: 0.0,
            license: String::new(),
            gated: Value::Bool(false),
            redistributable: Value::Bool(true),
            target: "01_modelli/demo".to_string(),
            revision: Some("7b".to_string()),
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

    fn view<'a>(lock: &'a Lock, source_type: &'a str) -> LockView<'a> {
        LockView {
            volume: "main",
            artifact: &lock.id,
            kind: "model",
            source_type,
            repo: &lock.repo,
            repo_type: &lock.repo_type,
            revision: &lock.commit,
            revision_requested: &lock.revision_requested,
            downloaded_at: &lock.downloaded_at,
            source_url: &lock.source_url,
            target: &lock.target,
            total_bytes: lock.total_bytes,
            files: &lock.files,
            complete: true,
        }
    }

    #[test]
    fn release_id_is_deterministic_for_content_and_source() {
        let first = lock("demo", "abc123");
        let mut second = first.clone();
        second.target = "another/target".to_string();
        second.downloaded_at = "2030-01-01T00:00:00+00:00".to_string();
        assert_eq!(release_id_for_view(&view(&first, "huggingface")), "abc123");
        assert_eq!(
            release_id_for_view(&view(&first, "huggingface")),
            release_id_for_view(&view(&second, "huggingface"))
        );
        let content = release_id_for_view(&view(&first, "import"));
        assert!(content.starts_with("sha256:"));
        let mut reordered = first.clone();
        reordered.files.reverse();
        assert_eq!(content, release_id_for_view(&view(&reordered, "import")));
        let mut changed = first.clone();
        changed.files[1].size = 9;
        assert_ne!(content, release_id_for_view(&view(&changed, "import")));
    }

    #[test]
    fn old_lock_gets_a_synthetic_release_and_aliases_in_memory() {
        let root = temp_root("old-lock");
        let lock = lock("demo", "abc123");
        let set = ReleaseSet::load(&root);
        let resolved = set.resolve(&view(&lock, "huggingface"));
        let current = resolved.current.expect("synthetic release");
        assert_eq!(current.release, "abc123");
        assert!(current.synthetic);
        assert_eq!(resolved.aliases.get("latest"), Some(&"abc123".to_string()));
        assert!(!root.join("00_meta").exists());
    }

    #[test]
    fn ollama_bundle_facts_reach_release_metadata() {
        let mut lock = lock("demo", "sha256:abc123");
        lock.repo = "ollama://library/demo".to_string();
        lock.repo_type = "ollama".to_string();
        lock.repo_meta = Some(archive::RepoMetadata {
            license: "mit".to_string(),
            license_source: "repository".to_string(),
            bundle: Some(archive::BundleMetadata {
                format: "gguf".to_string(),
                family: "demo".to_string(),
                parameters: "7B".to_string(),
                quantization: "Q4_K_M".to_string(),
                context_length: Some(32768),
                manifest_digest: "sha256:abc123".to_string(),
                ..archive::BundleMetadata::default()
            }),
            ..archive::RepoMetadata::default()
        });
        let item = manifest_item();
        let meta = ReleaseMeta::from_item_and_lock(&item, &lock);
        assert_eq!(meta.source_type, "ollama");
        assert_eq!(meta.format, "gguf");
        assert_eq!(meta.parameters, "7B");
        assert_eq!(meta.quantization, "Q4_K_M");
        assert_eq!(meta.context_length, Some(32768));
        assert_eq!(meta.manifest_digest, "sha256:abc123");
        assert_eq!(meta.license, "mit");
        assert_eq!(meta.license_source, "repository");

        // Orphan locks (manifest entry removed) must keep the same facts.
        let orphan = ReleaseMeta::from_lock("model", &lock);
        assert_eq!(orphan.source_type, "ollama");
        assert_eq!(orphan.format, "gguf");
        assert_eq!(orphan.parameters, "7B");
    }

    #[test]
    fn publish_writes_descriptor_alias_and_audit() {
        let root = temp_root("publish");
        let lock = lock("demo", "abc123");
        let outcome = publish_lock(
            &root,
            &lock,
            "model",
            "main",
            &ReleaseMeta {
                source_type: "huggingface".to_string(),
                ..ReleaseMeta::default()
            },
        )
        .unwrap();
        assert!(outcome.descriptor_written);
        let path = release_descriptor_path(&root, "demo", "abc123");
        assert!(path.exists());
        let alias = load_aliases(&root, "demo").unwrap().unwrap();
        assert_eq!(alias.aliases.get("latest"), Some(&"abc123".to_string()));
        assert!(root.join("00_meta/audit.jsonl").exists());

        let set = ReleaseSet::load(&root);
        let resolved = set.resolve(&view(&lock, "huggingface"));
        assert!(!resolved.current.unwrap().synthetic);
        assert_eq!(resolved.releases.len(), 1);
    }

    #[test]
    fn a_descriptor_that_does_not_match_the_lock_is_ignored() {
        let root = temp_root("mismatch");
        let lock = lock("demo", "abc123");
        let mut descriptor = descriptor_from_view(
            &view(&lock, "huggingface"),
            &ReleaseMeta {
                source_type: "huggingface".to_string(),
                ..ReleaseMeta::default()
            },
            "target",
            true,
        );
        descriptor.files[0].size = 99;
        write_descriptor(&root, &descriptor, true).unwrap();
        let resolved = ReleaseSet::load(&root).resolve(&view(&lock, "huggingface"));
        assert!(resolved.current.unwrap().synthetic);
        assert!(resolved.warning.contains("does not match the lock"));
    }

    #[test]
    fn publishing_a_new_release_marks_the_reused_target_metadata_only() {
        let root = temp_root("update");
        let first = lock("demo", "abc123");
        publish_lock(
            &root,
            &first,
            "model",
            "main",
            &ReleaseMeta {
                source_type: "huggingface".to_string(),
                ..ReleaseMeta::default()
            },
        )
        .unwrap();
        let mut second = first.clone();
        second.commit = "def456".to_string();
        publish_lock(
            &root,
            &second,
            "model",
            "main",
            &ReleaseMeta {
                source_type: "huggingface".to_string(),
                ..ReleaseMeta::default()
            },
        )
        .unwrap();
        let old = read_descriptor(&release_descriptor_path(&root, "demo", "abc123")).unwrap();
        assert!(!old.available);
        assert_eq!(old.materialization.mode, "metadata");
        let set = ReleaseSet::load(&root);
        let resolved = set.resolve(&view(&second, "huggingface"));
        assert_eq!(resolved.releases.len(), 2);
        assert_eq!(resolved.current.unwrap().release, "def456");
    }

    #[test]
    fn backfill_preview_is_read_only_and_apply_refuses_read_only_volume() {
        let root = temp_root("backfill");
        let mut lock = lock("demo", "abc123");
        lock.write(&root).unwrap();
        let volume = VolumeConfig {
            id: "main".to_string(),
            root: root.clone(),
            read_only: true,
        };
        let preview = backfill_volume(&volume, false).unwrap();
        assert_eq!(preview.eligible, 1);
        assert_eq!(preview.written, 1);
        assert!(!root.join("00_meta/releases").exists());
        let error = backfill_volume(&volume, true).unwrap_err();
        assert!(error.to_string().contains("read-only"));
        assert!(!root.join("00_meta/releases").exists());
    }

    #[test]
    fn backfill_writes_and_audits_on_a_writable_volume() {
        let root = temp_root("backfill-write");
        let mut lock = lock("demo", "abc123");
        lock.write(&root).unwrap();
        let volume = VolumeConfig {
            id: "main".to_string(),
            root: root.clone(),
            read_only: false,
        };
        let report = backfill_volume(&volume, true).unwrap();
        assert_eq!(report.written, 1);
        assert!(release_descriptor_path(&root, "demo", "abc123").exists());
        assert!(root.join("00_meta/audit.jsonl").exists());
        let second = backfill_volume(&volume, true).unwrap();
        assert_eq!(second.existing, 1);
        assert_eq!(second.written, 0);
    }

    #[test]
    fn backfill_repairs_missing_aliases_for_an_existing_descriptor() {
        let root = temp_root("alias-repair");
        let mut lock = lock("demo", "abc123");
        lock.write(&root).unwrap();
        let volume = VolumeConfig {
            id: "main".to_string(),
            root: root.clone(),
            read_only: false,
        };
        backfill_volume(&volume, true).unwrap();
        std::fs::remove_dir_all(root.join("00_meta/aliases")).unwrap();
        let report = backfill_volume(&volume, true).unwrap();
        assert_eq!(report.existing, 1);
        assert_eq!(report.written, 0);
        assert_eq!(report.aliases_written, 1);
        let aliases = load_aliases(&root, "demo").unwrap().unwrap();
        assert_eq!(aliases.aliases.get("latest"), Some(&"abc123".to_string()));
    }

    #[test]
    fn aliases_differing_across_volumes_are_reported() {
        let root_a = temp_root("alias-a");
        let root_b = temp_root("alias-b");
        let mut lock = lock("demo", "abc123");
        lock.write(&root_a).unwrap();
        lock.write(&root_b).unwrap();
        let volume_a = VolumeConfig {
            id: "a".to_string(),
            root: root_a.clone(),
            read_only: false,
        };
        let volume_b = VolumeConfig {
            id: "b".to_string(),
            root: root_b.clone(),
            read_only: false,
        };
        backfill_volume(&volume_a, true).unwrap();
        backfill_volume(&volume_b, true).unwrap();
        set_alias(&root_b, "demo", "latest", "def456").unwrap();
        let set_a = ReleaseSet::load(&root_a);
        let set_b = ReleaseSet::load(&root_b);
        let mut resolved = set_a.resolve(&view(&lock, "huggingface"));
        set_b.merge_volume(&mut resolved, "demo");
        assert!(resolved.warning.contains("differ on another volume"));
    }

    #[test]
    fn paths_and_roles_are_stable() {
        assert_eq!(artifact_key("qwen2.5-coder"), "qwen2.5-coder");
        assert_eq!(release_key("sha256:abc"), "sha256-abc");
        assert_eq!(role_for_path("README.md"), "license");
        assert_eq!(role_for_path("model.gguf"), "weights");
        assert_eq!(role_for_path("config.json"), "config");
        assert_eq!(
            infer_quantization(&[file("m-Q4_K_M.gguf", 1, "")]),
            "Q4_K_M"
        );
    }
}
