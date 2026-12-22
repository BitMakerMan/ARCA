use anyhow::{bail, Context, Result};
use chrono::{Local, SecondsFormat};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MANIFEST_SCHEMA: u32 = 1;
pub const DEFAULT_BUDGET_GB: f64 = 1600.0;

/// Manifest and lock are the contract between Arca and the archive. The format
/// stays compatible with archives created by legacy Arca engines: Arca can read
/// old locks and write new locks that the old engine understands.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default = "default_manifest_schema")]
    pub schema: u32,
    #[serde(default)]
    pub archive: ArchiveMeta,
    #[serde(default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub items: Vec<ManifestItem>,
}

fn default_manifest_schema() -> u32 {
    MANIFEST_SCHEMA
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveMeta {
    #[serde(default = "default_archive_name")]
    pub name: String,
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub updated: String,
    #[serde(default = "default_tier")]
    pub default_tier: String,
    #[serde(default = "default_budget_gb")]
    pub budget_gb: f64,
    #[serde(default)]
    pub description: String,
}

fn default_archive_name() -> String {
    "Arca".to_string()
}

fn default_tier() -> String {
    "core".to_string()
}

fn default_budget_gb() -> f64 {
    DEFAULT_BUDGET_GB
}

impl Default for ArchiveMeta {
    fn default() -> Self {
        Self {
            name: default_archive_name(),
            root: String::new(),
            created: String::new(),
            updated: String::new(),
            default_tier: default_tier(),
            budget_gb: default_budget_gb(),
            description: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Defaults {
    #[serde(default)]
    pub model: PatternSet,
    #[serde(default)]
    pub dataset: PatternSet,
    #[serde(default)]
    pub git: PatternSet,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatternSet {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestItem {
    pub id: String,
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub category: String,
    #[serde(default = "default_tier")]
    pub tier: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub size_gb: f64,
    #[serde(default)]
    pub license: String,
    #[serde(default = "default_false")]
    pub gated: Value,
    #[serde(default = "default_true")]
    pub redistributable: Value,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub allow: Option<Vec<String>>,
    #[serde(default)]
    pub ignore: Option<Vec<String>>,
    #[serde(default)]
    pub select: Option<Select>,
    #[serde(default)]
    pub docs: Vec<String>,
    #[serde(default)]
    pub download_last: bool,
    /// Ollama platform selector (`linux/amd64`) or a manifest digest. Other
    /// sources ignore it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub variant: String,
}

impl ManifestItem {
    pub fn repo_type(&self) -> &'static str {
        if self.kind.eq_ignore_ascii_case("dataset") {
            "dataset"
        } else {
            "model"
        }
    }

    pub fn revision(&self) -> &str {
        self.revision
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("main")
    }

    /// Ollama entries keep the normal `model` kind so old readers still
    /// understand them; the canonical `ollama://` repository marks the source.
    pub fn is_ollama(&self) -> bool {
        let repo = self.repo.trim_start().to_ascii_lowercase();
        repo.starts_with("ollama://")
            || repo.starts_with("https://ollama.com/")
            || repo.starts_with("https://registry.ollama.ai/")
    }

    pub fn expected_bytes(&self) -> u64 {
        (self.size_gb.max(0.0) * 1_000_000_000.0).round() as u64
    }

    pub fn patterns(&self, defaults: &Defaults) -> (Vec<String>, Vec<String>) {
        let default = match self.kind.as_str() {
            "dataset" => &defaults.dataset,
            "git" => &defaults.git,
            _ => &defaults.model,
        };
        let allow = self
            .allow
            .clone()
            .filter(|value| !value.is_empty())
            .or_else(|| {
                if default.allow.is_empty() {
                    None
                } else {
                    Some(default.allow.clone())
                }
            })
            .unwrap_or_else(|| vec!["*".to_string()]);
        let ignore = match &self.ignore {
            Some(value) => value.clone(),
            None if self.allow.as_ref().is_some_and(|value| !value.is_empty()) => Vec::new(),
            None => default.ignore.clone(),
        };
        (allow, ignore)
    }
}

fn default_false() -> Value {
    Value::Bool(false)
}

fn default_true() -> Value {
    Value::Bool(true)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Select {
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub count: usize,
    #[serde(default = "default_true_bool")]
    pub spread: bool,
    #[serde(default)]
    pub extra: Vec<String>,
}

fn default_true_bool() -> bool {
    true
}

/// Repository-level facts captured when the item is downloaded. They stay in
/// the lock so a later P2P policy check does not depend on the live source or
/// on a manually edited manifest field.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepoMetadata {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license: String,
    /// Where `license` came from, for example `huggingface-card`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license_source: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub gated: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_modified: String,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub used_storage: u64,
    /// README, licence, notice and other documentation files archived with
    /// the item. These are the evidence used by the redistribution policy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documentation: Vec<String>,
    /// Facts from an OCI/Ollama manifest. Old locks have no bundle and stay
    /// valid; the field is only written when a bundle was actually resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<BundleMetadata>,
}

/// Provenance for a complete Ollama/OCI bundle. The lock file list remains the
/// authority for content; these fields describe the source manifest and the
/// runtime facts extracted from its config layer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BundleMetadata {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub format: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub family: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parameters: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quantization: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manifest_digest: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub platform: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<BundleLayer>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BundleLayer {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub digest: String,
    #[serde(default)]
    pub size: u64,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

/// Interpret the manifest/source `gated` flag, which may be a boolean, a
/// string or a structured object depending on the source.
pub fn gated_flag(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::String(value) => {
            let value = value.trim();
            !value.is_empty()
                && !value.eq_ignore_ascii_case("false")
                && !value.eq_ignore_ascii_case("no")
        }
        Value::Number(value) => value.as_f64().is_some_and(|number| number != 0.0),
        Value::Null => false,
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// A licence value that names a real licence. Placeholders such as `unknown`
/// or `n/a` are not a declaration and must not override source metadata.
pub fn is_declared_license(license: &str) -> bool {
    let value = license.trim().to_ascii_lowercase();
    !value.is_empty()
        && !matches!(
            value.as_str(),
            "unknown" | "unspecified" | "noassertion" | "n/a" | "none" | "other"
        )
}

/// True when a path looks like licence or model-card evidence. Used for
/// advisory warnings on old locks that predate `RepoMetadata`.
pub fn is_documentation_path(path: &str) -> bool {
    if path
        .split(['/', '\\'])
        .any(|component| component.eq_ignore_ascii_case(".cache"))
    {
        return false;
    }
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_uppercase();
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lock {
    pub id: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub repo_type: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub revision_requested: String,
    #[serde(default)]
    pub downloaded_at: String,
    /// Canonical upstream page and, when the host supports it, a permalink to
    /// the exact revision. Older locks leave them empty and the index derives
    /// the same links from repo, repo_type and commit.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_revision_url: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub files: Vec<FileEntry>,
    #[serde(default)]
    pub selection: Option<Value>,
    /// Source facts captured during the download: declared licence, gated
    /// flag, source timestamps and the archived documentation files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_meta: Option<RepoMetadata>,
    /// Reserved for future torrent support: pieces and piece hashes. Current
    /// locks do not have them and remain valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piece_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pieces: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piece_protocol: Option<String>,
    /// Hex-encoded raw v1 info dictionary received with the metadata. Keeping
    /// the original bytes preserves the infohash even when peers use a
    /// non-canonical encoding or extra keys; locks without it fall back to the
    /// canonical encoding derived from the piece fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info_dict: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_sha256",
        serialize_with = "serialize_sha256"
    )]
    pub sha256: String,
}

fn deserialize_sha256<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn serialize_sha256<S>(value: &str, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    if value.trim().is_empty() {
        serializer.serialize_none()
    } else {
        serializer.serialize_str(value)
    }
}

impl Manifest {
    pub fn path(root: &Path) -> PathBuf {
        root.join("manifest.json")
    }

    pub fn load(root: &Path) -> Result<Self> {
        let path = Self::path(root);
        if !path.exists() {
            return Ok(Self::empty(root, "Arca"));
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let raw = raw.trim_start_matches('\u{feff}');
        serde_json::from_str(raw).with_context(|| format!("invalid manifest: {}", path.display()))
    }

    pub fn empty(root: &Path, name: &str) -> Self {
        let now = Local::now();
        let today = now.format("%Y-%m-%d").to_string();
        let defaults = Defaults {
            model: PatternSet {
                allow: vec!["*".to_string()],
                ignore: vec![
                    "*.bin".to_string(),
                    "*.pth".to_string(),
                    "*.onnx".to_string(),
                    "*.h5".to_string(),
                    "*.msgpack".to_string(),
                    "*.gguf".to_string(),
                    "*.tflite".to_string(),
                    "*.mlmodel".to_string(),
                ],
            },
            dataset: PatternSet {
                allow: vec![
                    "*.parquet".to_string(),
                    "*.json".to_string(),
                    "*.jsonl".to_string(),
                    "*.md".to_string(),
                    "*.txt".to_string(),
                    "*.yaml".to_string(),
                    "*.yml".to_string(),
                    "*.csv".to_string(),
                    "*.arrow".to_string(),
                    "*.tar".to_string(),
                    "*.gz".to_string(),
                    "*.zip".to_string(),
                ],
                ignore: Vec::new(),
            },
            git: PatternSet::default(),
        };
        Self {
            schema: MANIFEST_SCHEMA,
            archive: ArchiveMeta {
                name: name.to_string(),
                root: path_string(root),
                created: today.clone(),
                updated: today,
                default_tier: default_tier(),
                budget_gb: default_budget_gb(),
                description: "Archive managed by Arca.".to_string(),
            },
            defaults,
            items: Vec::new(),
        }
    }

    pub fn save(&mut self, root: &Path) -> Result<()> {
        self.schema = MANIFEST_SCHEMA;
        self.archive.updated = Local::now().format("%Y-%m-%d").to_string();
        if self.archive.root.trim().is_empty() {
            self.archive.root = path_string(root);
        }
        let data = serde_json::to_vec_pretty(self).context("serializing manifest.json")?;
        crate::control::write_atomic(&Self::path(root), &data)
    }

    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        if self.schema != MANIFEST_SCHEMA {
            errors.push(format!(
                "manifest schema {} not supported (expected {})",
                self.schema, MANIFEST_SCHEMA
            ));
        }
        if self.archive.budget_gb <= 0.0 {
            errors.push("budget_gb must be greater than zero".to_string());
        }
        let mut ids = std::collections::HashSet::new();
        for item in &self.items {
            if item.id.trim().is_empty() {
                errors.push("item without id".to_string());
                continue;
            }
            if !safe_id(&item.id) {
                errors.push(format!(
                    "item {}: id may only contain letters, numbers, dot, hyphen and underscore",
                    item.id
                ));
            }
            if !ids.insert(item.id.clone()) {
                errors.push(format!("duplicate item: {}", item.id));
            }
            if !matches!(item.kind.as_str(), "model" | "dataset" | "git" | "manual") {
                errors.push(format!(
                    "item {}: kind {} not supported",
                    item.id, item.kind
                ));
            }
            if item.kind != "manual" && item.repo.trim().is_empty() {
                errors.push(format!("item {}: missing repo", item.id));
            }
            if item.target.trim().is_empty() {
                errors.push(format!("item {}: missing target", item.id));
            } else if !safe_relative(Path::new(&item.target)) {
                errors.push(format!("item {}: unsafe target", item.id));
            }
            if item.size_gb < 0.0 {
                errors.push(format!("item {}: negative size_gb", item.id));
            }
        }
        errors
    }
}

/// Canonical upstream page for a repository and, when the host exposes it, a
/// permalink to the exact revision. Hugging Face repos arrive as `org/name`;
/// git entries usually arrive as HTTPS URLs. Local paths produce no link.
pub fn source_links(repo: &str, repo_type: &str, commit: &str) -> (String, String) {
    let repo = repo.trim();
    if repo_type.eq_ignore_ascii_case("ollama") || repo.starts_with("ollama://") {
        let repository = repo
            .trim_start_matches("ollama://")
            .trim_matches('/')
            .to_string();
        if repository.is_empty() {
            return (String::new(), String::new());
        }
        let commit = commit.trim();
        let is_digest = commit.starts_with("sha256:")
            || (commit.len() == 64 && commit.chars().all(|ch| ch.is_ascii_hexdigit()));
        let source = if commit.is_empty() || is_digest {
            format!("https://ollama.com/{repository}")
        } else {
            format!("https://ollama.com/{repository}:{commit}")
        };
        return (source.clone(), source);
    }
    if repo.is_empty()
        || repo.contains('\\')
        || repo.starts_with('.')
        || repo.starts_with('~')
        || repo.starts_with("file:")
        // Windows drive path such as D:/models/demo
        || (repo.len() > 2 && repo.as_bytes()[1] == b':')
        // Hugging Face ids are always namespace/name; a bare name is a local
        // folder that must not be turned into a fake upstream link.
        || !repo.contains('/')
    {
        return (String::new(), String::new());
    }
    let commit = commit.trim();
    let ssh = repo
        .strip_prefix("git@")
        .and_then(|rest| rest.split_once(':'));
    let url = if let Some((host, path)) = ssh {
        format!("https://{host}/{}", path.trim_end_matches(".git"))
    } else {
        repo.to_string()
    };
    if url.starts_with("http://") || url.starts_with("https://") {
        let mut base = url.trim_end_matches('/').to_string();
        if base.ends_with(".git") {
            base.truncate(base.len() - 4);
        }
        let revision = if commit.is_empty() {
            String::new()
        } else {
            let lower = base.to_ascii_lowercase();
            if lower.contains("gitlab.") {
                format!("{base}/-/commit/{commit}")
            } else if lower.contains("github.") || lower.contains("codeberg.") {
                format!("{base}/commit/{commit}")
            } else {
                String::new()
            }
        };
        return (base, revision);
    }
    if repo.starts_with('/') || repo_type.eq_ignore_ascii_case("git") {
        return (String::new(), String::new());
    }
    let prefix = if repo_type.eq_ignore_ascii_case("dataset") {
        "https://huggingface.co/datasets/"
    } else {
        "https://huggingface.co/"
    };
    let source = format!("{prefix}{}", repo.trim_end_matches('/'));
    let revision = if commit.is_empty() {
        String::new()
    } else {
        format!("{source}/tree/{commit}")
    };
    (source, revision)
}

impl Lock {
    pub fn load(root: &Path, id: &str) -> Result<Option<Self>> {
        if !safe_id(id) {
            bail!("invalid lock id: {id:?}");
        }
        let path = root
            .join("00_meta")
            .join("locks")
            .join(format!("{id}.json"));
        if !path.exists() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let raw = raw.trim_start_matches('\u{feff}');
        let lock = serde_json::from_str(raw)
            .with_context(|| format!("invalid lock: {}", path.display()))?;
        Ok(Some(lock))
    }

    pub fn load_all(root: &Path) -> Result<BTreeMap<String, Self>> {
        let dir = root.join("00_meta").join("locks");
        let mut out = BTreeMap::new();
        if !dir.exists() {
            return Ok(out);
        }
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .with_context(|| format!("cannot read {}", dir.display()))?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("json"))
            .collect();
        paths.sort();
        for path in paths {
            let raw = match std::fs::read_to_string(&path) {
                Ok(value) => value,
                Err(err) => {
                    eprintln!("warning: unreadable lock {}: {err}", path.display());
                    continue;
                }
            };
            let raw = raw.trim_start_matches('\u{feff}');
            match serde_json::from_str::<Self>(raw) {
                Ok(lock) => {
                    let stem = path.file_stem().and_then(|value| value.to_str());
                    if !safe_id(&lock.id) || stem != Some(lock.id.as_str()) {
                        eprintln!(
                            "warning: unsafe lock id {:?} in {}",
                            lock.id,
                            path.display()
                        );
                        continue;
                    }
                    out.insert(lock.id.clone(), lock);
                }
                Err(err) => eprintln!("warning: invalid lock {}: {err}", path.display()),
            }
        }
        Ok(out)
    }

    pub fn source_bytes(&self) -> u64 {
        if self.total_bytes > 0 {
            self.total_bytes
        } else {
            self.files.iter().map(|file| file.size).sum()
        }
    }

    /// Writes checksums and selections, then the lock as the last step: a lock
    /// present means the files have already been downloaded and verified.
    pub fn write(&mut self, root: &Path) -> Result<()> {
        if !safe_id(&self.id) {
            anyhow::bail!("invalid lock id: {:?}", self.id);
        }
        if self.downloaded_at.trim().is_empty() {
            self.downloaded_at = now_iso();
        }
        if self.total_bytes == 0 {
            self.total_bytes = self.files.iter().map(|file| file.size).sum();
        }
        if self.source_url.is_empty() || self.source_revision_url.is_empty() {
            let (source_url, source_revision_url) =
                source_links(&self.repo, &self.repo_type, &self.commit);
            if self.source_url.is_empty() {
                self.source_url = source_url;
            }
            if self.source_revision_url.is_empty() {
                self.source_revision_url = source_revision_url;
            }
        }
        let meta = root.join("00_meta");
        for dir in ["locks", "checksums", "selections", "logs"] {
            std::fs::create_dir_all(meta.join(dir))
                .with_context(|| format!("cannot create {}", meta.join(dir).display()))?;
        }

        let checksums: Vec<String> = self
            .files
            .iter()
            .filter(|file| !file.sha256.trim().is_empty())
            .map(|file| format!("{}  {}", file.sha256.trim().to_lowercase(), file.path))
            .collect();
        if !checksums.is_empty() {
            let mut body = checksums.join("\n");
            body.push('\n');
            crate::control::write_atomic(
                &meta.join("checksums").join(format!("{}.sha256", self.id)),
                body.as_bytes(),
            )?;
        }
        if self.selection.is_some() {
            let mut body = self
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            body.push('\n');
            crate::control::write_atomic(
                &meta.join("selections").join(format!("{}.txt", self.id)),
                body.as_bytes(),
            )?;
        }

        let mut provenance = serde_json::json!({
            "ts": self.downloaded_at,
            "id": self.id,
            "repo": self.repo,
            "repo_type": self.repo_type,
            "commit": self.commit,
            "source_url": self.source_url,
            "source_revision_url": self.source_revision_url,
            "target": self.target,
            "total_bytes": self.total_bytes,
            "files": self.files.len(),
        });
        if let Some(meta) = &self.repo_meta {
            if let Some(object) = provenance.as_object_mut() {
                object.insert("license".to_string(), serde_json::json!(meta.license));
                object.insert(
                    "license_source".to_string(),
                    serde_json::json!(meta.license_source),
                );
                object.insert("gated".to_string(), meta.gated.clone());
                object.insert(
                    "documentation".to_string(),
                    serde_json::json!(meta.documentation),
                );
            }
        }
        let mut line = serde_json::to_string(&provenance).context("serializing provenance")?;
        line.push('\n');
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(meta.join("provenance.jsonl"))
            .context("opening provenance.jsonl")?;
        file.write_all(line.as_bytes())
            .context("writing provenance.jsonl")?;

        // The lock is the last step: if present, the files are already verified.
        let data = serde_json::to_vec_pretty(self).context("serializing lock")?;
        crate::control::write_atomic(&meta.join("locks").join(format!("{}.json", self.id)), &data)?;
        Ok(())
    }

    pub fn write_lock_only(&self, root: &Path) -> Result<()> {
        if !safe_id(&self.id) {
            anyhow::bail!("invalid lock id: {:?}", self.id);
        }
        let data = serde_json::to_vec_pretty(self).context("serializing lock")?;
        crate::control::write_atomic(
            &root
                .join("00_meta")
                .join("locks")
                .join(format!("{}.json", self.id)),
            &data,
        )
    }
}

pub fn now_iso() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub fn safe_id(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        && value != "."
        && value != ".."
        && !value.ends_with('.')
        && !windows_reserved_name(value)
}

/// Windows device names (and their `name.ext` forms) are aliases for devices
/// even inside a directory. They must never reach a filesystem write.
fn windows_reserved_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or("");
    let stem = stem.trim_end_matches([' ', '.']).to_ascii_lowercase();
    if matches!(
        stem.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" | "clock$"
    ) {
        return true;
    }
    if let Some(digit) = stem
        .strip_prefix("com")
        .or_else(|| stem.strip_prefix("lpt"))
    {
        // Windows also treats the superscript digits as device digits.
        if matches!(
            digit,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        ) {
            return true;
        }
    }
    false
}

fn safe_path_component(component: &str) -> bool {
    if component == ".." {
        return false;
    }
    if component
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    // Win32 drops trailing dots and spaces, so "a." and "a " alias "a".
    if component.ends_with('.') || component.ends_with(' ') {
        return false;
    }
    !windows_reserved_name(component)
}

pub fn safe_relative(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return false;
    }
    let raw = path.to_string_lossy();
    // Validate both separators on every platform: a manifest written on Linux
    // must not contain a Windows drive, UNC path, alternate data stream or
    // device name that would change meaning when the archive is opened on
    // Windows.
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') {
        return false;
    }
    let mut chars = normalized.chars();
    if let (Some(first), Some(':')) = (chars.next(), chars.next()) {
        if first.is_ascii_alphabetic() {
            return false;
        }
    }
    let mut any = false;
    for component in normalized.split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        if !safe_path_component(component) {
            return false;
        }
        any = true;
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-archive-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn parses_null_sha_without_failing() {
        let raw = r#"{
            "id": "x",
            "repo": "a/b",
            "repo_type": "model",
            "commit": "abc",
            "target": "01_modelli/x",
            "total_bytes": 3,
            "files": [{"path": "README.md", "size": 3, "sha256": null}]
        }"#;
        let lock: Lock = serde_json::from_str(raw).unwrap();
        assert_eq!(lock.files[0].sha256, "");
        assert_eq!(lock.source_bytes(), 3);
    }

    #[test]
    fn derives_source_links_for_hugging_face_and_git() {
        assert_eq!(
            source_links("meta-llama/Llama-3", "model", "abc123"),
            (
                "https://huggingface.co/meta-llama/Llama-3".to_string(),
                "https://huggingface.co/meta-llama/Llama-3/tree/abc123".to_string()
            )
        );
        assert_eq!(
            source_links("allenai/ai2_arc", "dataset", "abc123"),
            (
                "https://huggingface.co/datasets/allenai/ai2_arc".to_string(),
                "https://huggingface.co/datasets/allenai/ai2_arc/tree/abc123".to_string()
            )
        );
        assert_eq!(
            source_links("https://github.com/ggml-org/llama.cpp.git", "git", "abc123"),
            (
                "https://github.com/ggml-org/llama.cpp".to_string(),
                "https://github.com/ggml-org/llama.cpp/commit/abc123".to_string()
            )
        );
        assert_eq!(
            source_links("git@gitlab.com:group/app.git", "git", "abc123"),
            (
                "https://gitlab.com/group/app".to_string(),
                "https://gitlab.com/group/app/-/commit/abc123".to_string()
            )
        );
        assert_eq!(
            source_links("", "model", "abc"),
            (String::new(), String::new())
        );
        assert_eq!(
            source_links(r"C:\models\demo", "model", "abc"),
            (String::new(), String::new())
        );
        assert_eq!(
            source_links("D:/models/demo", "model", "abc"),
            (String::new(), String::new())
        );
        assert_eq!(
            source_links("demo", "model", "abc"),
            (String::new(), String::new())
        );
        assert_eq!(
            source_links("~/models/demo", "model", "abc"),
            (String::new(), String::new())
        );
        assert_eq!(
            source_links("ollama://library/qwen3", "ollama", "7b"),
            (
                "https://ollama.com/library/qwen3:7b".to_string(),
                "https://ollama.com/library/qwen3:7b".to_string()
            )
        );
        assert_eq!(
            source_links(
                "ollama://library/qwen3",
                "ollama",
                &format!("sha256:{}", "a".repeat(64))
            ),
            (
                "https://ollama.com/library/qwen3".to_string(),
                "https://ollama.com/library/qwen3".to_string()
            )
        );
        assert_eq!(
            source_links("relative/path", "git", "abc"),
            (String::new(), String::new())
        );
    }

    #[test]
    fn old_locks_without_repository_metadata_still_parse() {
        let raw = r#"{
            "id": "x",
            "repo": "a/b",
            "repo_type": "model",
            "commit": "abc",
            "target": "01_modelli/x",
            "total_bytes": 3,
            "files": [{"path": "model.safetensors", "size": 3, "sha256": "ABC"}]
        }"#;
        let lock: Lock = serde_json::from_str(raw).unwrap();
        assert!(lock.repo_meta.is_none());
    }

    #[test]
    fn repository_metadata_roundtrips_in_the_lock() {
        let root = temp_root("lock-meta");
        let mut lock = Lock {
            id: "demo".to_string(),
            repo: "demo/repo".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/demo".to_string(),
            total_bytes: 3,
            files: vec![FileEntry {
                path: "README.md".to_string(),
                size: 3,
                sha256: "ABC".to_string(),
            }],
            selection: None,
            repo_meta: Some(RepoMetadata {
                license: "apache-2.0".to_string(),
                license_source: "huggingface-card".to_string(),
                gated: serde_json::json!("auto"),
                last_modified: "2026-01-02T03:04:05Z".to_string(),
                used_storage: 42,
                documentation: vec!["README.md".to_string()],
                bundle: None,
            }),
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        };
        lock.write(&root).unwrap();
        let loaded = Lock::load(&root, "demo").unwrap().unwrap();
        let meta = loaded.repo_meta.expect("repository metadata");
        assert_eq!(meta.license, "apache-2.0");
        assert_eq!(meta.license_source, "huggingface-card");
        assert_eq!(meta.gated, serde_json::json!("auto"));
        assert_eq!(meta.used_storage, 42);
        assert_eq!(meta.documentation, vec!["README.md"]);
        assert_eq!(loaded.source_url, "https://huggingface.co/demo/repo");
        assert_eq!(
            loaded.source_revision_url,
            "https://huggingface.co/demo/repo/tree/abc123"
        );
        let provenance = std::fs::read_to_string(root.join("00_meta/provenance.jsonl")).unwrap();
        assert!(provenance.contains("\"license\":\"apache-2.0\""));
        assert!(provenance.contains("\"license_source\":\"huggingface-card\""));
        assert!(provenance.contains("\"source_url\":\"https://huggingface.co/demo/repo\""));
        assert!(provenance
            .contains("\"source_revision_url\":\"https://huggingface.co/demo/repo/tree/abc123\""));
    }

    #[test]
    fn ollama_bundle_metadata_roundtrips_in_the_lock() {
        let root = temp_root("lock-bundle");
        let mut lock = Lock {
            id: "demo".to_string(),
            repo: "ollama://library/demo".to_string(),
            repo_type: "ollama".to_string(),
            commit: format!("sha256:{}", "c".repeat(64)),
            revision_requested: "7b".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: "https://ollama.com/library/demo:7b".to_string(),
            source_revision_url: String::new(),
            target: "01_modelli/demo".to_string(),
            total_bytes: 10,
            files: vec![
                FileEntry {
                    path: "config.json".to_string(),
                    size: 2,
                    sha256: "A".repeat(64),
                },
                FileEntry {
                    path: "manifest.json".to_string(),
                    size: 3,
                    sha256: "B".repeat(64),
                },
                FileEntry {
                    path: "model.gguf".to_string(),
                    size: 5,
                    sha256: "D".repeat(64),
                },
            ],
            selection: None,
            repo_meta: Some(RepoMetadata {
                license: "apache-2.0".to_string(),
                license_source: "repository".to_string(),
                bundle: Some(BundleMetadata {
                    format: "gguf".to_string(),
                    family: "demo".to_string(),
                    parameters: "7B".to_string(),
                    quantization: "Q4_K_M".to_string(),
                    context_length: Some(32768),
                    manifest_digest: format!("sha256:{}", "c".repeat(64)),
                    media_type: "application/vnd.docker.distribution.manifest.v2+json".to_string(),
                    platform: "linux/amd64".to_string(),
                    layers: vec![BundleLayer {
                        path: "model.gguf".to_string(),
                        role: "weights".to_string(),
                        media_type: "application/vnd.ollama.image.model".to_string(),
                        digest: format!("sha256:{}", "d".repeat(64)),
                        size: 5,
                    }],
                }),
                ..RepoMetadata::default()
            }),
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        };
        lock.write(&root).unwrap();
        let loaded = Lock::load(&root, "demo").unwrap().unwrap();
        let bundle = loaded
            .repo_meta
            .as_ref()
            .and_then(|meta| meta.bundle.as_ref())
            .expect("bundle metadata");
        assert_eq!(bundle.format, "gguf");
        assert_eq!(bundle.quantization, "Q4_K_M");
        assert_eq!(bundle.context_length, Some(32768));
        assert_eq!(bundle.platform, "linux/amd64");
        assert_eq!(bundle.layers[0].role, "weights");
    }

    #[test]
    fn writes_lock_and_checksums() {
        let root = temp_root("lock");
        let mut lock = Lock {
            id: "demo".to_string(),
            repo: "demo/repo".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/demo".to_string(),
            total_bytes: 3,
            files: vec![FileEntry {
                path: "README.md".to_string(),
                size: 3,
                sha256: "ABC".to_string(),
            }],
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        };
        lock.write(&root).unwrap();
        let loaded = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(loaded.files[0].sha256, "ABC");
        let checksums =
            std::fs::read_to_string(root.join("00_meta/checksums/demo.sha256")).unwrap();
        assert!(checksums.contains("abc  README.md"));
    }

    #[test]
    fn rejects_unsafe_targets() {
        assert!(safe_relative(Path::new("01_modelli/x")));
        assert!(!safe_relative(Path::new("../x")));
        assert!(!safe_relative(Path::new("C:/x")));
        assert!(!safe_relative(Path::new(r"C:\x")));
        assert!(!safe_relative(Path::new(r"\\server\share")));
        assert!(!safe_relative(Path::new(r"..\x")));
        assert!(!safe_relative(Path::new("")));
    }

    #[test]
    fn path_guards_reject_windows_aliases() {
        for path in [
            "a:b",
            "file.txt:stream",
            "a/../b",
            "CON",
            "con.txt",
            "AUX",
            "NUL.log",
            "COM1",
            "com9.bin",
            "LPT1",
            "COM¹",
            "lpt².txt",
            "trailing.",
            "trailing ",
            "a/trailing ",
            "control\x01name",
            "a|b",
            "a?b",
            "a*b",
            "a<b",
            "a>b",
            "a\"b",
            r"\\server\share",
        ] {
            assert!(!safe_relative(Path::new(path)), "expected unsafe: {path:?}");
        }
        for path in [
            "01_modelli/x",
            "a/b",
            ".hidden",
            "name with spaces",
            "unicode-è",
            "./a",
            "a/",
        ] {
            assert!(safe_relative(Path::new(path)), "expected safe: {path:?}");
        }
        for id in ["CON", "con.txt", "COM1", "lpt9", "demo.", "demo.."] {
            assert!(!safe_id(id), "expected unsafe id: {id:?}");
        }
        for id in ["demo", "a.b-c_d", "com0", "lpt10"] {
            assert!(safe_id(id), "expected safe id: {id:?}");
        }
    }

    #[test]
    fn missing_tier_defaults_to_core() {
        let item: ManifestItem = serde_json::from_value(serde_json::json!({
            "id": "demo",
            "kind": "model",
            "repo": "demo/model",
            "target": "demo"
        }))
        .unwrap();
        assert_eq!(item.tier, "core");
    }

    #[test]
    fn empty_manifest_roundtrip() {
        let root = temp_root("manifest");
        let mut manifest = Manifest::empty(&root, "Test");
        assert!(manifest.validate().is_empty());
        manifest.save(&root).unwrap();
        let loaded = Manifest::load(&root).unwrap();
        assert_eq!(loaded.items.len(), 0);
        assert_eq!(loaded.archive.budget_gb, DEFAULT_BUDGET_GB);
    }
}
