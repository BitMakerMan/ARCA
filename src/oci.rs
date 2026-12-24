//! Read-only OCI Distribution v2 surface for complete Ollama bundles.
//!
//! Arca exposes the current release of a complete Ollama item as a plain
//! registry repository. The manifest is served byte for byte from the archive
//! so its digest stays the same one recorded in the lock. There is no push,
//! upload, delete or catalog mutation: the public plane remains read-only.

use crate::archive::{self, FileEntry};
use crate::config::Config;
use crate::index::{ArchiveIndex, Item};
use anyhow::{bail, Context, Result};
use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tower::ServiceExt;
use tower_http::services::ServeFile;

/// Value of the registry API version header required by OCI clients.
pub const API_VERSION: &str = "registry/2.0";
/// Canonical repository namespace for archived items.
pub const NAMESPACE: &str = "arca";
/// Docker schema-2 manifest media type used by Ollama.
pub const MANIFEST_MEDIA_TYPE: &str = "application/vnd.docker.distribution.manifest.v2+json";
/// OCI image manifest media type accepted for older or foreign bundles.
pub const OCI_MANIFEST_MEDIA_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
/// Blobs are opaque bytes to a registry client.
pub const BLOB_MEDIA_TYPE: &str = "application/octet-stream";

const MANIFEST_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Manifest,
    Blob,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub endpoint: Endpoint,
    pub repository: String,
    pub reference: String,
}

/// Parse `/v2/<repository>/manifests/<reference>` and
/// `/v2/<repository>/blobs/<digest>` after the `/v2` prefix has been removed.
/// Repository names may contain slashes; the last marker decides the endpoint.
pub fn parse_route(rest: &str) -> Option<Route> {
    let rest = rest.trim_start_matches('/');
    let (repository, reference, endpoint) =
        if let Some((repository, reference)) = rest.rsplit_once("/manifests/") {
            (repository, reference, Endpoint::Manifest)
        } else if let Some((repository, reference)) = rest.rsplit_once("/blobs/") {
            (repository, reference, Endpoint::Blob)
        } else {
            return None;
        };
    if !valid_repository(repository) || reference.is_empty() || reference.contains('/') {
        return None;
    }
    Some(Route {
        endpoint,
        repository: repository.to_string(),
        reference: reference.to_string(),
    })
}

/// Repository components are deliberately conservative: no empty segment,
/// no dot segment and no character that can escape a filesystem path or alter
/// the URL. Item ids themselves are stricter and are checked when resolving.
fn valid_repository(repository: &str) -> bool {
    if repository.is_empty() || repository.len() > 512 {
        return false;
    }
    repository.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part.len() <= 255
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | ':'))
    })
}

/// OCI tags start with an alphanumeric or underscore and are at most 128
/// characters. `1.5b` and `latest` are both valid.
pub fn valid_tag(tag: &str) -> bool {
    if tag.is_empty() || tag.len() > 128 {
        return false;
    }
    let mut chars = tag.chars();
    match chars.next() {
        Some(ch) if ch.is_ascii_alphanumeric() || ch == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// Return a canonical `sha256:<hex>` digest for a lock hash, a manifest digest
/// or a blob reference. Bare 64-character hashes are accepted for old locks.
pub fn normalize_digest(value: &str) -> Option<String> {
    crate::blob::normalize_sha256(value).map(|hex| format!("sha256:{hex}"))
}

fn is_ollama(item: &Item) -> bool {
    item.repo_type.eq_ignore_ascii_case("ollama") || item.repo.trim_start().starts_with("ollama://")
}

/// Only complete items whose authoritative lock exists may be served. The
/// lock itself is checked by the request handler.
fn is_servable(item: &Item) -> bool {
    item.complete && is_ollama(item)
}

fn repository_matches(repo: &str, repository: &str) -> bool {
    let path = repo.trim().strip_prefix("ollama://").unwrap_or(repo.trim());
    path.eq_ignore_ascii_case(repository)
}

/// Resolve a registry repository to an archived item.
///
/// Accepted forms:
/// - `arca/<id>` (the canonical Ollama store name);
/// - `<id>` for a single-segment item id;
/// - the upstream repository path stored in the lock, for example
///   `library/qwen2.5-coder`.
pub fn find_item<'a>(items: &'a [Item], repository: &str) -> Option<&'a Item> {
    if !valid_repository(repository) {
        return None;
    }
    let bare = repository
        .strip_prefix(NAMESPACE)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(repository);
    if let Some(item) = items
        .iter()
        .find(|item| is_servable(item) && item.id.eq_ignore_ascii_case(bare))
    {
        return Some(item);
    }
    items
        .iter()
        .find(|item| is_servable(item) && repository_matches(&item.repo, repository))
}

fn current_digest(item: &Item) -> Option<String> {
    normalize_digest(&item.revision).or_else(|| {
        item.release
            .as_ref()
            .and_then(|release| normalize_digest(&release.release))
    })
}

/// Resolve a tag or digest to the immutable manifest digest of the current
/// release. Historical aliases are rejected rather than silently mapped to a
/// different release: the public file routes expose only the current lock.
pub fn resolve_reference(item: &Item, reference: &str) -> Option<String> {
    let current = current_digest(item)?;
    if let Some(digest) = normalize_digest(reference) {
        return (digest == current).then_some(current);
    }
    if !valid_tag(reference) {
        return None;
    }
    if let Some(target) = item.aliases.get(reference) {
        let target = normalize_digest(target)?;
        return (target == current).then_some(current);
    }
    if reference == "latest" && item.aliases.is_empty() {
        return Some(current);
    }
    None
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Descriptor {
    #[serde(rename = "mediaType", default)]
    pub media_type: String,
    pub digest: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImageManifest {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    #[serde(rename = "mediaType", default)]
    pub media_type: String,
    pub config: Descriptor,
    #[serde(default)]
    pub layers: Vec<Descriptor>,
}

pub struct ManifestInfo {
    pub bytes: Vec<u8>,
    pub digest: String,
    pub media_type: String,
    pub manifest: ImageManifest,
}

fn is_manifest_media_type(value: &str) -> bool {
    let value = value.trim();
    value.is_empty()
        || value == MANIFEST_MEDIA_TYPE
        || value == OCI_MANIFEST_MEDIA_TYPE
        || (value.contains("manifest.v2") && !value.contains("manifest.list"))
        || (value.contains("image.manifest") && !value.contains("image.index"))
}

fn validate_descriptor(descriptor: &Descriptor) -> Result<()> {
    if normalize_digest(&descriptor.digest).is_none() {
        bail!("manifest descriptor has an invalid digest");
    }
    Ok(())
}

/// Read the exact manifest bytes from the item target and verify them against
/// the lock and the release digest. The bytes are never re-encoded.
pub fn load_manifest(root: &Path, item: &Item) -> Result<ManifestInfo> {
    if item.target.trim().is_empty() {
        bail!("item has no target directory");
    }
    let target = Path::new(&item.target);
    if !archive::safe_relative(target) {
        bail!("item target is not a safe relative path");
    }
    let dir = root.join(target);
    let entry = item
        .files
        .iter()
        .find(|file| file.path == "manifest.json")
        .context("item has no manifest.json; it is not a complete Ollama bundle")?;
    let path = dir.join("manifest.json");
    let metadata =
        std::fs::metadata(&path).with_context(|| format!("cannot stat {}", path.display()))?;
    if !metadata.is_file() {
        bail!("manifest.json is not a regular file");
    }
    if metadata.len() > MANIFEST_LIMIT {
        bail!("manifest.json exceeds the {} byte limit", MANIFEST_LIMIT);
    }
    if entry.size != metadata.len() {
        bail!(
            "manifest.json is {} bytes, lock says {}",
            metadata.len(),
            entry.size
        );
    }
    let bytes = std::fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?;
    let digest_hex = hex_sha256(&bytes);
    let digest = format!("sha256:{digest_hex}");
    if let Some(expected) = normalize_digest(&entry.sha256) {
        if expected != digest {
            bail!("manifest.json does not match the lock hash");
        }
    }
    if let Some(expected) = normalize_digest(&item.revision) {
        if expected != digest {
            bail!("manifest.json does not match the item revision");
        }
    }
    let manifest: ImageManifest =
        serde_json::from_slice(&bytes).context("manifest.json is not valid JSON")?;
    if manifest.schema_version != 2 {
        bail!(
            "unsupported manifest schema {}: expected 2",
            manifest.schema_version
        );
    }
    if !is_manifest_media_type(&manifest.media_type) {
        bail!(
            "unsupported manifest media type {}",
            manifest.media_type.trim()
        );
    }
    validate_descriptor(&manifest.config)?;
    for layer in &manifest.layers {
        validate_descriptor(layer)?;
    }
    let media_type = if manifest.media_type.trim().is_empty() {
        MANIFEST_MEDIA_TYPE.to_string()
    } else {
        manifest.media_type.trim().to_string()
    };
    Ok(ManifestInfo {
        bytes,
        digest,
        media_type,
        manifest,
    })
}

/// Find the lock file entry referenced by a manifest descriptor. Only blobs
/// listed in the manifest are exposed; arbitrary files from the lock are not.
pub fn blob_file<'a>(
    item: &'a Item,
    manifest: &ImageManifest,
    reference: &str,
) -> Result<&'a FileEntry> {
    let digest = normalize_digest(reference).context("blob reference is not a SHA-256 digest")?;
    let descriptor = std::iter::once(&manifest.config)
        .chain(manifest.layers.iter())
        .find(|descriptor| normalize_digest(&descriptor.digest).as_deref() == Some(digest.as_str()))
        .with_context(|| format!("blob {digest} is not referenced by the manifest"))?;
    let entry = item
        .files
        .iter()
        .find(|file| normalize_digest(&file.sha256).as_deref() == Some(digest.as_str()))
        .with_context(|| format!("blob {digest} is missing from the lock"))?;
    if entry.size != descriptor.size {
        bail!(
            "blob {digest} is {} bytes, manifest says {}",
            entry.size,
            descriptor.size
        );
    }
    Ok(entry)
}

/// Resolve a lock file to a canonical path inside the item target and verify
/// its size. The caller has already checked that the item is complete.
pub fn blob_path(root: &Path, item: &Item, entry: &FileEntry) -> Result<PathBuf> {
    if !archive::safe_relative(Path::new(&item.target))
        || !archive::safe_relative(Path::new(&entry.path))
    {
        bail!("unsafe path in the item target or lock");
    }
    let base = root.join(&item.target);
    let candidate = base.join(&entry.path);
    let base = std::fs::canonicalize(&base)
        .with_context(|| format!("cannot access {}", base.display()))?;
    let resolved = std::fs::canonicalize(&candidate)
        .with_context(|| format!("cannot access {}", candidate.display()))?;
    if !resolved.starts_with(&base) {
        bail!("blob path escapes the item target");
    }
    let metadata = std::fs::metadata(&resolved)
        .with_context(|| format!("cannot stat {}", resolved.display()))?;
    if !metadata.is_file() {
        bail!("blob is not a regular file");
    }
    if metadata.len() != entry.size {
        bail!("blob is {} bytes, lock says {}", metadata.len(), entry.size);
    }
    Ok(resolved)
}

fn hex_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn add_registry_headers(headers: &mut HeaderMap) {
    headers.insert(
        HeaderName::from_static("docker-distribution-api-version"),
        HeaderValue::from_static(API_VERSION),
    );
}

fn insert_text(headers: &mut HeaderMap, name: HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        headers.insert(name, value);
    }
}

fn oci_error(status: StatusCode, code: &str, message: &str) -> Response {
    let mut response = (
        status,
        axum::Json(json!({
            "errors": [{
                "code": code,
                "message": message,
                "detail": {}
            }]
        })),
    )
        .into_response();
    add_registry_headers(response.headers_mut());
    response
}

/// `GET /v2/` and `GET /v2`. The body is intentionally empty JSON: Arca has no
/// token service and no writable namespace to advertise.
pub fn version_response() -> Response {
    let mut response = Response::new(Body::from("{}"));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from_static("2"));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    add_registry_headers(response.headers_mut());
    response
}

/// Serve one OCI request. Authentication has already run in the public
/// middleware, so a configured runner token is still required for manifests
/// and blobs.
pub async fn handle(config: &Config, index: &ArchiveIndex, rest: &str, req: Request) -> Response {
    let Some(route) = parse_route(rest) else {
        return oci_error(
            StatusCode::NOT_FOUND,
            "NAME_UNKNOWN",
            "unknown registry route",
        );
    };
    let Some(item) = find_item(&index.items, &route.repository) else {
        return oci_error(
            StatusCode::NOT_FOUND,
            "NAME_UNKNOWN",
            "repository is not a complete archived Ollama item",
        );
    };
    let Some(volume) = config.volume(&item.volume) else {
        return oci_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "UNKNOWN",
            "item volume is not configured",
        );
    };
    match archive::Lock::load(&volume.root, &item.id) {
        Ok(Some(lock)) => {
            if let Some(digest) = normalize_digest(&lock.commit) {
                if current_digest(item).as_deref() != Some(digest.as_str()) {
                    tracing::warn!(
                        item = %item.id,
                        "the item lock and index cache disagree: both must name the current release"
                    );
                    return oci_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "UNKNOWN",
                        "the item lock and index cache disagree",
                    );
                }
            }
            if !lock.target.is_empty() && lock.target != item.target {
                tracing::warn!(
                    item = %item.id,
                    "the item lock and index cache disagree on the target directory"
                );
                return oci_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "UNKNOWN",
                    "the item lock and index cache disagree",
                );
            }
        }
        Ok(None) => {
            return oci_error(
                StatusCode::NOT_FOUND,
                "NAME_UNKNOWN",
                "item has no verified lock",
            )
        }
        Err(err) => {
            tracing::warn!(item = %item.id, "cannot read the item lock: {err:#}");
            return oci_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "UNKNOWN",
                "cannot read the item lock",
            );
        }
    }

    match route.endpoint {
        Endpoint::Manifest => manifest_response(&volume.root, item, &route.reference, req).await,
        Endpoint::Blob => blob_response(&volume.root, item, &route.reference, req).await,
    }
}

async fn manifest_response(root: &Path, item: &Item, reference: &str, req: Request) -> Response {
    let Some(expected) = resolve_reference(item, reference) else {
        return oci_error(
            StatusCode::NOT_FOUND,
            "MANIFEST_UNKNOWN",
            "tag or digest is not the current release",
        );
    };
    let info = match load_manifest(root, item) {
        Ok(info) => info,
        Err(err) => {
            tracing::warn!(item = %item.id, "cannot serve the OCI manifest: {err:#}");
            return oci_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "MANIFEST_INVALID",
                "the locked manifest is missing or inconsistent",
            );
        }
    };
    if info.digest != expected {
        tracing::warn!(
            item = %item.id,
            "OCI manifest digest {} does not match release {}",
            info.digest,
            expected
        );
        return oci_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "MANIFEST_INVALID",
            "the locked manifest does not match the release",
        );
    }
    let requested_digest = normalize_digest(reference);
    if requested_digest
        .as_deref()
        .is_some_and(|digest| digest != info.digest)
    {
        return oci_error(
            StatusCode::NOT_FOUND,
            "MANIFEST_UNKNOWN",
            "digest does not identify the current release",
        );
    }

    let head = req.method() == Method::HEAD;
    let length = info.bytes.len();
    let mut response = if head {
        Response::new(Body::empty())
    } else {
        Response::new(Body::from(info.bytes))
    };
    let headers = response.headers_mut();
    insert_text(
        headers,
        header::CONTENT_TYPE,
        if info.media_type.is_empty() {
            MANIFEST_MEDIA_TYPE
        } else {
            &info.media_type
        },
    );
    insert_text(headers, header::CONTENT_LENGTH, &length.to_string());
    insert_text(
        headers,
        HeaderName::from_static("docker-content-digest"),
        &info.digest,
    );
    insert_text(headers, header::ETAG, &format!("\"{}\"", info.digest));
    insert_text(
        headers,
        header::CACHE_CONTROL,
        if requested_digest.is_some() {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        },
    );
    insert_text(headers, HeaderName::from_static("x-arca-item"), &item.id);
    insert_text(
        headers,
        HeaderName::from_static("x-arca-release"),
        &info.digest,
    );
    add_registry_headers(headers);
    response
}

async fn blob_response(root: &Path, item: &Item, reference: &str, req: Request) -> Response {
    if normalize_digest(reference).is_none() {
        return oci_error(
            StatusCode::BAD_REQUEST,
            "DIGEST_INVALID",
            "blob reference must be a sha256 digest",
        );
    }
    let Some(expected) = current_digest(item) else {
        return oci_error(
            StatusCode::NOT_FOUND,
            "NAME_UNKNOWN",
            "item has no current release digest",
        );
    };
    let info = match load_manifest(root, item) {
        Ok(info) => info,
        Err(err) => {
            tracing::warn!(item = %item.id, "cannot read the OCI manifest for a blob: {err:#}");
            return oci_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "MANIFEST_INVALID",
                "the locked manifest is missing or inconsistent",
            );
        }
    };
    if info.digest != expected {
        tracing::warn!(
            item = %item.id,
            "OCI manifest digest {} does not match release {} while serving a blob",
            info.digest,
            expected
        );
        return oci_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "MANIFEST_INVALID",
            "the locked manifest does not match the release",
        );
    }
    let entry = match blob_file(item, &info.manifest, reference) {
        Ok(entry) => entry,
        Err(_) => {
            return oci_error(
                StatusCode::NOT_FOUND,
                "BLOB_UNKNOWN",
                "blob is not referenced by the current release",
            )
        }
    };
    let path = match blob_path(root, item, entry) {
        Ok(path) => path,
        Err(err) => {
            tracing::warn!(item = %item.id, "cannot serve OCI blob: {err:#}");
            return oci_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "UNKNOWN",
                "blob is missing or changed",
            );
        }
    };
    let digest = normalize_digest(&entry.sha256)
        .unwrap_or_else(|| normalize_digest(reference).expect("the digest was validated above"));
    let location = req
        .uri()
        .path_and_query()
        .map(|value| value.as_str().to_string())
        .unwrap_or_else(|| req.uri().path().to_string());

    // Ollama's legacy blob downloader discovers the direct URL with a GET and
    // insists on a Location header even when the body is served directly. The
    // header points at this same URL; standards-compliant clients ignore it.
    if req.method() == Method::HEAD {
        let mut response = Response::new(Body::empty());
        let headers = response.headers_mut();
        insert_text(headers, header::CONTENT_TYPE, BLOB_MEDIA_TYPE);
        insert_text(headers, header::CONTENT_LENGTH, &entry.size.to_string());
        insert_text(headers, header::ACCEPT_RANGES, "bytes");
        insert_text(
            headers,
            HeaderName::from_static("docker-content-digest"),
            &digest,
        );
        insert_text(headers, header::ETAG, &format!("\"{digest}\""));
        insert_text(
            headers,
            header::CACHE_CONTROL,
            "public, max-age=31536000, immutable",
        );
        insert_text(headers, HeaderName::from_static("x-arca-item"), &item.id);
        insert_text(headers, HeaderName::from_static("x-arca-sha256"), &digest);
        insert_text(headers, header::LOCATION, &location);
        add_registry_headers(headers);
        return response;
    }

    match ServeFile::new(path).oneshot(req).await {
        Ok(response) => {
            let (mut parts, body) = response.into_parts();
            let headers = &mut parts.headers;
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(BLOB_MEDIA_TYPE),
            );
            insert_text(
                headers,
                HeaderName::from_static("docker-content-digest"),
                &digest,
            );
            insert_text(headers, header::ETAG, &format!("\"{digest}\""));
            insert_text(
                headers,
                header::CACHE_CONTROL,
                "public, max-age=31536000, immutable",
            );
            insert_text(headers, HeaderName::from_static("x-arca-item"), &item.id);
            insert_text(headers, HeaderName::from_static("x-arca-sha256"), &digest);
            insert_text(headers, header::LOCATION, &location);
            add_registry_headers(headers);
            Response::from_parts(parts, Body::new(body))
        }
        Err(err) => {
            tracing::warn!(item = %item.id, "cannot stream OCI blob: {err}");
            oci_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "UNKNOWN",
                "cannot read the blob",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(name: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("arca-oci-{}-{}-{name}", std::process::id(), stamp))
    }

    fn digest(bytes: &[u8]) -> String {
        format!("sha256:{}", hex_sha256(bytes))
    }

    fn manifest_bytes(config: &[u8], layers: &[(&str, &[u8])]) -> Vec<u8> {
        let mut descriptors = Vec::new();
        for (media_type, bytes) in layers {
            descriptors.push(json!({
                "mediaType": media_type,
                "digest": digest(bytes),
                "size": bytes.len()
            }));
        }
        serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "mediaType": MANIFEST_MEDIA_TYPE,
            "config": {
                "mediaType": "application/vnd.docker.container.image.v1+json",
                "digest": digest(config),
                "size": config.len()
            },
            "layers": descriptors
        }))
        .unwrap()
    }

    fn test_item(root: &Path, manifest: &[u8], config: &[u8], model: &[u8]) -> Item {
        let target = root.join("models/qwen2.5-coder");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("manifest.json"), manifest).unwrap();
        std::fs::write(target.join("config.json"), config).unwrap();
        std::fs::write(target.join("model.gguf"), model).unwrap();
        let manifest_digest = digest(manifest);
        let lock_dir = root.join("00_meta/locks");
        std::fs::create_dir_all(&lock_dir).unwrap();
        std::fs::write(
            lock_dir.join("qwen2.5-coder.json"),
            serde_json::to_vec(&json!({
                "id": "qwen2.5-coder",
                "repo": "ollama://library/qwen2.5-coder",
                "repo_type": "ollama",
                "commit": manifest_digest,
                "target": "models/qwen2.5-coder",
                "files": [
                    {"path": "manifest.json", "size": manifest.len(), "sha256": digest(manifest)},
                    {"path": "config.json", "size": config.len(), "sha256": digest(config)},
                    {"path": "model.gguf", "size": model.len(), "sha256": digest(model)}
                ]
            }))
            .unwrap(),
        )
        .unwrap();
        let value = json!({
            "id": "qwen2.5-coder",
            "kind": "model",
            "repo": "ollama://library/qwen2.5-coder",
            "repo_type": "ollama",
            "revision": manifest_digest,
            "revision_requested": "1.5b",
            "volume": "main",
            "target": "models/qwen2.5-coder",
            "complete": true,
            "aliases": {
                "latest": manifest_digest,
                "1.5b": manifest_digest
            },
            "release": {
                "release": manifest_digest
            },
            "files": [
                {"path": "manifest.json", "size": manifest.len(), "sha256": digest(manifest)},
                {"path": "config.json", "size": config.len(), "sha256": digest(config)},
                {"path": "model.gguf", "size": model.len(), "sha256": digest(model)}
            ]
        });
        serde_json::from_value(value).unwrap()
    }

    fn test_config(root: &Path) -> Config {
        let path = root.join("arca.toml");
        std::fs::write(
            &path,
            format!(
                "[server]\nbind = \"127.0.0.1:0\"\n[admin]\nstate_dir = '{}'\n[[volumes]]\nid = \"main\"\nroot = '{}'\n",
                root.join("state").display(),
                root.display()
            ),
        )
        .unwrap();
        Config::load(&path).unwrap()
    }

    fn test_index(item: Item) -> ArchiveIndex {
        ArchiveIndex {
            schema: 1,
            generated_at: String::new(),
            volumes: Vec::new(),
            items: vec![item],
        }
    }

    #[test]
    fn routes_are_parsed_after_the_v2_prefix() {
        let route = parse_route("arca/qwen2.5-coder/manifests/1.5b").unwrap();
        assert_eq!(route.endpoint, Endpoint::Manifest);
        assert_eq!(route.repository, "arca/qwen2.5-coder");
        assert_eq!(route.reference, "1.5b");

        let route = parse_route("library/qwen2.5-coder/blobs/sha256:abcd").unwrap();
        assert_eq!(route.endpoint, Endpoint::Blob);
        assert_eq!(route.reference, "sha256:abcd");

        for bad in [
            "",
            "arca/qwen2.5-coder",
            "arca/../manifests/latest",
            "arca//manifests/latest",
            "arca/qwen2.5-coder/manifests/",
            "arca/qwen2.5-coder/manifests/a/b",
        ] {
            assert!(parse_route(bad).is_none(), "accepted {bad:?}");
        }
    }

    #[test]
    fn repository_forms_resolve_to_the_same_item() {
        let root = temp_root("repositories");
        let manifest = manifest_bytes(b"{}", &[]);
        let item = test_item(&root, &manifest, b"{}", b"model");
        let items = vec![item];
        for repository in [
            "qwen2.5-coder",
            "arca/qwen2.5-coder",
            "library/qwen2.5-coder",
        ] {
            let found = find_item(&items, repository).unwrap();
            assert_eq!(found.id, "qwen2.5-coder");
        }
        assert!(find_item(&items, "other/model").is_none());
    }

    #[test]
    fn incomplete_or_non_ollama_items_are_not_served() {
        let root = temp_root("incomplete");
        let manifest = manifest_bytes(b"{}", &[]);
        let mut item = test_item(&root, &manifest, b"{}", b"model");
        item.complete = false;
        assert!(find_item(std::slice::from_ref(&item), "arca/qwen2.5-coder").is_none());
        item.complete = true;
        item.repo_type = "huggingface".to_string();
        item.repo = "org/model".to_string();
        assert!(find_item(std::slice::from_ref(&item), "arca/qwen2.5-coder").is_none());
    }

    #[test]
    fn tags_and_digests_resolve_only_to_the_current_release() {
        let root = temp_root("references");
        let manifest = manifest_bytes(b"{}", &[]);
        let item = test_item(&root, &manifest, b"{}", b"model");
        let current = digest(&manifest);
        for reference in ["latest", "1.5b", current.as_str()] {
            assert_eq!(resolve_reference(&item, reference), Some(current.clone()));
        }
        assert!(resolve_reference(&item, "old").is_none());
        let other = format!("sha256:{}", "0".repeat(64));
        assert!(resolve_reference(&item, &other).is_none());

        let mut no_aliases = item.clone();
        no_aliases.aliases.clear();
        assert_eq!(
            resolve_reference(&no_aliases, "latest"),
            Some(current.clone())
        );
        assert!(resolve_reference(&no_aliases, "1.5b").is_none());
    }

    #[test]
    fn manifest_is_read_exactly_and_checked_against_the_lock() {
        let root = temp_root("manifest");
        let manifest = manifest_bytes(b"{}", &[]);
        let item = test_item(&root, &manifest, b"{}", b"model");
        let info = load_manifest(&root, &item).unwrap();
        assert_eq!(info.bytes, manifest);
        assert_eq!(info.digest, digest(&manifest));

        let mut changed = item.clone();
        changed.revision = format!("sha256:{}", "1".repeat(64));
        assert!(load_manifest(&root, &changed).is_err());
    }

    #[test]
    fn blob_lookup_rejects_unreferenced_and_unsafe_files() {
        let root = temp_root("blobs");
        let config = b"{}";
        let model = b"model bytes";
        let manifest = manifest_bytes(
            config,
            &[("application/vnd.ollama.image.model", model.as_slice())],
        );
        let item = test_item(&root, &manifest, config, model);
        let info = load_manifest(&root, &item).unwrap();
        let entry = blob_file(&item, &info.manifest, &digest(model)).unwrap();
        assert_eq!(entry.path, "model.gguf");
        assert!(blob_file(&item, &info.manifest, &digest(b"other")).is_err());

        let mut escaped = item.clone();
        escaped.files[1].path = "../config.json".to_string();
        assert!(blob_path(&root, &escaped, &escaped.files[1]).is_err());
    }

    #[tokio::test]
    async fn manifest_and_blob_responses_have_registry_headers_and_ranges() {
        let root = temp_root("responses");
        let config = b"{}";
        let model = b"0123456789";
        let manifest = manifest_bytes(
            config,
            &[("application/vnd.ollama.image.model", model.as_slice())],
        );
        let item = test_item(&root, &manifest, config, model);
        let index = test_index(item);
        let config = test_config(&root);

        let request = Request::builder()
            .uri("/v2/arca/qwen2.5-coder/manifests/latest")
            .body(Body::empty())
            .unwrap();
        let response = handle(
            &config,
            &index,
            "arca/qwen2.5-coder/manifests/latest",
            request,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get("docker-distribution-api-version")
                .unwrap(),
            API_VERSION
        );
        assert_eq!(
            response.headers().get("docker-content-digest").unwrap(),
            digest(&manifest).as_str()
        );
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            MANIFEST_MEDIA_TYPE
        );
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(body.as_ref(), manifest.as_slice());

        let request = Request::builder()
            .method(Method::HEAD)
            .uri("/v2/arca/qwen2.5-coder/manifests/latest")
            .body(Body::empty())
            .unwrap();
        let response = handle(
            &config,
            &index,
            "arca/qwen2.5-coder/manifests/latest",
            request,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH).unwrap(),
            manifest.len().to_string().as_str()
        );
        assert!(to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .is_empty());

        let request = Request::builder()
            .uri(format!("/v2/arca/qwen2.5-coder/blobs/{}", digest(model)))
            .header(header::RANGE, "bytes=2-5")
            .body(Body::empty())
            .unwrap();
        let response = handle(
            &config,
            &index,
            &format!("arca/qwen2.5-coder/blobs/{}", digest(model)),
            request,
        )
        .await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response.headers().get("docker-content-digest").unwrap(),
            digest(model).as_str()
        );
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE).unwrap(),
            "bytes 2-5/10"
        );
        assert!(response.headers().contains_key(header::LOCATION));
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(body.as_ref(), b"2345");

        let mut changed = index.clone();
        changed.items[0].revision = format!("sha256:{}", "1".repeat(64));
        let request = Request::builder()
            .uri(format!("/v2/arca/qwen2.5-coder/blobs/{}", digest(model)))
            .body(Body::empty())
            .unwrap();
        let response = handle(
            &config,
            &changed,
            &format!("arca/qwen2.5-coder/blobs/{}", digest(model)),
            request,
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
