//! Runner-side pull client for complete Ollama bundles.
//!
//! The client talks to the public, read-only Arca API, verifies every blob,
//! and writes the exact manifest last into a local Ollama store. It never
//! mounts the archive and never writes to the Arca server.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const OLLAMA_REGISTRY: &str = "registry.ollama.ai";
const MANIFEST_LIMIT: u64 = 32 * 1024 * 1024;
const BLOB_CHUNK: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct PullOptions {
    /// Item id, or `arca://<item>[:<tag>]`.
    pub source: String,
    /// Arca base URL, for example `http://192.168.1.10:8080`.
    pub server: String,
    /// Ollama models directory. Defaults to `OLLAMA_MODELS` or
    /// `~/.ollama/models`.
    pub models_dir: Option<PathBuf>,
    /// Store name with an optional namespace. Defaults to `arca/<item>`.
    pub name: Option<String>,
    /// Store tag. Defaults to the source tag, the item revision, then `latest`.
    pub tag: Option<String>,
    /// Public runner token.
    pub token: Option<String>,
    /// Re-hash existing blobs instead of trusting their size.
    pub verify: bool,
    /// Show the plan without writing anything.
    pub dry_run: bool,
    /// Trust policy loaded from the runner configuration; `None` keeps the
    /// legacy local_only behavior for unsigned pulls.
    pub trust_policy: Option<crate::trust::TrustPolicy>,
    /// State directory checked for persistent quarantine records and audit.
    pub trust_state_dir: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct PullReport {
    pub item: String,
    pub revision: String,
    pub store: String,
    pub model: String,
    pub tag: String,
    pub manifest: String,
    pub manifest_action: String,
    pub dry_run: bool,
    pub blobs: Vec<BlobReport>,
    pub bytes_downloaded: u64,
    pub run: String,
    pub trust_state: String,
    pub trust_reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher_key_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct BlobReport {
    pub digest: String,
    pub size: u64,
    pub action: String,
    pub path: String,
}

#[derive(Debug, Deserialize)]
struct RemoteItem {
    #[serde(default)]
    id: String,
    #[serde(default)]
    repo: String,
    #[serde(default)]
    repo_type: String,
    #[serde(default)]
    revision: String,
    #[serde(default)]
    revision_requested: String,
    #[serde(default)]
    complete: bool,
    #[serde(default)]
    files: Vec<RemoteFile>,
    #[serde(default)]
    trust: Option<RemoteTrust>,
}

#[derive(Debug, Deserialize)]
struct RemoteTrust {
    #[serde(default)]
    sidecar: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, Clone)]
struct RemoteFile {
    path: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    sha256: String,
}

#[derive(Debug, Deserialize)]
struct ImageManifest {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    #[serde(rename = "mediaType", default)]
    media_type: String,
    config: Descriptor,
    #[serde(default)]
    layers: Vec<Descriptor>,
}

#[derive(Debug, Deserialize, Clone)]
struct Descriptor {
    #[serde(rename = "mediaType", default)]
    media_type: String,
    digest: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug)]
struct BlobPlan {
    digest: String,
    size: u64,
    source_path: String,
}

#[derive(Debug, Clone, Copy)]
struct BlobDownload {
    /// Bytes transferred in this run, excluding the reused partial prefix.
    bytes: u64,
    /// The successful attempt continued an existing partial file.
    resumed: bool,
}

/// Pull the current release of an Ollama item into a local Ollama store.
pub async fn pull(options: &PullOptions) -> Result<PullReport> {
    let (item_id, source_tag) = parse_source(&options.source)?;
    let server = normalize_server(&options.server)?;
    let token = options
        .token
        .clone()
        .or_else(|| std::env::var("ARCA_TOKEN").ok())
        .filter(|value| !value.is_empty());
    let client = reqwest::Client::builder()
        .user_agent(concat!("arcad-runner/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building the HTTP client")?;

    let item: RemoteItem = get_json(
        &client,
        endpoint(&server, &["api", "items", &item_id])?,
        token.as_deref(),
    )
    .await
    .with_context(|| format!("reading item {item_id} from {server}"))?;
    if !item.id.is_empty() && item.id != item_id {
        bail!(
            "server returned item {} for requested item {item_id}",
            item.id
        );
    }
    if !item.complete {
        bail!("item {item_id} is not complete: Arca serves only items with a verified lock");
    }
    if !item.repo_type.eq_ignore_ascii_case("ollama") && !item.repo.starts_with("ollama://") {
        bail!("item {item_id} is not an Ollama bundle (repo_type is not ollama)");
    }

    let trust_policy = options
        .trust_policy
        .clone()
        .unwrap_or_else(crate::trust::TrustPolicy::local_only);
    let blocked = match &options.trust_state_dir {
        Some(state_dir) => crate::trust::TrustStore::load(state_dir)?
            .get(&item_id)
            .cloned(),
        None => None,
    };
    let remote_files: Vec<crate::archive::FileEntry> = item
        .files
        .iter()
        .map(|file| crate::archive::FileEntry {
            path: file.path.clone(),
            size: file.size,
            sha256: file.sha256.clone(),
        })
        .collect();
    let synthetic_lock = crate::archive::Lock {
        id: item_id.clone(),
        repo: item.repo.clone(),
        repo_type: item.repo_type.clone(),
        commit: item.revision.clone(),
        revision_requested: item.revision_requested.clone(),
        downloaded_at: item.revision.clone(),
        source_url: String::new(),
        source_revision_url: String::new(),
        target: String::new(),
        total_bytes: remote_files.iter().map(|file| file.size).sum(),
        files: remote_files,
        selection: None,
        repo_meta: None,
        piece_size: None,
        pieces: None,
        piece_protocol: None,
        info_dict: None,
    };
    let trust_outcome = trust_policy.evaluate_remote(
        &item_id,
        &synthetic_lock,
        item.trust.as_ref().and_then(|trust| trust.sidecar.as_ref()),
        None,
        crate::trust::TrustScope::Runner,
        blocked.as_ref(),
    );
    if !trust_outcome.allowed {
        if let Some(state_dir) = &options.trust_state_dir {
            let _ = crate::trust::record_denial(state_dir, &trust_outcome, "runner_denied");
        }
        return Err(crate::trust::TrustDenied {
            outcome: trust_outcome,
        }
        .into());
    }

    let tag = options
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or(source_tag)
        .or_else(|| {
            let revision = item.revision_requested.trim();
            (!revision.is_empty()).then(|| revision.to_string())
        })
        .unwrap_or_else(|| "latest".to_string());
    let name = options
        .name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| item_id.clone());
    let (namespace, model, tag) = store_identity(&name, &tag)?;

    let models_dir = match &options.models_dir {
        Some(path) => path.clone(),
        None => default_models_dir().context(
            "cannot determine the Ollama models directory: pass --models-dir or set OLLAMA_MODELS",
        )?,
    };

    let manifest_file = item
        .files
        .iter()
        .find(|file| file.path == "manifest.json")
        .context("item has no manifest.json; it is not a complete Ollama bundle")?;
    let manifest_bytes = download_bytes(
        &client,
        endpoint(&server, &["files", &item_id, "manifest.json"])?,
        manifest_file.size,
        &manifest_file.sha256,
        token.as_deref(),
        MANIFEST_LIMIT,
    )
    .await
    .context("downloading manifest.json")?;
    let manifest_sha = hex_sha256(&manifest_bytes);
    if !manifest_file.sha256.is_empty()
        && normalize_sha256(&manifest_file.sha256).as_deref() != Some(manifest_sha.as_str())
    {
        bail!("manifest.json changed while downloading");
    }
    if let Some(expected) = normalize_sha256(&item.revision) {
        if expected != manifest_sha {
            bail!(
                "manifest digest mismatch: item revision is {expected}, downloaded manifest hashes to {manifest_sha}"
            );
        }
    }
    let manifest: ImageManifest =
        serde_json::from_slice(&manifest_bytes).context("parsing the Ollama manifest")?;
    if manifest.schema_version != 2 {
        bail!(
            "unsupported Ollama manifest schema {}: expected 2",
            manifest.schema_version
        );
    }
    if !manifest.media_type.is_empty()
        && !manifest.media_type.contains("manifest.v2")
        && !manifest.media_type.contains("image.manifest")
    {
        bail!(
            "unsupported Ollama manifest media type {}",
            manifest.media_type
        );
    }

    let plans = plan_blobs(&item.files, &manifest)?;
    let manifest_path = models_dir
        .join("manifests")
        .join(OLLAMA_REGISTRY)
        .join(&namespace)
        .join(&model)
        .join(&tag);
    let store = models_dir.display().to_string();
    let display_name = format!("{namespace}/{model}");

    let mut reports = Vec::with_capacity(plans.len());
    let mut bytes_downloaded = 0u64;
    for plan in &plans {
        let target = blob_path(&models_dir, &plan.digest);
        let existing = tokio::fs::metadata(&target).await.ok();
        let action = match existing {
            Some(meta) if meta.is_file() && meta.len() == plan.size => {
                if options.verify && hash_file(&target).await? != plan.digest {
                    "download"
                } else {
                    "reused"
                }
            }
            Some(_) => "download",
            None => "download",
        };
        if options.dry_run {
            reports.push(BlobReport {
                digest: plan.digest.clone(),
                size: plan.size,
                action: if action == "reused" {
                    "reused"
                } else {
                    "planned"
                }
                .to_string(),
                path: target.display().to_string(),
            });
            continue;
        }
        if action == "reused" {
            reports.push(BlobReport {
                digest: plan.digest.clone(),
                size: plan.size,
                action: "reused".to_string(),
                path: target.display().to_string(),
            });
            continue;
        }
        if target.exists() {
            tokio::fs::remove_file(&target)
                .await
                .with_context(|| format!("removing invalid blob {}", target.display()))?;
        }
        let source = endpoint(&server, &["files", &item_id, &plan.source_path])?;
        let download = download_blob(
            &client,
            source,
            &target,
            plan.size,
            &plan.digest,
            token.as_deref(),
        )
        .await
        .with_context(|| format!("downloading {}", plan.source_path))?;
        bytes_downloaded = bytes_downloaded.saturating_add(download.bytes);
        reports.push(BlobReport {
            digest: plan.digest.clone(),
            size: plan.size,
            action: if download.resumed {
                "resumed"
            } else {
                "downloaded"
            }
            .to_string(),
            path: target.display().to_string(),
        });
    }

    let manifest_action = if options.dry_run {
        if tokio::fs::metadata(&manifest_path).await.is_ok() {
            "reused"
        } else {
            "planned"
        }
    } else {
        let reused = tokio::fs::read(&manifest_path)
            .await
            .map(|existing| existing == manifest_bytes)
            .unwrap_or(false);
        write_manifest(&manifest_path, &manifest_bytes).await?;
        if reused {
            "reused"
        } else {
            "written"
        }
    };

    Ok(PullReport {
        item: item_id,
        revision: item.revision,
        store,
        model: display_name,
        tag: tag.clone(),
        manifest: manifest_path.display().to_string(),
        manifest_action: manifest_action.to_string(),
        dry_run: options.dry_run,
        blobs: reports,
        bytes_downloaded,
        run: format!("ollama run {namespace}/{model}:{tag}"),
        trust_state: if trust_outcome.verified {
            "verified".to_string()
        } else {
            trust_outcome.reason.as_str().to_string()
        },
        trust_reason: trust_outcome.reason.as_str().to_string(),
        publisher_key_id: trust_outcome.key_id,
    })
}

pub fn print_report(report: &PullReport) {
    if report.dry_run {
        println!("Dry run: no files written.");
    }
    println!(
        "Item {} (release {})",
        report.item,
        if report.revision.is_empty() {
            "unknown"
        } else {
            report.revision.as_str()
        }
    );
    println!("Store: {}", report.store);
    for blob in &report.blobs {
        println!(
            "  {:<10} {:>10}  {}",
            blob.action,
            crate::index::human_bytes(blob.size),
            blob.digest
        );
    }
    println!(
        "  {:<10} {:>10}  {}",
        report.manifest_action, "", report.manifest
    );
    if report.bytes_downloaded > 0 {
        println!(
            "Downloaded {}.",
            crate::index::human_bytes(report.bytes_downloaded)
        );
    }
    println!(
        "Trust: {} (key {})",
        report.trust_state,
        report.publisher_key_id.as_deref().unwrap_or("none")
    );
    println!("Run: {}", report.run);
}

/// Parse a source into the item id and an optional local tag.
pub fn parse_source(source: &str) -> Result<(String, Option<String>)> {
    let raw = source.trim();
    if raw.is_empty() {
        bail!("source is empty: use <item> or arca://<item>[:<tag>]");
    }
    let raw = raw.strip_prefix("arca://").unwrap_or(raw);
    if raw.contains("://") {
        bail!("source must be an item id or arca://<item>[:<tag>], not a URL");
    }
    let raw = raw.trim_matches('/');
    if raw.is_empty() {
        bail!("source has no item id");
    }
    let (item, tag) = match raw.rsplit_once(':') {
        Some((item, tag)) if !item.is_empty() && !tag.is_empty() => {
            (item.to_string(), Some(tag.to_string()))
        }
        _ => (raw.to_string(), None),
    };
    if item.contains('/') {
        bail!("item id must not contain '/': {item}");
    }
    Ok((item, tag))
}

/// Validate a namespace/model/tag triple and return it in store form.
pub fn store_identity(name: &str, tag: &str) -> Result<(String, String, String)> {
    let name = name.trim().trim_matches('/');
    if name.is_empty() {
        bail!("store name is empty");
    }
    let (namespace, model) = match name.rsplit_once('/') {
        Some((namespace, model)) => (namespace, model),
        None => ("arca", name),
    };
    if namespace.contains('/') {
        bail!("store name may contain at most one '/': {name}");
    }
    for (label, value) in [("namespace", namespace), ("model", model), ("tag", tag)] {
        validate_segment(label, value)?;
    }
    Ok((
        namespace.to_ascii_lowercase(),
        model.to_ascii_lowercase(),
        tag.to_ascii_lowercase(),
    ))
}

fn validate_segment(label: &str, value: &str) -> Result<()> {
    let value = value.trim();
    if value.is_empty() {
        bail!("{label} is empty");
    }
    if value.len() > 128 {
        bail!("{label} is longer than 128 characters");
    }
    if !value
        .chars()
        .next()
        .map(|ch| ch.is_ascii_alphanumeric())
        .unwrap_or(false)
    {
        bail!("{label} must start with an ASCII letter or digit: {value}");
    }
    if !value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        bail!("{label} may contain only ASCII letters, digits, '.', '_' and '-': {value}");
    }
    Ok(())
}

/// Resolve the default Ollama models directory.
pub fn default_models_dir() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("OLLAMA_MODELS") {
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|home| PathBuf::from(home).join(".ollama").join("models"))
}

pub fn blob_path(models_dir: &Path, digest: &str) -> PathBuf {
    models_dir.join("blobs").join(format!("sha256-{digest}"))
}

fn plan_blobs(files: &[RemoteFile], manifest: &ImageManifest) -> Result<Vec<BlobPlan>> {
    let by_digest: BTreeMap<String, &RemoteFile> = files
        .iter()
        .filter_map(|file| normalize_sha256(&file.sha256).map(|digest| (digest, file)))
        .collect();
    let descriptors = std::iter::once(&manifest.config).chain(manifest.layers.iter());
    let mut plans = Vec::new();
    for descriptor in descriptors {
        let digest = normalize_sha256(&descriptor.digest)
            .with_context(|| format!("invalid manifest digest {}", descriptor.digest))?;
        let file = by_digest.get(&digest).with_context(|| {
            format!("item is incomplete: manifest blob {digest} is missing from the lock")
        })?;
        if file.size != descriptor.size {
            bail!(
                "manifest blob {digest} is {} bytes, lock says {}",
                descriptor.size,
                file.size
            );
        }
        if !descriptor.media_type.is_empty()
            && !descriptor.media_type.starts_with("application/vnd.")
        {
            bail!(
                "manifest blob {digest} has unsupported media type {}",
                descriptor.media_type
            );
        }
        plans.push(BlobPlan {
            digest,
            size: descriptor.size,
            source_path: file.path.clone(),
        });
    }
    Ok(plans)
}

async fn download_blob(
    client: &reqwest::Client,
    url: reqwest::Url,
    target: &Path,
    size: u64,
    digest: &str,
    token: Option<&str>,
) -> Result<BlobDownload> {
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let part = part_path(target);
    let mut resume = match tokio::fs::metadata(&part).await {
        Ok(meta) if meta.is_file() && meta.len() <= size => meta.len(),
        Ok(meta) if meta.is_file() => {
            tokio::fs::remove_file(&part)
                .await
                .with_context(|| format!("discarding oversized {}", part.display()))?;
            0
        }
        Ok(_) => {
            tokio::fs::remove_file(&part)
                .await
                .with_context(|| format!("discarding {}", part.display()))?;
            0
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(err) => {
            return Err(err).with_context(|| format!("reading {}", part.display()));
        }
    };

    if resume == size {
        if hash_file(&part).await? == digest {
            commit_part(&part, target).await?;
            return Ok(BlobDownload {
                bytes: 0,
                resumed: true,
            });
        }
        let _ = tokio::fs::remove_file(&part).await;
        resume = 0;
    }

    let mut fetched = 0u64;
    let mut retried = false;
    loop {
        let had_prefix = resume > 0;
        let mut response =
            get_response_from(client, url.clone(), token, had_prefix.then_some(resume)).await?;
        let status = response.status();
        let continued = had_prefix && status == reqwest::StatusCode::PARTIAL_CONTENT;
        let (mut hasher, mut written, mut file) = if continued {
            check_content_range(&response, resume, size)?;
            let hasher = hash_prefix(&part).await?;
            let file = tokio::fs::OpenOptions::new()
                .append(true)
                .open(&part)
                .await
                .with_context(|| format!("opening {}", part.display()))?;
            (hasher, resume, file)
        } else {
            if status == reqwest::StatusCode::PARTIAL_CONTENT {
                bail!("server returned 206 for a request without a Range header");
            }
            if had_prefix {
                tracing::info!(
                    path = %part.display(),
                    "server ignored the Range request; restarting the blob"
                );
            }
            let file = tokio::fs::File::create(&part)
                .await
                .with_context(|| format!("creating {}", part.display()))?;
            (Sha256::new(), 0u64, file)
        };
        if let Some(length) = response.content_length() {
            let expected = size.saturating_sub(written);
            if length != expected {
                drop(file);
                bail!("server announced {length} bytes, expected {expected}");
            }
        }
        while let Some(chunk) = response.chunk().await? {
            fetched = fetched.saturating_add(chunk.len() as u64);
            written = written.saturating_add(chunk.len() as u64);
            if written > size {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                bail!("server sent more than the expected {size} bytes");
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        let actual = hex_bytes(hasher.finalize().as_slice());
        if written == size && actual == digest {
            commit_part(&part, target).await?;
            return Ok(BlobDownload {
                bytes: fetched,
                resumed: continued,
            });
        }
        let _ = tokio::fs::remove_file(&part).await;
        if had_prefix && !retried {
            retried = true;
            resume = 0;
            tracing::warn!(
                path = %part.display(),
                "the resumed blob failed verification; restarting from zero"
            );
            continue;
        }
        bail!("blob verification failed: expected {digest} ({size} bytes), got {actual} ({written} bytes)");
    }
}

fn part_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

async fn hash_prefix(path: &Path) -> Result<Sha256> {
    let mut file = tokio::fs::File::open(path)
        .await
        .with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; BLOB_CHUNK];
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher)
}

async fn commit_part(part: &Path, target: &Path) -> Result<()> {
    if target.exists() {
        tokio::fs::remove_file(target)
            .await
            .with_context(|| format!("replacing {}", target.display()))?;
    }
    tokio::fs::rename(part, target)
        .await
        .with_context(|| format!("writing {}", target.display()))
}

fn check_content_range(response: &reqwest::Response, start: u64, size: u64) -> Result<()> {
    let Some(value) = response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
    else {
        bail!("server returned 206 without a Content-Range header");
    };
    let rest = value
        .strip_prefix("bytes ")
        .with_context(|| format!("unsupported Content-Range {value}"))?;
    let (range, total) = rest
        .split_once('/')
        .with_context(|| format!("unsupported Content-Range {value}"))?;
    let (first, last) = range
        .split_once('-')
        .with_context(|| format!("unsupported Content-Range {value}"))?;
    let first: u64 = first
        .parse()
        .with_context(|| format!("unsupported Content-Range {value}"))?;
    let last: u64 = last
        .parse()
        .with_context(|| format!("unsupported Content-Range {value}"))?;
    let total: u64 = if total == "*" {
        size
    } else {
        total
            .parse()
            .with_context(|| format!("unsupported Content-Range {value}"))?
    };
    if first != start || last.checked_add(1) != Some(size) || total != size {
        bail!(
            "server resumed at {first}-{last}/{total}, expected {start}-{}/{size}",
            size - 1
        );
    }
    Ok(())
}

async fn download_bytes(
    client: &reqwest::Client,
    url: reqwest::Url,
    size: u64,
    sha256: &str,
    token: Option<&str>,
    limit: u64,
) -> Result<Vec<u8>> {
    if size > limit {
        bail!("file is {size} bytes, limit is {limit}");
    }
    let mut response = get_response(client, url, token).await?;
    let mut bytes = Vec::with_capacity(size.min(limit) as usize);
    while let Some(chunk) = response.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) as u64 > limit {
            bail!("response exceeds the {limit}-byte limit");
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() as u64 != size {
        bail!("downloaded {} bytes, expected {size}", bytes.len());
    }
    let actual = hex_sha256(&bytes);
    if !sha256.is_empty() && normalize_sha256(sha256).as_deref() != Some(actual.as_str()) {
        bail!("SHA-256 mismatch: expected {sha256}, got {actual}");
    }
    Ok(bytes)
}

async fn get_json<T: for<'de> Deserialize<'de>>(
    client: &reqwest::Client,
    url: reqwest::Url,
    token: Option<&str>,
) -> Result<T> {
    let response = get_response(client, url, token).await?;
    response.json().await.context("invalid JSON response")
}

async fn get_response(
    client: &reqwest::Client,
    url: reqwest::Url,
    token: Option<&str>,
) -> Result<reqwest::Response> {
    get_response_from(client, url, token, None).await
}

async fn get_response_from(
    client: &reqwest::Client,
    url: reqwest::Url,
    token: Option<&str>,
    range_start: Option<u64>,
) -> Result<reqwest::Response> {
    let mut request = client.get(url.clone());
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if let Some(start) = range_start {
        request = request.header(reqwest::header::RANGE, format!("bytes={start}-"));
    }
    let response = request
        .send()
        .await
        .with_context(|| format!("requesting {url}"))?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        let body = body.trim();
        if body.is_empty() {
            bail!("HTTP {status} from {url}");
        }
        bail!("HTTP {status} from {url}: {body}");
    }
    Ok(response)
}

fn endpoint(server: &str, segments: &[&str]) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(server).context("invalid server URL")?;
    url.set_query(None);
    url.set_fragment(None);
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| anyhow::anyhow!("server URL cannot be a base"))?;
        path.clear();
        for segment in segments {
            for part in segment.split('/').filter(|part| !part.is_empty()) {
                path.push(part);
            }
        }
    }
    Ok(url)
}

fn normalize_server(server: &str) -> Result<String> {
    let trimmed = server.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("server URL is empty");
    }
    let url = reqwest::Url::parse(trimmed).context("invalid server URL")?;
    if !matches!(url.scheme(), "http" | "https") {
        bail!("server URL must use http or https");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("server URL must not contain credentials; use --token");
    }
    Ok(trimmed.to_string())
}

async fn write_manifest(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Ok(existing) = tokio::fs::read(path).await {
        if existing == bytes {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let part = path.with_extension(format!("part-{}", std::process::id()));
    let _ = tokio::fs::remove_file(&part).await;
    let mut file = tokio::fs::File::create(&part)
        .await
        .with_context(|| format!("creating {}", part.display()))?;
    file.write_all(bytes).await?;
    file.flush().await?;
    file.sync_all().await?;
    drop(file);
    if path.exists() {
        tokio::fs::remove_file(path)
            .await
            .with_context(|| format!("replacing {}", path.display()))?;
    }
    tokio::fs::rename(&part, path)
        .await
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

async fn hash_file(path: &Path) -> Result<String> {
    let mut file = tokio::fs::File::open(path)
        .await
        .with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; BLOB_CHUNK];
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex_bytes(hasher.finalize().as_slice()))
}

fn hex_sha256(bytes: &[u8]) -> String {
    hex_bytes(Sha256::digest(bytes).as_slice())
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn normalize_sha256(value: &str) -> Option<String> {
    crate::blob::normalize_sha256(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as AxumPath, State};
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::sync::Arc;

    #[derive(Clone)]
    struct FakeArca {
        item: Value,
        files: HashMap<String, Vec<u8>>,
    }

    fn temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "arca-runner-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn digest(bytes: &[u8]) -> String {
        hex_sha256(bytes)
    }

    fn fixture() -> (Value, HashMap<String, Vec<u8>>) {
        let config = br#"{"model_format":"gguf","model_family":"demo"}"#.to_vec();
        let model = b"GGUF demo weights".to_vec();
        let manifest = json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.docker.distribution.manifest.v2+json",
            "config": {
                "mediaType": "application/vnd.docker.container.image.v1+json",
                "digest": format!("sha256:{}", digest(&config)),
                "size": config.len(),
            },
            "layers": [{
                "mediaType": "application/vnd.ollama.image.model",
                "digest": format!("sha256:{}", digest(&model)),
                "size": model.len(),
            }],
        });
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let manifest_sha = digest(&manifest);
        let files = vec![
            json!({"path": "config.json", "size": config.len(), "sha256": digest(&config)}),
            json!({"path": "model.gguf", "size": model.len(), "sha256": digest(&model)}),
            json!({"path": "manifest.json", "size": manifest.len(), "sha256": manifest_sha}),
        ];
        let item = json!({
            "id": "demo",
            "kind": "model",
            "repo": "ollama://library/demo",
            "repo_type": "ollama",
            "revision": format!("sha256:{manifest_sha}"),
            "revision_requested": "latest",
            "complete": true,
            "files": files,
            "volume": "vol",
            "target": "demo",
        });
        let mut map = HashMap::new();
        map.insert("manifest.json".to_string(), manifest);
        map.insert("config.json".to_string(), config);
        map.insert("model.gguf".to_string(), model);
        (item, map)
    }

    async fn start_server(state: FakeArca) -> (String, tokio::task::JoinHandle<()>) {
        let state = Arc::new(state);
        let app = Router::new()
            .route(
                "/api/items/{id}",
                get(|State(state): State<Arc<FakeArca>>| async move { Json(state.item.clone()) }),
            )
            .route(
                "/files/{id}/{*path}",
                get(
                    |State(state): State<Arc<FakeArca>>,
                     AxumPath((_id, path)): AxumPath<(String, String)>| async move {
                        match state.files.get(&path) {
                            Some(bytes) => (
                                StatusCode::OK,
                                [(header::CONTENT_TYPE, "application/octet-stream")],
                                bytes.clone(),
                            )
                                .into_response(),
                            None => (StatusCode::NOT_FOUND, "missing").into_response(),
                        }
                    },
                ),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = app.with_state(state);
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{address}"), handle)
    }

    fn options(server: String, models_dir: PathBuf) -> PullOptions {
        PullOptions {
            source: "arca://demo:test".to_string(),
            server,
            models_dir: Some(models_dir),
            name: Some("demo".to_string()),
            tag: None,
            token: None,
            verify: false,
            dry_run: false,
            trust_policy: None,
            trust_state_dir: None,
        }
    }

    #[test]
    fn parses_sources_and_store_names() {
        assert_eq!(
            parse_source("arca://qwen2.5-coder:latest").unwrap(),
            ("qwen2.5-coder".to_string(), Some("latest".to_string()))
        );
        assert_eq!(
            parse_source("qwen2.5-coder").unwrap(),
            ("qwen2.5-coder".to_string(), None)
        );
        assert!(parse_source("https://example.test/x").is_err());
        assert!(parse_source("").is_err());
        assert_eq!(
            store_identity("arca/qwen2.5-coder", "latest").unwrap(),
            (
                "arca".to_string(),
                "qwen2.5-coder".to_string(),
                "latest".to_string()
            )
        );
        assert_eq!(
            store_identity("demo", "test").unwrap(),
            ("arca".to_string(), "demo".to_string(), "test".to_string())
        );
        assert!(store_identity("../escape", "latest").is_err());
        assert!(store_identity("demo", "../escape").is_err());
    }

    fn strict_policy(name: &str) -> (PathBuf, crate::trust::TrustPolicy, PathBuf) {
        let base = temp_root(name);
        let config_dir = base.join("config");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::create_dir_all(base.join("data")).unwrap();
        let path = config_dir.join("arca.toml");
        std::fs::write(
            &path,
            "[[volumes]]\nid = \"main\"\nroot = \"../data\"\n\n[admin]\nstate_dir = \"state\"\n\n[trust]\nmode = \"strict\"\n",
        )
        .unwrap();
        crate::trust::test_support::write_keys_file(
            &config_dir.join("trust-keys.toml"),
            &["seeding", "runner", "import"],
        );
        let config = crate::config::Config::load(&path).unwrap();
        let policy = crate::trust::TrustPolicy::from_config(&config).unwrap();
        (base, policy, config.state_dir().to_path_buf())
    }

    fn signed_fixture() -> (Value, HashMap<String, Vec<u8>>) {
        let (mut item, files) = fixture();
        let entries: Vec<crate::archive::FileEntry> = item["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| crate::archive::FileEntry {
                path: file["path"].as_str().unwrap().to_string(),
                size: file["size"].as_u64().unwrap(),
                sha256: file["sha256"].as_str().unwrap().to_string(),
            })
            .collect();
        let lock = crate::archive::Lock {
            id: item["id"].as_str().unwrap().to_string(),
            repo: item["repo"].as_str().unwrap().to_string(),
            repo_type: item["repo_type"].as_str().unwrap().to_string(),
            commit: item["revision"].as_str().unwrap().to_string(),
            revision_requested: item["revision_requested"].as_str().unwrap().to_string(),
            downloaded_at: "2026-01-01T00:00:00Z".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/demo".to_string(),
            total_bytes: entries.iter().map(|entry| entry.size).sum(),
            files: entries,
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        };
        let root = crate::trust::content_root::from_entries(&lock.files).unwrap();
        let sidecar = crate::trust::build_lock_sidecar(
            &lock,
            &root,
            crate::trust::test_support::test_key(),
            Some("Runner Publisher"),
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        item["trust"] = json!({ "sidecar": sidecar });
        (item, files)
    }

    #[tokio::test]
    async fn strict_runner_requires_a_trusted_signature_and_reports_key_id() {
        let (item, files) = signed_fixture();
        let (server, handle) = start_server(FakeArca { item, files }).await;
        let (policy_root, policy, state_dir) = strict_policy("runner-trusted");
        let store = policy_root.join("store");
        let mut opts = options(server, store.clone());
        opts.trust_policy = Some(policy.clone());
        opts.trust_state_dir = Some(state_dir);
        let report = pull(&opts).await.unwrap();
        assert_eq!(report.trust_state, "verified");
        assert_eq!(report.trust_reason, "trusted");
        assert_eq!(
            report.publisher_key_id.as_deref(),
            Some(crate::trust::test_support::test_key().key_id())
        );
        assert!(store
            .join("manifests/registry.ollama.ai/arca/demo/test")
            .is_file());
        let _ = std::fs::remove_dir_all(&policy_root);
        handle.abort();
    }

    #[tokio::test]
    async fn strict_runner_refuses_unsigned_content_before_writing_the_store() {
        let (item, files) = fixture();
        let (server, handle) = start_server(FakeArca { item, files }).await;
        let (policy_root, policy, state_dir) = strict_policy("runner-unsigned");
        let store = policy_root.join("store");
        let mut opts = options(server, store.clone());
        opts.trust_policy = Some(policy);
        opts.trust_state_dir = Some(state_dir.clone());
        let error = pull(&opts).await.unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("trust policy denied runner"), "{message}");
        assert!(message.contains("unsigned"), "{message}");
        assert!(!store
            .join("manifests/registry.ollama.ai/arca/demo/test")
            .exists());
        assert!(
            !store.join("blobs").exists()
                || std::fs::read_dir(store.join("blobs"))
                    .map(|mut dir| dir.next().is_none())
                    .unwrap_or(true)
        );
        let events = crate::trust::audit_events(&state_dir).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action, "runner_denied");
        let _ = std::fs::remove_dir_all(&policy_root);
        handle.abort();
    }

    #[tokio::test]
    async fn writes_blobs_then_the_exact_manifest() {
        let (item, files) = fixture();
        let (server, handle) = start_server(FakeArca { item, files }).await;
        let root = temp_root("store");
        let report = pull(&options(server.clone(), root.clone())).await.unwrap();
        assert_eq!(report.model, "arca/demo");
        assert_eq!(report.tag, "test");
        assert_eq!(report.run, "ollama run arca/demo:test");
        let (_, source_files) = fixture();
        let expected_downloaded =
            source_files["config.json"].len() as u64 + source_files["model.gguf"].len() as u64;
        assert_eq!(report.bytes_downloaded, expected_downloaded);
        let manifest =
            std::fs::read(root.join("manifests/registry.ollama.ai/arca/demo/test")).unwrap();
        assert_eq!(manifest, source_files["manifest.json"]);
        assert!(root
            .join("blobs")
            .join(format!("sha256-{}", digest(&source_files["config.json"])))
            .is_file());
        assert!(root
            .join("blobs")
            .join(format!("sha256-{}", digest(&source_files["model.gguf"])))
            .is_file());

        let again = pull(&options(server.clone(), root.clone())).await.unwrap();
        assert_eq!(again.bytes_downloaded, 0);
        assert!(again.blobs.iter().all(|blob| blob.action == "reused"));
        assert_eq!(again.manifest_action, "reused");
        let _ = std::fs::remove_dir_all(&root);
        handle.abort();
    }

    #[tokio::test]
    async fn a_dry_run_does_not_create_the_store() {
        let (item, files) = fixture();
        let (server, handle) = start_server(FakeArca { item, files }).await;
        let root = temp_root("dry");
        let mut opts = options(server, root.clone());
        opts.dry_run = true;
        let report = pull(&opts).await.unwrap();
        assert!(report.dry_run);
        assert!(report.blobs.iter().all(|blob| blob.action == "planned"));
        assert!(!root.exists());
        handle.abort();
    }

    #[tokio::test]
    async fn a_corrupted_blob_fails_before_the_manifest() {
        let (item, mut files) = fixture();
        let mut model = files["model.gguf"].clone();
        model[0] ^= 0xff;
        files.insert("model.gguf".to_string(), model);
        let (server, handle) = start_server(FakeArca { item, files }).await;
        let root = temp_root("corrupt");
        let error = pull(&options(server, root.clone())).await.unwrap_err();
        assert!(format!("{error:#}").contains("verification failed"));
        assert!(!root
            .join("manifests/registry.ollama.ai/arca/demo/test")
            .exists());
        let _ = std::fs::remove_dir_all(&root);
        handle.abort();
    }

    #[tokio::test]
    async fn a_missing_blob_fails_before_the_manifest() {
        let (mut item, mut files) = fixture();
        files.remove("model.gguf");
        item["files"]
            .as_array_mut()
            .unwrap()
            .retain(|file| file["path"] != "model.gguf");
        let (server, handle) = start_server(FakeArca { item, files }).await;
        let root = temp_root("missing");
        let error = pull(&options(server, root.clone())).await.unwrap_err();
        assert!(format!("{error:#}").contains("incomplete"));
        assert!(!root
            .join("manifests/registry.ollama.ai/arca/demo/test")
            .exists());
        let _ = std::fs::remove_dir_all(&root);
        handle.abort();
    }

    #[derive(Clone, Copy)]
    enum RangeMode {
        Support,
        Ignore,
    }

    type SeenRanges = Arc<std::sync::Mutex<Vec<Option<String>>>>;

    async fn start_blob_server(
        body: Vec<u8>,
        mode: RangeMode,
    ) -> (String, tokio::task::JoinHandle<()>, SeenRanges) {
        let seen: SeenRanges = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_handler = seen.clone();
        let app = Router::new().route(
            "/blob",
            get(move |headers: HeaderMap| {
                let body = body.clone();
                let seen = seen_handler.clone();
                async move {
                    let range = headers
                        .get(header::RANGE)
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_string);
                    seen.lock().unwrap().push(range.clone());
                    if let (RangeMode::Support, Some(range)) = (mode, range) {
                        if let Some(start) = range
                            .strip_prefix("bytes=")
                            .and_then(|rest| rest.strip_suffix('-'))
                            .and_then(|value| value.parse::<usize>().ok())
                        {
                            if start < body.len() {
                                return (
                                    StatusCode::PARTIAL_CONTENT,
                                    [
                                        (
                                            header::CONTENT_TYPE,
                                            "application/octet-stream".to_string(),
                                        ),
                                        (
                                            header::CONTENT_RANGE,
                                            format!(
                                                "bytes {start}-{}/{}",
                                                body.len() - 1,
                                                body.len()
                                            ),
                                        ),
                                        (header::CONTENT_LENGTH, (body.len() - start).to_string()),
                                    ],
                                    body[start..].to_vec(),
                                )
                                    .into_response();
                            }
                        }
                    }
                    (
                        StatusCode::OK,
                        [
                            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
                            (header::CONTENT_LENGTH, body.len().to_string()),
                        ],
                        body,
                    )
                        .into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{address}/blob"), handle, seen)
    }

    fn test_body(length: usize) -> Vec<u8> {
        (0..length).map(|index| (index % 251) as u8).collect()
    }

    #[tokio::test]
    async fn resumes_a_partial_blob_with_a_range_request() {
        let body = test_body(1024);
        let digest = digest(&body);
        let (url, handle, seen) = start_blob_server(body.clone(), RangeMode::Support).await;
        let root = temp_root("resume");
        let target = root.join("blobs").join(format!("sha256-{digest}"));
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(part_path(&target), &body[..300]).unwrap();

        let download = download_blob(
            &reqwest::Client::new(),
            url.parse().unwrap(),
            &target,
            body.len() as u64,
            &digest,
            None,
        )
        .await
        .unwrap();

        assert_eq!(download.bytes, 724);
        assert!(download.resumed);
        assert_eq!(std::fs::read(&target).unwrap(), body);
        assert!(!part_path(&target).exists());
        assert_eq!(*seen.lock().unwrap(), vec![Some("bytes=300-".to_string())]);
        let _ = std::fs::remove_dir_all(&root);
        handle.abort();
    }

    #[tokio::test]
    async fn a_complete_part_is_verified_without_a_request() {
        let body = test_body(64);
        let digest = digest(&body);
        let root = temp_root("complete-part");
        let target = root.join("blobs").join(format!("sha256-{digest}"));
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(part_path(&target), &body).unwrap();

        let download = download_blob(
            &reqwest::Client::new(),
            "http://127.0.0.1:9/blob".parse().unwrap(),
            &target,
            body.len() as u64,
            &digest,
            None,
        )
        .await
        .unwrap();

        assert_eq!(download.bytes, 0);
        assert!(download.resumed);
        assert_eq!(std::fs::read(&target).unwrap(), body);
        assert!(!part_path(&target).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_server_that_ignores_range_restarts_the_blob() {
        let body = test_body(512);
        let digest = digest(&body);
        let (url, handle, seen) = start_blob_server(body.clone(), RangeMode::Ignore).await;
        let root = temp_root("range-ignored");
        let target = root.join("blobs").join(format!("sha256-{digest}"));
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(part_path(&target), &body[..128]).unwrap();

        let download = download_blob(
            &reqwest::Client::new(),
            url.parse().unwrap(),
            &target,
            body.len() as u64,
            &digest,
            None,
        )
        .await
        .unwrap();

        assert_eq!(download.bytes, 512);
        assert!(!download.resumed);
        assert_eq!(std::fs::read(&target).unwrap(), body);
        assert!(!part_path(&target).exists());
        assert_eq!(*seen.lock().unwrap(), vec![Some("bytes=128-".to_string())]);
        let _ = std::fs::remove_dir_all(&root);
        handle.abort();
    }

    #[tokio::test]
    async fn a_corrupted_part_is_restarted_from_zero() {
        let body = test_body(512);
        let digest = digest(&body);
        let (url, handle, seen) = start_blob_server(body.clone(), RangeMode::Support).await;
        let root = temp_root("corrupt-part");
        let target = root.join("blobs").join(format!("sha256-{digest}"));
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let mut prefix = body[..128].to_vec();
        prefix[0] ^= 0xff;
        std::fs::write(part_path(&target), prefix).unwrap();

        let download = download_blob(
            &reqwest::Client::new(),
            url.parse().unwrap(),
            &target,
            body.len() as u64,
            &digest,
            None,
        )
        .await
        .unwrap();

        assert_eq!(download.bytes, 384 + 512);
        assert!(!download.resumed);
        assert_eq!(std::fs::read(&target).unwrap(), body);
        assert!(!part_path(&target).exists());
        assert_eq!(
            *seen.lock().unwrap(),
            vec![Some("bytes=128-".to_string()), None]
        );
        let _ = std::fs::remove_dir_all(&root);
        handle.abort();
    }
}
