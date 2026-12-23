use anyhow::{anyhow, bail, Context, Result};
use reqwest::{Client, Response, StatusCode, Url};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tracing::debug;

const PROGRESS_STEP: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct HfClient {
    base: Url,
    token: Option<String>,
    http: Client,
}

#[derive(Debug, Clone)]
pub struct RepoFile {
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FileProgress {
    pub path: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: usize,
    pub files_total: usize,
    /// What the byte counters describe: `download` for network bytes,
    /// `hash` while checking an existing file, `resume` for the initial
    /// snapshot of partial files found on disk.
    pub phase: &'static str,
}

pub type ProgressFn = Arc<dyn Fn(FileProgress) + Send + Sync>;

#[derive(Debug, Deserialize)]
struct RepoInfo {
    #[serde(default)]
    sha: String,
    #[serde(default)]
    gated: Value,
    #[serde(default, rename = "cardData")]
    card_data: Option<CardData>,
    #[serde(default, rename = "lastModified")]
    last_modified: Option<String>,
    #[serde(default, rename = "usedStorage")]
    used_storage: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CardData {
    #[serde(default)]
    license: Value,
}

#[derive(Debug, Clone, Default)]
pub struct RepoMeta {
    pub sha: String,
    pub license: Option<String>,
    pub gated: Value,
    pub last_modified: Option<String>,
    pub used_storage: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct TreeEntry {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    lfs: Option<LfsInfo>,
}

#[derive(Debug, Deserialize)]
struct LfsInfo {
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    oid: Option<String>,
}

impl HfClient {
    pub fn new(endpoint: &str, token: Option<String>) -> Result<Self> {
        let mut base = Url::parse(endpoint)
            .with_context(|| format!("invalid Hugging Face endpoint: {endpoint}"))?;
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path().trim_end_matches('/'));
            base.set_path(&path);
        }
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(16)
            .user_agent(format!("Arca/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .context("Hugging Face HTTP client")?;
        Ok(Self { base, token, http })
    }

    /// Repository metadata used by planning: immutable commit, license declared
    /// in the model card, and total space reported by HF.
    pub async fn repo_meta(&self, repo_type: &str, repo: &str, revision: &str) -> Result<RepoMeta> {
        let url = self.api_url(repo_type, repo, &["revision", revision])?;
        let response = self.send(self.request(url)).await?;
        let info: RepoInfo = response
            .json()
            .await
            .context("invalid repo_info response")?;
        if info.sha.trim().is_empty() {
            bail!("Hugging Face did not return a commit for {repo}@{revision}");
        }
        let license = info.card_data.and_then(|card| match card.license {
            Value::String(value) if !value.trim().is_empty() => Some(value),
            Value::Array(values) => values
                .into_iter()
                .find_map(|value| value.as_str().map(str::to_string)),
            _ => None,
        });
        Ok(RepoMeta {
            sha: info.sha,
            license,
            gated: info.gated,
            last_modified: info.last_modified,
            used_storage: info.used_storage,
        })
    }

    pub async fn tree(&self, repo_type: &str, repo: &str, revision: &str) -> Result<Vec<RepoFile>> {
        let mut url = self.api_url(repo_type, repo, &["tree", revision])?;
        url.query_pairs_mut()
            .append_pair("recursive", "true")
            .append_pair("expand", "true");
        let mut files = Vec::new();
        loop {
            let response = self.send(self.request(url.clone())).await?;
            let next = response
                .headers()
                .get("link")
                .and_then(|value| value.to_str().ok())
                .and_then(next_link);
            let entries: Vec<TreeEntry> = response.json().await.context("invalid tree response")?;
            for entry in entries {
                if entry.kind != "file" || entry.path.is_empty() {
                    continue;
                }
                let sha256 = entry
                    .lfs
                    .and_then(|lfs| lfs.sha256.or(lfs.oid))
                    .map(|value| value.to_ascii_lowercase());
                files.push(RepoFile {
                    path: entry.path,
                    size: entry.size,
                    sha256,
                });
            }
            match next {
                Some(next) => {
                    url = self
                        .base
                        .join(&next)
                        .with_context(|| format!("invalid pagination link: {next}"))?;
                }
                None => break,
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    /// Downloads a file with resume support. The temporary `<file>.arca-part` file
    /// holds the bytes received so far; the final file appears only after the
    /// hash is verified.
    #[allow(clippy::too_many_arguments)]
    pub async fn download_file(
        &self,
        repo_type: &str,
        repo: &str,
        commit: &str,
        file: &RepoFile,
        target: &Path,
        force: bool,
        progress: ProgressFn,
        cancelled: Arc<AtomicBool>,
    ) -> Result<String> {
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        if target.exists() {
            let meta = tokio::fs::metadata(target)
                .await
                .with_context(|| format!("reading {}", target.display()))?;
            if meta.len() != file.size {
                if !force {
                    bail!(
                        "{} exists with size {} instead of {}: use --force to replace it",
                        target.display(),
                        meta.len(),
                        file.size
                    );
                }
                let bad = quarantine(target).await?;
                debug!(path = %bad.display(), "existing file moved aside");
            } else {
                let existing = hash_file(target).await?;
                if let Some(expected) = &file.sha256 {
                    if !existing.eq_ignore_ascii_case(expected) {
                        if !force {
                            bail!(
                                "{} exists but SHA256 does not match (expected {}, found {}): use --force to replace it",
                                target.display(),
                                expected,
                                existing
                            );
                        }
                        let bad = quarantine(target).await?;
                        debug!(path = %bad.display(), "file with wrong hash moved aside");
                    } else {
                        return Ok(existing);
                    }
                } else {
                    return Ok(existing);
                }
            }
        }

        let part = part_path(target);
        let mut offset = match tokio::fs::metadata(&part).await {
            Ok(meta) => meta.len(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
            Err(err) => {
                return Err(err).with_context(|| format!("reading {}", part.display()));
            }
        };
        if offset > file.size {
            tokio::fs::write(&part, b"")
                .await
                .with_context(|| format!("truncating {}", part.display()))?;
            offset = 0;
        }

        let mut hasher = Sha256::new();
        if offset > 0 {
            let mut reader = tokio::fs::File::open(&part).await?;
            use tokio::io::AsyncReadExt as _;
            let mut buffer = vec![0u8; 1024 * 1024];
            let mut checked = 0u64;
            let mut last_report = 0u64;
            loop {
                let read = reader.read(&mut buffer).await?;
                if read == 0 {
                    break;
                }
                if cancelled.load(Ordering::SeqCst) {
                    bail!("download canceled");
                }
                hasher.update(&buffer[..read]);
                checked += read as u64;
                if checked - last_report >= PROGRESS_STEP || checked == offset {
                    last_report = checked;
                    progress(FileProgress {
                        path: file.path.clone(),
                        bytes_done: checked,
                        bytes_total: offset,
                        files_done: 0,
                        files_total: 0,
                        phase: "hash",
                    });
                }
            }
            debug!(path = %file.path, offset, "resuming download");
        }

        let url = self.resolve_url(repo_type, repo, commit, &file.path)?;
        let mut request = self.request(url);
        if offset > 0 {
            request = request.header("range", format!("bytes={offset}-"));
        }
        let mut response = request
            .send()
            .await
            .with_context(|| format!("download request failed for {}", file.path))?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            bail!(
                "access denied to {}/{}: gated repo or missing HF token",
                repo_type,
                repo
            );
        }
        if status == StatusCode::NOT_FOUND {
            bail!("file not found on Hugging Face: {}", file.path);
        }
        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            if offset == file.size {
                return finish_download(&part, target, file, hasher).await;
            }
            bail!(
                "range not satisfiable for {} (offset {}, size {})",
                file.path,
                offset,
                file.size
            );
        }
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            bail!(
                "download of {} failed: HTTP {} {}",
                file.path,
                status.as_u16(),
                truncate(&body, 300)
            );
        }
        if status == StatusCode::PARTIAL_CONTENT {
            if let Some(value) = response
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
            {
                match content_range_start(value) {
                    Some(start) if start == offset => {}
                    Some(start) => bail!(
                        "{}: server responded from byte {start} instead of {offset}",
                        file.path
                    ),
                    None => debug!(
                        path = %file.path,
                        header = value,
                        "unrecognized Content-Range"
                    ),
                }
            }
        }

        let mut file_handle = if status == StatusCode::PARTIAL_CONTENT {
            tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part)
                .await
                .with_context(|| format!("opening {}", part.display()))?
        } else {
            // Server ignored Range: restart from zero.
            offset = 0;
            hasher = Sha256::new();
            tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part)
                .await
                .with_context(|| format!("opening {}", part.display()))?
        };

        let mut written = offset;
        let mut last_report = written;
        progress(FileProgress {
            path: file.path.clone(),
            bytes_done: written,
            bytes_total: file.size,
            files_done: 0,
            files_total: 0,
            phase: "download",
        });
        while let Some(chunk) = response
            .chunk()
            .await
            .with_context(|| format!("reading stream {}", file.path))?
        {
            if cancelled.load(Ordering::SeqCst) {
                file_handle.flush().await.ok();
                bail!("download canceled");
            }
            file_handle
                .write_all(&chunk)
                .await
                .with_context(|| format!("writing {}", part.display()))?;
            hasher.update(&chunk);
            written += chunk.len() as u64;
            if written - last_report >= PROGRESS_STEP {
                last_report = written;
                progress(FileProgress {
                    path: file.path.clone(),
                    bytes_done: written,
                    bytes_total: file.size,
                    files_done: 0,
                    files_total: 0,
                    phase: "download",
                });
            }
        }
        file_handle.flush().await?;
        file_handle.sync_all().await.ok();
        drop(file_handle);

        if written != file.size {
            bail!(
                "{}: received {} bytes instead of {}",
                file.path,
                written,
                file.size
            );
        }
        finish_download(&part, target, file, hasher).await
    }

    /// Validate the configured token. Returns the account name when the
    /// endpoint implements `/api/whoami-v2`; mirrors may not, and `None`
    /// still means the endpoint answered correctly.
    pub async fn whoami(&self) -> Result<Option<String>> {
        let url = self.url_with_segments(&["api", "whoami-v2"])?;
        let response = self
            .request(url)
            .send()
            .await
            .context("Hugging Face request")?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            bail!(
                "the Hugging Face token was rejected (HTTP {})",
                status.as_u16()
            );
        }
        if status == StatusCode::NOT_FOUND
            || status == StatusCode::METHOD_NOT_ALLOWED
            || status == StatusCode::NOT_IMPLEMENTED
        {
            return Ok(None);
        }
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            bail!(
                "Hugging Face returned HTTP {}: {}",
                status.as_u16(),
                truncate(&body, 300)
            );
        }
        let value: Value = response.json().await.context("invalid whoami response")?;
        Ok(value
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string))
    }

    fn request(&self, url: Url) -> reqwest::RequestBuilder {
        let mut request = self.http.get(url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        request
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Response> {
        let response = request.send().await.context("Hugging Face request")?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let body = response.text().await.unwrap_or_default();
        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => bail!(
                "access denied: gated repo or missing HF token (HTTP {})",
                status.as_u16()
            ),
            StatusCode::NOT_FOUND => bail!("repository or revision not found (HTTP 404)"),
            _ => bail!(
                "Hugging Face returned HTTP {}: {}",
                status.as_u16(),
                truncate(&body, 300)
            ),
        }
    }

    fn api_url(&self, repo_type: &str, repo: &str, tail: &[&str]) -> Result<Url> {
        let plural = match repo_type {
            "dataset" => "datasets",
            _ => "models",
        };
        let mut segments: Vec<&str> = vec!["api", plural];
        let repo_parts: Vec<&str> = repo.split('/').filter(|part| !part.is_empty()).collect();
        if repo_parts.is_empty() {
            bail!("repo without a name");
        }
        segments.extend(repo_parts);
        segments.extend_from_slice(tail);
        self.url_with_segments(&segments)
    }

    fn resolve_url(&self, repo_type: &str, repo: &str, commit: &str, path: &str) -> Result<Url> {
        // Model files live under `/<repo>/resolve/...`; datasets under
        // `/datasets/<repo>/resolve/...`. Only the APIs use the `models` prefix.
        let mut segments: Vec<&str> = if repo_type == "dataset" {
            vec!["datasets"]
        } else {
            Vec::new()
        };
        let repo_parts: Vec<&str> = repo.split('/').filter(|part| !part.is_empty()).collect();
        if repo_parts.is_empty() {
            bail!("repo without a name");
        }
        segments.extend(repo_parts);
        segments.push("resolve");
        segments.push(commit);
        let path_parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        if path_parts.is_empty() {
            bail!("empty file path");
        }
        segments.extend(path_parts);
        self.url_with_segments(&segments)
    }

    fn url_with_segments(&self, segments: &[&str]) -> Result<Url> {
        let mut url = self.base.clone();
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| anyhow!("endpoint cannot be used as base URL"))?;
            path.pop_if_empty();
            for segment in segments {
                path.push(segment);
            }
        }
        Ok(url)
    }
}

async fn finish_download(
    part: &Path,
    target: &Path,
    file: &RepoFile,
    hasher: Sha256,
) -> Result<String> {
    let hash = hex(&hasher.finalize());
    if let Some(expected) = &file.sha256 {
        if !hash.eq_ignore_ascii_case(expected) {
            let bad = part.with_extension(format!(
                "bad-{}",
                chrono::Local::now().format("%Y%m%d-%H%M%S")
            ));
            let _ = tokio::fs::rename(part, &bad).await;
            bail!(
                "wrong SHA256 for {}: expected {}, found {}; file moved to {}",
                file.path,
                expected,
                hash,
                bad.display()
            );
        }
    }
    tokio::fs::rename(part, target)
        .await
        .with_context(|| format!("moving {} -> {}", part.display(), target.display()))?;
    Ok(hash)
}

async fn quarantine(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let bad = path.with_file_name(format!(
        "{name}.bad-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    ));
    tokio::fs::rename(path, &bad)
        .await
        .with_context(|| format!("moving {} -> {}", path.display(), bad.display()))?;
    Ok(bad)
}

pub fn part_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string());
    target.with_file_name(format!("{name}.arca-part"))
}

pub async fn hash_file(path: &Path) -> Result<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || hash_file_sync(&path))
        .await
        .context("hash task")?
}

pub fn hash_file_sync(path: &Path) -> Result<String> {
    hash_file_sync_with_progress(path, |_| {})
}

/// Like `hash_file_sync`, but reports the bytes hashed so far about every
/// 8 MiB. Import jobs use it to show progress on files of many gigabytes.
pub fn hash_file_sync_with_progress<F>(path: &Path, mut progress: F) -> Result<String>
where
    F: FnMut(u64),
{
    use std::io::Read as _;
    let mut file =
        std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut done = 0u64;
    let mut next_report = PROGRESS_STEP;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        done = done.saturating_add(read as u64);
        if done >= next_report {
            progress(done);
            next_report = done.saturating_add(PROGRESS_STEP);
        }
    }
    Ok(hex(&hasher.finalize()))
}

#[cfg(test)]
pub fn hash_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn truncate(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

fn content_range_start(value: &str) -> Option<u64> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    rest.split('-').next()?.trim().parse().ok()
}

fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|part| {
        if !part.contains("rel=\"next\"") {
            return None;
        }
        let start = part.find('<')? + 1;
        let end = part[start..].find('>')? + start;
        Some(part[start..end].to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_next_link() {
        let header = "<https://huggingface.co/api/models/a/b/tree/main?cursor=abc>; rel=\"next\", <https://x>; rel=\"prev\"";
        assert_eq!(
            next_link(header).as_deref(),
            Some("https://huggingface.co/api/models/a/b/tree/main?cursor=abc")
        );
    }

    #[test]
    fn builds_resolve_url_without_double_slashes() {
        let client = HfClient::new("https://huggingface.co/", None).unwrap();
        let url = client
            .resolve_url("model", "Qwen/Qwen3", "abc", "sub/dir/file.safetensors")
            .unwrap();
        assert_eq!(
            url.as_str(),
            "https://huggingface.co/Qwen/Qwen3/resolve/abc/sub/dir/file.safetensors"
        );
        let dataset = client
            .resolve_url("dataset", "org/data", "abc", "data/file.parquet")
            .unwrap();
        assert_eq!(
            dataset.as_str(),
            "https://huggingface.co/datasets/org/data/resolve/abc/data/file.parquet"
        );
    }

    #[test]
    fn parses_content_range_start() {
        assert_eq!(content_range_start("bytes 10-19/100"), Some(10));
        assert_eq!(content_range_start("bytes 0-0/1"), Some(0));
        assert_eq!(content_range_start("items 1-2/3"), None);
    }

    #[test]
    fn part_path_is_next_to_target() {
        let path = Path::new("D:/archive/model.safetensors");
        assert_eq!(
            part_path(path),
            PathBuf::from("D:/archive/model.safetensors.arca-part")
        );
    }
}
