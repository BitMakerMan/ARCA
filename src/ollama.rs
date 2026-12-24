//! Minimal OCI registry client for complete Ollama bundles.
//!
//! An Ollama item is a normal manifest entry whose repository starts with
//! `ollama://`. The download keeps every layer, not only the GGUF weights:
//! template, parameters, system prompt, licence and config are part of the
//! runtime artifact. The exact manifest bytes are stored as `manifest.json`
//! and the manifest digest becomes the immutable release ID.

use crate::archive::{
    self, BundleLayer, BundleMetadata, FileEntry, Lock, ManifestItem, RepoMetadata,
};
use crate::blob;
use crate::config::RegistryConfig;
use crate::engine::safe_join;
use crate::hf::{self, FileProgress, ProgressFn};
use anyhow::{bail, Context, Result};
use fs2::available_space;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tracing::{debug, warn};

pub const DEFAULT_REGISTRY: &str = "https://registry.ollama.ai";
pub const SITE: &str = "https://ollama.com";
pub const MANIFEST_MEDIA_TYPE: &str = "application/vnd.docker.distribution.manifest.v2+json";
pub const INDEX_MEDIA_TYPE: &str = "application/vnd.docker.distribution.manifest.list.v2+json";
pub const OCI_MANIFEST_MEDIA_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
pub const OCI_INDEX_MEDIA_TYPE: &str = "application/vnd.oci.image.index.v1+json";
const CONFIG_MEDIA_TYPE: &str = "application/vnd.docker.container.image.v1+json";
const OCI_CONFIG_MEDIA_TYPE: &str = "application/vnd.oci.image.config.v1+json";
const MANIFEST_LIMIT: u64 = 32 * 1024 * 1024;
const CONFIG_LIMIT: u64 = 64 * 1024 * 1024;
const LICENSE_LIMIT: u64 = 4 * 1024 * 1024;
const PROGRESS_STEP: u64 = 8 * 1024 * 1024;
const MAX_ATTEMPTS: u32 = 3;

/// A normalized OCI reference. `registry` is a host (optionally with a port),
/// `repository` keeps the `library/` prefix used by registry.ollama.ai.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub scheme: String,
    pub registry: String,
    pub repository: String,
    pub tag: String,
}

impl Reference {
    pub fn item_repo(&self) -> String {
        format!("ollama://{}", self.repository)
    }

    pub fn source_url(&self) -> String {
        format!("{SITE}/{}:{}", self.repository, self.tag)
    }

    fn manifest_url(&self, reference: &str) -> Result<reqwest::Url> {
        let url = format!(
            "{}://{}/v2/{}/manifests/{}",
            self.scheme, self.registry, self.repository, reference
        );
        reqwest::Url::parse(&url).with_context(|| format!("invalid registry URL: {url}"))
    }

    fn blob_url(&self, digest: &str) -> Result<reqwest::Url> {
        let url = format!(
            "{}://{}/v2/{}/blobs/{}",
            self.scheme, self.registry, self.repository, digest
        );
        reqwest::Url::parse(&url).with_context(|| format!("invalid blob URL: {url}"))
    }

    pub fn scope(&self) -> String {
        format!("repository:{}:pull", self.repository)
    }
}

/// Parse every input form shown in the documentation:
///
/// ```text
/// https://ollama.com/library/qwen2.5-coder:7b
/// ollama://qwen2.5-coder:7b
/// qwen2.5-coder:7b
/// https://registry.ollama.ai/v2/library/qwen2.5-coder/manifests/7b
/// ```
pub fn parse_reference(input: &str) -> Result<Reference> {
    parse_reference_with_base(input, DEFAULT_REGISTRY)
}

pub fn parse_reference_with_base(input: &str, registry_base: &str) -> Result<Reference> {
    let raw = input.trim();
    if raw.is_empty() {
        bail!("empty Ollama reference");
    }
    if let Some(rest) = raw.strip_prefix("ollama://") {
        return parse_ollama_scheme(rest, registry_base);
    }
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return parse_url_reference(raw);
    }
    let base = reqwest::Url::parse(registry_base)
        .with_context(|| format!("invalid registry base: {registry_base}"))?;
    parse_repository_tag(
        raw,
        base.scheme(),
        base.host_str().context("registry base without host")?,
        base.port(),
        true,
    )
}

fn parse_ollama_scheme(rest: &str, registry_base: &str) -> Result<Reference> {
    let base = reqwest::Url::parse(registry_base)
        .with_context(|| format!("invalid registry base: {registry_base}"))?;
    let mut registry_host = base
        .host_str()
        .context("registry base without host")?
        .to_string();
    let mut scheme = base.scheme().to_string();
    let mut port = base.port();
    let mut repository = rest.trim_matches('/').to_string();
    if let Some((first, rest)) = repository.split_once('/') {
        // `ollama://registry.example.com/library/name` is accepted when the
        // first component is clearly a host. A bare namespace stays a repo.
        let looks_like_host =
            (first.contains('.') || first.contains(':') || first.eq_ignore_ascii_case("localhost"))
                && !first.starts_with('.')
                && !first.ends_with('.')
                && !first.starts_with('-');
        if looks_like_host {
            let (host, parsed_port) = split_host_port(first)?;
            let local =
                first.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok();
            registry_host = host;
            port = parsed_port.or(None);
            scheme = if local {
                "http".to_string()
            } else {
                "https".to_string()
            };
            repository = rest.to_string();
        }
    }
    parse_repository_tag(&repository, &scheme, &registry_host, port, true)
}

fn parse_url_reference(raw: &str) -> Result<Reference> {
    let url = reqwest::Url::parse(raw).with_context(|| format!("invalid URL: {raw}"))?;
    let host = url
        .host_str()
        .context("URL without host")?
        .to_ascii_lowercase();
    if url.path().starts_with("/v2/") {
        let parts: Vec<&str> = url
            .path()
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        // v2 / <repository...> / manifests|tags / <reference>
        if parts.len() < 5 || parts[0] != "v2" {
            bail!("not a registry manifest URL: {raw}");
        }
        let index = parts
            .iter()
            .position(|part| *part == "manifests" || *part == "tags")
            .context("registry URL without a manifest reference")?;
        let repository = parts[1..index].join("/");
        let tag = parts[index + 1..].join("/");
        if tag.is_empty() {
            bail!("registry URL without a tag or digest");
        }
        return parse_repository_tag(
            &format!("{repository}:{tag}"),
            url.scheme(),
            &host,
            url.port(),
            true,
        );
    }
    // Public Ollama pages use /library/name:tag or /name:tag.
    let segments: Vec<&str> = url
        .path()
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if segments.is_empty() {
        bail!("the Ollama link has no model name");
    }
    let mut repository = segments.join("/");
    if !repository.starts_with("library/") && !repository.contains('/') {
        repository = format!("library/{repository}");
    }
    let registry = if host == "ollama.com" || host.ends_with(".ollama.com") {
        "registry.ollama.ai".to_string()
    } else {
        host
    };
    let scheme = if registry == "registry.ollama.ai" {
        "https"
    } else {
        url.scheme()
    };
    parse_repository_tag(
        &repository,
        scheme,
        &registry,
        if registry == "registry.ollama.ai" {
            None
        } else {
            url.port()
        },
        true,
    )
}

fn parse_repository_tag(
    raw: &str,
    scheme: &str,
    registry: &str,
    port: Option<u16>,
    add_library: bool,
) -> Result<Reference> {
    let raw = raw.trim().trim_matches('/');
    if raw.is_empty() {
        bail!("missing Ollama repository");
    }
    let (repository, tag) = match raw.rsplit_once(':') {
        Some((repository, tag)) if !tag.is_empty() && !tag.contains('/') => (repository, tag),
        _ => (raw, "latest"),
    };
    let mut repository = repository.trim_matches('/').to_string();
    if add_library && !repository.contains('/') {
        repository = format!("library/{repository}");
    }
    validate_repository(&repository)?;
    validate_tag(tag)?;
    let registry = registry.trim().to_ascii_lowercase();
    if registry.is_empty() {
        bail!("missing registry host");
    }
    let registry = match port {
        Some(port) => format!("{registry}:{port}"),
        None => registry,
    };
    Ok(Reference {
        scheme: scheme.to_string(),
        registry,
        repository,
        tag: tag.to_string(),
    })
}

fn split_host_port(value: &str) -> Result<(String, Option<u16>)> {
    if let Some((host, port)) = value.rsplit_once(':') {
        if !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()) {
            return Ok((
                host.to_string(),
                Some(port.parse().context("invalid registry port")?),
            ));
        }
    }
    Ok((value.to_string(), None))
}

fn validate_repository(repository: &str) -> Result<()> {
    if repository.len() > 255 {
        bail!("Ollama repository is too long");
    }
    for segment in repository.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.starts_with('.')
            || segment.ends_with('.')
            || segment.contains('\\')
            || segment.contains(char::is_whitespace)
            || !segment
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || "._-".contains(ch))
        {
            bail!("invalid Ollama repository: {repository}");
        }
    }
    Ok(())
}

fn validate_tag(tag: &str) -> Result<()> {
    if tag.is_empty()
        || tag.len() > 128
        || !tag
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch))
        || tag.starts_with('.')
        || tag.starts_with('-')
    {
        bail!("invalid Ollama tag: {tag}");
    }
    Ok(())
}

fn is_digest(value: &str) -> bool {
    blob::normalize_sha256(value).is_some()
}

/// A manifest descriptor or index entry. Kept separate from the raw bytes so
/// the exact source manifest can be written without re-encoding it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Descriptor {
    #[serde(rename = "mediaType", default)]
    pub media_type: String,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<Platform>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Platform {
    #[serde(default)]
    pub architecture: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub variant: String,
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct RawManifest {
    #[serde(rename = "schemaVersion", default)]
    schema_version: u32,
    #[serde(rename = "mediaType", default)]
    media_type: String,
    #[serde(default)]
    config: Option<Descriptor>,
    #[serde(default)]
    layers: Vec<Descriptor>,
    #[serde(default)]
    manifests: Vec<Descriptor>,
}

#[derive(Debug, Clone)]
struct ManifestResponse {
    bytes: Vec<u8>,
    digest: String,
    media_type: String,
    raw: RawManifest,
}

#[derive(Debug, Clone)]
pub struct ResolvedManifest {
    pub bytes: Vec<u8>,
    pub digest: String,
    pub media_type: String,
    pub config: Descriptor,
    pub layers: Vec<Descriptor>,
    pub platform: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VariantInfo {
    pub digest: String,
    pub os: String,
    pub architecture: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub variant: String,
    pub manifest_bytes: u64,
    pub total_bytes: u64,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayerInfo {
    pub path: String,
    pub role: String,
    pub media_type: String,
    pub digest: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct InspectReport {
    pub registry: String,
    pub repository: String,
    pub tag: String,
    pub source_url: String,
    pub manifest_digest: String,
    pub media_type: String,
    pub variants: Vec<VariantInfo>,
    pub selected_variant: String,
    pub layers: Vec<LayerInfo>,
    pub total_bytes: u64,
    pub license: String,
    pub license_source: String,
    pub format: String,
    pub family: String,
    pub parameters: String,
    pub quantization: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    pub platform: String,
}

/// Allowlist shared by the registry client and redirect policy. A private
/// host needs `allow_private_registry`; unknown public hosts need an explicit
/// `registry_hosts` entry.
fn host_allowed(host: &str, extra: &[String], allow_private: bool) -> bool {
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    let private = is_private_host(&host);
    if private && !allow_private {
        return false;
    }
    let default =
        host == "ollama.com" || host == "registry.ollama.ai" || host.ends_with(".ollama.ai");
    default
        || (allow_private && private)
        || extra
            .iter()
            .any(|entry| entry.trim().eq_ignore_ascii_case(&host))
}

/// Redirect policy for registry responses.
///
/// A registry may redirect manifest and blob downloads to an object store or
/// CDN with an unpredictable public name, as `registry.ollama.ai` does with
/// Cloudflare R2. Public HTTPS targets are therefore followed even when they
/// are not in `registry_hosts`; plain HTTP and private targets still require
/// the strict allowlist. The bearer token is never sent to a different host
/// and every downloaded blob is verified against its descriptor digest.
fn redirect_allowed(url: &reqwest::Url, extra: &[String], allow_private: bool) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    match url.scheme() {
        "https" if !is_private_host(host) => true,
        "https" => host_allowed(host, extra, allow_private),
        "http" if allow_private => host_allowed(host, extra, allow_private),
        _ => false,
    }
}

fn is_private_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost")
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host == "0.0.0.0"
        || host == "::1"
    {
        return true;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(ip) => {
                ip.is_private()
                    || ip.is_loopback()
                    || ip.is_link_local()
                    || ip.is_unspecified()
                    || ip.is_multicast()
            }
            std::net::IpAddr::V6(ip) => {
                ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_multicast()
                    || (ip.segments()[0] & 0xfe00) == 0xfc00
                    || (ip.segments()[0] & 0xffc0) == 0xfe80
            }
        };
    }
    false
}

#[derive(Debug, Clone)]
struct Challenge {
    realm: String,
    service: String,
    scope: String,
}

fn parse_challenge(value: &str) -> Result<Challenge> {
    let value = value.trim();
    let rest = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))
        .with_context(|| format!("unsupported registry authentication: {value}"))?;
    let mut map = BTreeMap::new();
    let mut key = String::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    let push = |key: &mut String, current: &mut String, map: &mut BTreeMap<String, String>| {
        if !key.is_empty() {
            map.insert(key.trim().to_ascii_lowercase(), current.trim().to_string());
        }
        key.clear();
        current.clear();
    };
    for ch in rest.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quoted {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
            continue;
        }
        if ch == '=' && !quoted && !key.is_empty() && current.is_empty() {
            continue;
        }
        if ch == ',' && !quoted {
            push(&mut key, &mut current, &mut map);
            continue;
        }
        if ch == '=' && !quoted {
            key = current.clone();
            current.clear();
            continue;
        }
        current.push(ch);
    }
    push(&mut key, &mut current, &mut map);
    Ok(Challenge {
        realm: map.get("realm").cloned().unwrap_or_default(),
        service: map.get("service").cloned().unwrap_or_default(),
        scope: map.get("scope").cloned().unwrap_or_default(),
    })
}

#[derive(Clone)]
pub struct OciClient {
    http: reqwest::Client,
    extra_hosts: Vec<String>,
    allow_private: bool,
    configured_token: Option<String>,
    tokens: Arc<Mutex<BTreeMap<String, String>>>,
}

impl OciClient {
    pub fn new(config: &RegistryConfig) -> Result<Self> {
        let base = reqwest::Url::parse(&config.ollama_registry_base())
            .with_context(|| "invalid registry.ollama_registry")?;
        if !matches!(base.scheme(), "http" | "https") {
            bail!("registry.ollama_registry must use http or https");
        }
        let mut extra_hosts = config.registry_hosts.clone();
        if let Some(host) = base.host_str() {
            extra_hosts.push(host.to_string());
        }
        let allow_private = config.allow_private_registry;
        let allowed_for_redirect = extra_hosts.clone();
        let policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > 5 {
                return attempt.error("too many registry redirects");
            }
            if redirect_allowed(attempt.url(), &allowed_for_redirect, allow_private) {
                attempt.follow()
            } else {
                attempt.error("redirect target is not allowed")
            }
        });
        let http = reqwest::Client::builder()
            .user_agent(format!("arcad/{}", env!("CARGO_PKG_VERSION")))
            .redirect(policy)
            .build()
            .context("cannot build the registry client")?;
        Ok(Self {
            http,
            extra_hosts,
            allow_private,
            configured_token: config.ollama_token(),
            tokens: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }

    fn ensure_host(&self, host: Option<&str>) -> Result<()> {
        let host = host.context("registry URL without a host")?;
        if host_allowed(host, &self.extra_hosts, self.allow_private) {
            Ok(())
        } else {
            bail!(
                "registry host {host} is not allowlisted; add it to registry.registry_hosts or enable registry.allow_private_registry"
            )
        }
    }

    fn token_for(&self, scope: &str) -> Option<String> {
        self.tokens
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(scope)
            .cloned()
    }

    fn set_token(&self, scope: &str, token: &str) {
        self.tokens
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(scope.to_string(), token.to_string());
    }

    fn request(
        &self,
        method: reqwest::Method,
        url: reqwest::Url,
        scope: &str,
        accept: Option<&str>,
    ) -> reqwest::RequestBuilder {
        let mut request = self.http.request(method, url);
        if let Some(token) = self.token_for(scope) {
            request = request.bearer_auth(token);
        }
        if let Some(accept) = accept {
            request = request.header(reqwest::header::ACCEPT, accept);
        }
        request
    }

    async fn authorize(
        &self,
        scope: &str,
        header: Option<&reqwest::header::HeaderValue>,
    ) -> Result<()> {
        let header = header.context("registry rejected the request without an auth challenge")?;
        let challenge = parse_challenge(
            header
                .to_str()
                .context("registry auth challenge is not valid text")?,
        )?;
        if challenge.realm.trim().is_empty() {
            bail!("registry auth challenge has no realm");
        }
        let realm = reqwest::Url::parse(challenge.realm.trim())
            .with_context(|| format!("invalid auth realm: {}", challenge.realm))?;
        self.ensure_host(realm.host_str())?;
        let token_scope = if challenge.scope.trim().is_empty() {
            scope
        } else {
            challenge.scope.trim()
        };
        let mut url = realm.clone();
        {
            let mut query = url.query_pairs_mut();
            if !challenge.service.trim().is_empty() {
                query.append_pair("service", challenge.service.trim());
            }
            if !token_scope.is_empty() {
                query.append_pair("scope", token_scope);
            }
        }
        let mut request = self.http.get(url);
        if let Some(token) = &self.configured_token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.context("registry token request")?;
        if !response.status().is_success() {
            if let Some(token) = &self.configured_token {
                // Some private registries accept a bearer token directly and
                // expose a token endpoint only for anonymous clients.
                self.set_token(scope, token);
                return Ok(());
            }
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            bail!(
                "registry token request failed: HTTP {} {}",
                status.as_u16(),
                truncate(&body, 200)
            );
        }
        let value: Value = response
            .json()
            .await
            .context("invalid registry token response")?;
        let token = value
            .get("token")
            .or_else(|| value.get("access_token"))
            .and_then(Value::as_str)
            .context("registry token response without a token")?;
        self.set_token(scope, token);
        Ok(())
    }

    async fn fetch_manifest(
        &self,
        reference: &Reference,
        tag_or_digest: &str,
        scope: &str,
    ) -> Result<ManifestResponse> {
        let url = reference.manifest_url(tag_or_digest)?;
        self.ensure_host(url.host_str())?;
        let accept = format!(
            "{MANIFEST_MEDIA_TYPE}, {INDEX_MEDIA_TYPE}, {OCI_MANIFEST_MEDIA_TYPE}, {OCI_INDEX_MEDIA_TYPE}"
        );
        let mut response = self
            .request(reqwest::Method::GET, url, scope, Some(&accept))
            .send()
            .await
            .with_context(|| format!("manifest request for {}", reference.repository))?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            self.authorize(
                scope,
                response.headers().get(reqwest::header::WWW_AUTHENTICATE),
            )
            .await?;
            let url = reference.manifest_url(tag_or_digest)?;
            response = self
                .request(reqwest::Method::GET, url, scope, Some(&accept))
                .send()
                .await
                .context("manifest request after authentication")?;
        }
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            bail!(
                "Ollama reference {}:{} not found",
                reference.repository,
                reference.tag
            );
        }
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            bail!(
                "access denied to {}/{}: private model or missing registry token",
                reference.registry,
                reference.repository
            );
        }
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            bail!(
                "manifest request failed: HTTP {} {}",
                status.as_u16(),
                truncate(&body, 300)
            );
        }
        let header_digest = response
            .headers()
            .get("docker-content-digest")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_string());
        let bytes = response
            .bytes()
            .await
            .context("reading registry manifest")?
            .to_vec();
        if bytes.len() as u64 > MANIFEST_LIMIT {
            bail!("registry manifest exceeds {} bytes", MANIFEST_LIMIT);
        }
        let digest = format!("sha256:{}", hex_sha256(&bytes));
        if let Some(header) = header_digest {
            let header = header.trim().to_ascii_lowercase();
            if !header.is_empty() && header != digest {
                bail!("manifest digest mismatch: registry says {header}, bytes hash to {digest}");
            }
        }
        let raw: RawManifest =
            serde_json::from_slice(&bytes).context("invalid registry manifest JSON")?;
        if raw.schema_version != 2 {
            bail!(
                "unsupported registry manifest schema {}",
                raw.schema_version
            );
        }
        let media_type = if raw.media_type.trim().is_empty() {
            MANIFEST_MEDIA_TYPE.to_string()
        } else {
            raw.media_type.clone()
        };
        Ok(ManifestResponse {
            bytes,
            digest,
            media_type,
            raw,
        })
    }

    fn is_index(manifest: &ManifestResponse) -> bool {
        !manifest.raw.manifests.is_empty()
            || manifest.media_type == INDEX_MEDIA_TYPE
            || manifest.media_type == OCI_INDEX_MEDIA_TYPE
    }

    async fn resolve(&self, reference: &Reference, selector: &str) -> Result<ResolvedManifest> {
        let scope = reference.scope();
        let manifest = self
            .fetch_manifest(reference, &reference.tag, &scope)
            .await?;
        if !Self::is_index(&manifest) {
            return self.resolved_from_manifest(reference, &scope, manifest, String::new());
        }
        let entries = manifest.raw.manifests.clone();
        let selected = select_variant(&entries, selector)?;
        let child = self
            .fetch_manifest(reference, &selected.digest, &scope)
            .await?;
        if child.digest != selected.digest {
            bail!(
                "manifest list entry {} resolved to {}",
                selected.digest,
                child.digest
            );
        }
        let platform = platform_key(selected.platform.as_ref());
        self.resolved_from_manifest(reference, &scope, child, platform)
    }

    fn resolved_from_manifest(
        &self,
        _reference: &Reference,
        _scope: &str,
        manifest: ManifestResponse,
        platform: String,
    ) -> Result<ResolvedManifest> {
        if Self::is_index(&manifest) {
            bail!("registry returned a nested manifest list; choose a concrete platform");
        }
        let config = manifest
            .raw
            .config
            .clone()
            .context("registry manifest has no config layer")?;
        if manifest.raw.layers.is_empty() {
            bail!("registry manifest has no layers");
        }
        validate_descriptor(&config, "config")?;
        for (index, layer) in manifest.raw.layers.iter().enumerate() {
            validate_descriptor(layer, &format!("layer {}", index + 1))?;
        }
        Ok(ResolvedManifest {
            bytes: manifest.bytes,
            digest: manifest.digest,
            media_type: manifest.media_type,
            config,
            layers: manifest.raw.layers,
            platform,
        })
    }

    async fn fetch_blob(
        &self,
        reference: &Reference,
        descriptor: &Descriptor,
        limit: u64,
        scope: &str,
    ) -> Result<Vec<u8>> {
        if descriptor.size > limit {
            bail!(
                "blob {} is larger than the {} byte limit",
                descriptor.digest,
                limit
            );
        }
        let url = reference.blob_url(&descriptor.digest)?;
        self.ensure_host(url.host_str())?;
        let mut response = self
            .request(reqwest::Method::GET, url, scope, None)
            .send()
            .await
            .with_context(|| format!("blob request for {}", descriptor.digest))?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            self.authorize(
                scope,
                response.headers().get(reqwest::header::WWW_AUTHENTICATE),
            )
            .await?;
            let url = reference.blob_url(&descriptor.digest)?;
            response = self
                .request(reqwest::Method::GET, url, scope, None)
                .send()
                .await
                .context("blob request after authentication")?;
        }
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            bail!(
                "blob {} failed: HTTP {} {}",
                descriptor.digest,
                status.as_u16(),
                truncate(&body, 200)
            );
        }
        let bytes = response
            .bytes()
            .await
            .context("reading registry blob")?
            .to_vec();
        if bytes.len() as u64 != descriptor.size {
            bail!(
                "blob {} has {} bytes instead of {}",
                descriptor.digest,
                bytes.len(),
                descriptor.size
            );
        }
        let expected = blob::normalize_sha256(&descriptor.digest)
            .with_context(|| format!("invalid blob digest: {}", descriptor.digest))?;
        let actual = hex_sha256(&bytes);
        if actual != expected {
            bail!(
                "blob {} does not match its digest (found sha256:{actual})",
                descriptor.digest
            );
        }
        Ok(bytes)
    }

    pub async fn inspect(&self, reference: &Reference, selector: &str) -> Result<InspectReport> {
        let scope = reference.scope();
        let top = self
            .fetch_manifest(reference, &reference.tag, &scope)
            .await?;
        let mut variants = Vec::new();
        let mut selected_digest = top.digest.clone();
        let mut selected_platform = String::new();
        let mut selected_manifest = top.clone();
        if Self::is_index(&top) {
            let mut child_manifests = Vec::new();
            for entry in &top.raw.manifests {
                let child = self
                    .fetch_manifest(reference, &entry.digest, &scope)
                    .await
                    .ok();
                let total_bytes = child
                    .as_ref()
                    .map(|manifest| {
                        manifest
                            .raw
                            .config
                            .as_ref()
                            .map(|config| config.size)
                            .unwrap_or(0)
                            + manifest
                                .raw
                                .layers
                                .iter()
                                .map(|layer| layer.size)
                                .sum::<u64>()
                            + manifest.bytes.len() as u64
                    })
                    .unwrap_or(entry.size);
                child_manifests.push((entry.clone(), child, total_bytes));
            }
            let selected = select_variant(&top.raw.manifests, selector)?;
            selected_digest = selected.digest.clone();
            selected_platform = platform_key(selected.platform.as_ref());
            selected_manifest = child_manifests
                .iter()
                .find(|(entry, _, _)| entry.digest == selected.digest)
                .and_then(|(_, child, _)| child.clone())
                .context("selected manifest is not available")?;
            for (entry, _child, total_bytes) in &child_manifests {
                variants.push(VariantInfo {
                    digest: entry.digest.clone(),
                    os: entry
                        .platform
                        .as_ref()
                        .map(|platform| platform.os.clone())
                        .unwrap_or_default(),
                    architecture: entry
                        .platform
                        .as_ref()
                        .map(|platform| platform.architecture.clone())
                        .unwrap_or_default(),
                    variant: entry
                        .platform
                        .as_ref()
                        .map(|platform| platform.variant.clone())
                        .unwrap_or_default(),
                    manifest_bytes: entry.size,
                    total_bytes: *total_bytes,
                    selected: entry.digest == selected.digest,
                });
            }
        } else {
            let total_bytes = top
                .raw
                .config
                .as_ref()
                .map(|config| config.size)
                .unwrap_or(0)
                + top.raw.layers.iter().map(|layer| layer.size).sum::<u64>()
                + top.bytes.len() as u64;
            variants.push(VariantInfo {
                digest: top.digest.clone(),
                os: String::new(),
                architecture: String::new(),
                variant: String::new(),
                manifest_bytes: top.bytes.len() as u64,
                total_bytes,
                selected: true,
            });
        }
        let resolved = self.resolved_from_manifest(
            reference,
            &scope,
            selected_manifest,
            selected_platform.clone(),
        )?;
        let config_bytes = self
            .fetch_blob(reference, &resolved.config, CONFIG_LIMIT, &scope)
            .await
            .unwrap_or_default();
        let mut facts = parse_config(&config_bytes, &reference.tag, &resolved.layers);
        if facts.license.is_empty() {
            if let Some(license_layer) = resolved
                .layers
                .iter()
                .find(|layer| layer_role(&layer.media_type) == "license")
            {
                if let Ok(bytes) = self
                    .fetch_blob(reference, license_layer, LICENSE_LIMIT, &scope)
                    .await
                {
                    facts.license = license_from_text(&String::from_utf8_lossy(&bytes));
                    if !facts.license.is_empty() {
                        facts.license_source = "repository".to_string();
                    }
                }
            }
        }
        let used = &mut HashSet::new();
        let mut layers = Vec::new();
        layers.push(LayerInfo {
            path: "config.json".to_string(),
            role: "config".to_string(),
            media_type: resolved.config.media_type.clone(),
            digest: resolved.config.digest.clone(),
            size: resolved.config.size,
        });
        for (index, layer) in resolved.layers.iter().enumerate() {
            let role = layer_role(&layer.media_type).to_string();
            let path = layer_path(&role, &layer.media_type, index, used);
            layers.push(LayerInfo {
                path,
                role,
                media_type: layer.media_type.clone(),
                digest: layer.digest.clone(),
                size: layer.size,
            });
        }
        layers.push(LayerInfo {
            path: "manifest.json".to_string(),
            role: "manifest".to_string(),
            media_type: resolved.media_type.clone(),
            digest: resolved.digest.clone(),
            size: resolved.bytes.len() as u64,
        });
        let total_bytes = layers.iter().map(|layer| layer.size).sum();
        Ok(InspectReport {
            registry: reference.registry.clone(),
            repository: reference.repository.clone(),
            tag: reference.tag.clone(),
            source_url: reference.source_url(),
            manifest_digest: resolved.digest,
            media_type: resolved.media_type,
            variants,
            selected_variant: selected_digest,
            layers,
            total_bytes,
            license: facts.license,
            license_source: facts.license_source,
            format: facts.format,
            family: facts.family,
            parameters: facts.parameters,
            quantization: facts.quantization,
            context_length: facts.context_length,
            platform: selected_platform,
        })
    }
}

fn validate_descriptor(descriptor: &Descriptor, label: &str) -> Result<()> {
    if blob::normalize_sha256(&descriptor.digest).is_none() {
        bail!(
            "{label} has an invalid or unsupported digest: {}",
            descriptor.digest
        );
    }
    Ok(())
}

fn platform_key(platform: Option<&Platform>) -> String {
    let Some(platform) = platform else {
        return String::new();
    };
    let mut key = format!("{}/{}", platform.os, platform.architecture);
    if !platform.variant.trim().is_empty() {
        key.push('/');
        key.push_str(&platform.variant);
    }
    key
}

fn select_variant<'a>(entries: &'a [Descriptor], selector: &str) -> Result<&'a Descriptor> {
    if entries.is_empty() {
        bail!("manifest list has no variants");
    }
    let selector = selector.trim();
    if !selector.is_empty() {
        if is_digest(selector) {
            return entries
                .iter()
                .find(|entry| entry.digest.eq_ignore_ascii_case(selector))
                .with_context(|| format!("manifest list has no variant {selector}"));
        }
        let wanted: Vec<&str> = selector.split('/').collect();
        let matched = entries.iter().find(|entry| {
            let Some(platform) = &entry.platform else {
                return false;
            };
            wanted
                .first()
                .is_none_or(|value| platform.os.eq_ignore_ascii_case(value))
                && wanted
                    .get(1)
                    .is_none_or(|value| platform.architecture.eq_ignore_ascii_case(value))
                && wanted
                    .get(2)
                    .is_none_or(|value| platform.variant.eq_ignore_ascii_case(value))
        });
        return matched.with_context(|| {
            format!(
                "manifest list has no variant {selector}; available: {}",
                variant_names(entries).join(", ")
            )
        });
    }
    entries
        .iter()
        .find(|entry| {
            let platform = entry.platform.as_ref();
            platform.is_some_and(|platform| {
                platform.os.eq_ignore_ascii_case("linux")
                    && platform.architecture.eq_ignore_ascii_case("amd64")
            })
        })
        .or_else(|| {
            entries.iter().find(|entry| {
                let platform = entry.platform.as_ref();
                platform.is_some_and(|platform| {
                    platform.os.eq_ignore_ascii_case("linux")
                        && platform.architecture.eq_ignore_ascii_case("arm64")
                })
            })
        })
        .or_else(|| entries.first())
        .context("manifest list has no selectable variant")
}

fn variant_names(entries: &[Descriptor]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| {
            let key = platform_key(entry.platform.as_ref());
            if key.is_empty() {
                entry.digest.clone()
            } else {
                key
            }
        })
        .collect()
}

pub fn layer_role(media_type: &str) -> &'static str {
    let media = media_type.to_ascii_lowercase();
    if media == CONFIG_MEDIA_TYPE || media == OCI_CONFIG_MEDIA_TYPE {
        return "config";
    }
    if media.contains("ollama.image.model") || media.contains("ollama.image.weights") {
        return "weights";
    }
    if media.contains("ollama.image.template") {
        return "template";
    }
    if media.contains("ollama.image.params") {
        return "params";
    }
    if media.contains("ollama.image.system") {
        return "system";
    }
    if media.contains("ollama.image.license") {
        return "license";
    }
    if media.contains("ollama.image.projector") {
        return "projector";
    }
    if media.contains("ollama.image.adapter") {
        return "adapter";
    }
    "other"
}

fn extension_for(media_type: &str) -> &'static str {
    let media = media_type.to_ascii_lowercase();
    if media.contains("gguf") {
        "gguf"
    } else if media.contains("json") {
        "json"
    } else if media.contains("text") {
        "txt"
    } else if media.contains("gzip") {
        "gz"
    } else {
        "bin"
    }
}

fn layer_path(role: &str, media_type: &str, index: usize, used: &mut HashSet<String>) -> String {
    let base = match role {
        "weights" => {
            let media = media_type.to_ascii_lowercase();
            // Ollama model layers are GGUF by definition; generic OCI weight
            // layers keep a neutral extension.
            if media.contains("gguf") || media.contains("ollama.image.model") {
                "model.gguf".to_string()
            } else {
                "model.bin".to_string()
            }
        }
        "template" => "template".to_string(),
        "params" => "params".to_string(),
        "system" => "system".to_string(),
        "license" => "license".to_string(),
        "projector" => "projector.gguf".to_string(),
        "adapter" => "adapter.gguf".to_string(),
        _ => format!("layer-{}.{}", index + 1, extension_for(media_type)),
    };
    unique_name(base, used)
}

fn unique_name(base: String, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let (stem, extension) = match base.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_string(), format!(".{extension}")),
        _ => (base, String::new()),
    };
    let mut counter = 2;
    loop {
        let candidate = format!("{stem}-{counter}{extension}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        counter += 1;
    }
}

#[derive(Debug, Clone, Default)]
struct ConfigFacts {
    format: String,
    family: String,
    parameters: String,
    quantization: String,
    context_length: Option<u64>,
    license: String,
    license_source: String,
}

fn parse_config(bytes: &[u8], tag: &str, layers: &[Descriptor]) -> ConfigFacts {
    let mut facts = ConfigFacts::default();
    if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
        facts.format = first_string(&value, &["model_format", "format"]);
        facts.family = first_string(&value, &["model_family", "family"]);
        facts.parameters = first_string(&value, &["model_type", "parameter_size"]);
        facts.quantization = first_string(&value, &["file_type", "quantization"]);
        facts.license = first_string(&value, &["license", "license_name"]);
        if !facts.license.is_empty() {
            facts.license_source = "repository".to_string();
        }
        if let Some(info) = value.get("model_info").and_then(Value::as_object) {
            if facts.family.is_empty() {
                facts.family = object_string(info, &["general.architecture"]);
            }
            if facts.license.is_empty() {
                facts.license = object_string(info, &["general.license", "license"]);
                if !facts.license.is_empty() {
                    facts.license_source = "repository".to_string();
                }
            }
            if facts.parameters.is_empty() {
                if let Some(count) = info
                    .get("general.parameter_count")
                    .and_then(Value::as_u64)
                    .or_else(|| {
                        info.get("general.parameter_count")
                            .and_then(Value::as_f64)
                            .map(|value| value as u64)
                    })
                {
                    facts.parameters = human_parameters(count);
                }
            }
            let context_key = if facts.family.is_empty() {
                None
            } else {
                Some(format!(
                    "{}.context_length",
                    facts.family.to_ascii_lowercase()
                ))
            };
            let context = context_key
                .and_then(|key| info.get(&key))
                .and_then(Value::as_u64)
                .or_else(|| {
                    info.iter()
                        .find(|(key, _)| key.ends_with(".context_length"))
                        .and_then(|(_, value)| value.as_u64())
                });
            facts.context_length = context;
        }
    }
    if facts.format.is_empty()
        && layers.iter().any(|layer| {
            layer.media_type.to_ascii_lowercase().contains("gguf")
                || layer
                    .annotations
                    .values()
                    .any(|value| value.to_ascii_lowercase().ends_with(".gguf"))
        })
    {
        facts.format = "gguf".to_string();
    }
    if facts.parameters.is_empty() {
        facts.parameters = parameters_from_tag(tag);
    }
    if facts.quantization.is_empty() {
        facts.quantization = quantization_from_tag(tag);
    }
    facts
}

fn first_string(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(text) = value.get(*key).and_then(Value::as_str) {
            let text = text.trim();
            if !text.is_empty() {
                return text.to_string();
            }
        }
    }
    String::new()
}

fn object_string(map: &serde_json::Map<String, Value>, keys: &[&str]) -> String {
    for key in keys {
        if let Some(text) = map.get(*key).and_then(Value::as_str) {
            let text = text.trim();
            if !text.is_empty() {
                return text.to_string();
            }
        }
    }
    String::new()
}

fn human_parameters(count: u64) -> String {
    if count >= 1_000_000_000 {
        let value = count as f64 / 1_000_000_000.0;
        let text = format!("{value:.1}");
        format!("{}B", text.trim_end_matches(".0"))
    } else if count >= 1_000_000 {
        let value = count as f64 / 1_000_000.0;
        let text = format!("{value:.1}");
        format!("{}M", text.trim_end_matches(".0"))
    } else {
        count.to_string()
    }
}

fn parameters_from_tag(tag: &str) -> String {
    for token in tag.split(|ch: char| !ch.is_ascii_alphanumeric()) {
        let lower = token.to_ascii_lowercase();
        if let Some(number) = lower.strip_suffix('b') {
            if !number.is_empty()
                && number.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
                && number.chars().any(|ch| ch.is_ascii_digit())
            {
                return format!("{number}B");
            }
        }
    }
    String::new()
}

fn quantization_from_tag(tag: &str) -> String {
    const KNOWN: [&str; 27] = [
        "q2_k", "q3_k_s", "q3_k_m", "q3_k_l", "q4_0", "q4_1", "q4_k_s", "q4_k_m", "q5_0", "q5_1",
        "q5_k_s", "q5_k_m", "q6_k", "q8_0", "iq1_s", "iq2_xxs", "iq2_xs", "iq2_s", "iq3_xxs",
        "iq3_xs", "iq3_s", "iq4_xs", "iq4_nl", "f16", "fp16", "bf16", "fp32",
    ];
    let lower = tag.to_ascii_lowercase();
    for quant in KNOWN {
        if lower
            .split(['-', '.', ':', '/'])
            .any(|token| token == quant)
        {
            return quant.to_ascii_uppercase();
        }
    }
    String::new()
}

fn license_from_text(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if lower.contains("community license") && lower.contains("llama") {
        let version = lower
            .split_whitespace()
            .skip_while(|word| word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()) != "llama")
            .nth(1)
            .unwrap_or("")
            .trim_end_matches(|ch: char| !ch.is_ascii_digit() && ch != '.')
            .trim_matches(|ch: char| !ch.is_ascii_digit() && ch != '.');
        return if version.chars().any(|ch| ch.is_ascii_digit()) {
            format!("Llama {version} Community License")
        } else {
            "Llama Community License".to_string()
        };
    }
    let checks = [
        ("apache license", "Apache-2.0"),
        ("mit license", "MIT"),
        ("gnu general public license", "GPL"),
        ("gnu lesser general public license", "LGPL"),
        ("mozilla public license", "MPL-2.0"),
        ("bsd 3-clause", "BSD-3-Clause"),
        ("bsd 2-clause", "BSD-2-Clause"),
        ("creative commons attribution", "CC-BY-4.0"),
    ];
    for (needle, name) in checks {
        if lower.contains(needle) {
            if name == "GPL" {
                return if lower.contains("version 3") {
                    "GPL-3.0".to_string()
                } else if lower.contains("version 2") {
                    "GPL-2.0".to_string()
                } else {
                    "GPL".to_string()
                };
            }
            if name == "LGPL" {
                return if lower.contains("version 3") {
                    "LGPL-3.0".to_string()
                } else if lower.contains("version 2.1") {
                    "LGPL-2.1".to_string()
                } else {
                    "LGPL".to_string()
                };
            }
            return name.to_string();
        }
    }
    String::new()
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn truncate(value: &str, limit: usize) -> String {
    let mut text: String = value.chars().take(limit).collect();
    if value.chars().count() > limit {
        text.push('…');
    }
    text
}

/// Build the registry reference for a manifest item. The item keeps the
/// `ollama://` repository marker and the tag in `revision`.
pub fn reference_for_item(config: &RegistryConfig, item: &ManifestItem) -> Result<Reference> {
    let raw = item.repo.trim();
    let base = config.ollama_registry_base();
    if raw.starts_with("ollama://") {
        let rest = raw.trim_start_matches("ollama://").trim_matches('/');
        let revision = item.revision();
        // `main` is the manifest default, not an Ollama tag: the URL's own tag
        // or the version-less `latest` must win over it.
        let input = if revision.trim().is_empty()
            || revision == "main"
            || rest.ends_with(&format!(":{revision}"))
        {
            rest.to_string()
        } else {
            format!("{rest}:{revision}")
        };
        parse_reference_with_base(&input, &base)
    } else if raw.starts_with("http://") || raw.starts_with("https://") {
        let reference = parse_reference(raw)?;
        let revision = item.revision();
        if revision == "main" || revision.trim().is_empty() || reference.tag == revision {
            Ok(reference)
        } else {
            parse_repository_tag(
                &format!("{}:{}", reference.repository, item.revision()),
                &reference.scheme,
                reference
                    .registry
                    .split(':')
                    .next()
                    .unwrap_or(&reference.registry),
                reference
                    .registry
                    .rsplit_once(':')
                    .and_then(|(_, port)| port.parse().ok()),
                false,
            )
        }
    } else {
        parse_reference_with_base(&format!("{}:{}", raw, item.revision()), &base)
    }
}

/// Resolve a tag and return metadata plus the complete layer list without
/// writing anything. Used by the Add & download review and by CLI
/// diagnostics.
pub async fn inspect_item(config: &RegistryConfig, item: &ManifestItem) -> Result<InspectReport> {
    let client = OciClient::new(config)?;
    let reference = reference_for_item(config, item)?;
    client.inspect(&reference, item.variant.trim()).await
}

struct Tracker {
    progress: ProgressFn,
    bytes_done: Arc<AtomicU64>,
    files_done: Arc<AtomicUsize>,
    inflight: Arc<Mutex<HashMap<String, u64>>>,
    total_bytes: u64,
    total_files: usize,
}

impl Tracker {
    fn new(progress: ProgressFn, total_bytes: u64, total_files: usize) -> Self {
        Self {
            progress,
            bytes_done: Arc::new(AtomicU64::new(0)),
            files_done: Arc::new(AtomicUsize::new(0)),
            inflight: Arc::new(Mutex::new(HashMap::new())),
            total_bytes,
            total_files,
        }
    }

    fn callback(&self, path: &str) -> ProgressFn {
        let name = path.to_string();
        let bytes_done = self.bytes_done.clone();
        let files_done = self.files_done.clone();
        let inflight = self.inflight.clone();
        let progress = self.progress.clone();
        let total_bytes = self.total_bytes;
        let total_files = self.total_files;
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
                let mut inflight = inflight.lock().unwrap_or_else(|poison| poison.into_inner());
                inflight.insert(name.clone(), update.bytes_done);
                bytes_done.load(Ordering::SeqCst) + inflight.values().copied().sum::<u64>()
            };
            progress(FileProgress {
                path: name.clone(),
                bytes_done: done,
                bytes_total: total_bytes,
                files_done: files_done.load(Ordering::SeqCst),
                files_total: total_files,
                phase: "download",
            });
        })
    }

    fn complete(&self, path: &str, size: u64) {
        {
            let mut inflight = self
                .inflight
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            inflight.remove(path);
        }
        self.bytes_done.fetch_add(size, Ordering::SeqCst);
        self.files_done.fetch_add(1, Ordering::SeqCst);
        self.report(path, 0);
    }

    fn report(&self, path: &str, inflight_bytes: u64) {
        let done = self.bytes_done.load(Ordering::SeqCst) + inflight_bytes;
        (self.progress)(FileProgress {
            path: path.to_string(),
            bytes_done: done.min(self.total_bytes),
            bytes_total: self.total_bytes,
            files_done: self.files_done.load(Ordering::SeqCst),
            files_total: self.total_files,
            phase: "download",
        });
    }
}

#[derive(Debug, Clone)]
struct LayerPlan {
    descriptor: Descriptor,
    path: String,
    role: String,
}

/// Download a complete Ollama bundle into `item.target`. The lock is written
/// last and only after every layer, the config and the exact manifest have
/// passed their digest and size checks.
#[allow(clippy::too_many_arguments)]
pub async fn download_bundle(
    config: &RegistryConfig,
    item: &ManifestItem,
    root: &Path,
    existing: Option<&Lock>,
    replace: bool,
    jobs: u32,
    reserve_bytes: u64,
    cancelled: Arc<AtomicBool>,
    progress: ProgressFn,
    blob_store: bool,
    trust_config: Option<&crate::config::Config>,
) -> Result<Lock> {
    if cancelled.load(Ordering::SeqCst) {
        bail!("download canceled");
    }
    let client = OciClient::new(config)?;
    let reference = reference_for_item(config, item)?;
    let selector = item.variant.trim();
    let resolved = match existing {
        Some(lock)
            if !replace
                && lock.repo_type.eq_ignore_ascii_case("ollama")
                && is_digest(&lock.commit) =>
        {
            let scope = reference.scope();
            match client
                .fetch_manifest(&reference, &lock.commit, &scope)
                .await
            {
                Ok(manifest) if !OciClient::is_index(&manifest) => {
                    client.resolved_from_manifest(&reference, &scope, manifest, String::new())?
                }
                _ => client.resolve(&reference, selector).await?,
            }
        }
        _ => client.resolve(&reference, selector).await?,
    };
    if cancelled.load(Ordering::SeqCst) {
        bail!("download canceled");
    }
    let target_root = safe_join(root, &item.target)?;
    tokio::fs::create_dir_all(&target_root)
        .await
        .with_context(|| format!("cannot create {}", target_root.display()))?;
    let mut used = HashSet::new();
    let mut plans = Vec::new();
    for (index, layer) in resolved.layers.iter().enumerate() {
        let role = layer_role(&layer.media_type).to_string();
        let path = layer_path(&role, &layer.media_type, index, &mut used);
        plans.push(LayerPlan {
            descriptor: layer.clone(),
            path,
            role,
        });
    }
    let expected = resolved
        .config
        .size
        .saturating_add(resolved.layers.iter().map(|layer| layer.size).sum::<u64>())
        .saturating_add(resolved.bytes.len() as u64);
    let free = available_space(root).unwrap_or(0);
    if expected + reserve_bytes > free && !replace {
        bail!(
            "not enough space for {}: {} needed ({} free)",
            item.id,
            crate::index::human_bytes(expected + reserve_bytes),
            crate::index::human_bytes(free)
        );
    }
    let total_files = plans.len() + 2;
    let tracker = Tracker::new(progress, expected, total_files);
    let mut files = Vec::new();
    let mut bundle_layers = Vec::new();

    // The config is small and carries the metadata used by the release. It is
    // downloaded before the weights so a broken config fails quickly.
    let config_path = target_root.join("config.json");
    let config_hash = download_blob_with_retry(
        &client,
        &reference,
        &resolved.config,
        &config_path,
        replace,
        tracker.callback("config.json"),
        cancelled.clone(),
    )
    .await?;
    tracker.complete("config.json", resolved.config.size);
    if blob_store {
        link_object_root(root, &config_path, &config_hash, resolved.config.size);
    }
    files.push(FileEntry {
        path: "config.json".to_string(),
        size: resolved.config.size,
        sha256: config_hash,
    });
    bundle_layers.push(BundleLayer {
        path: "config.json".to_string(),
        role: "config".to_string(),
        media_type: resolved.config.media_type.clone(),
        digest: resolved.config.digest.clone(),
        size: resolved.config.size,
    });
    let config_bytes = tokio::fs::read(&config_path)
        .await
        .with_context(|| format!("reading {}", config_path.display()))?;
    let mut facts = parse_config(&config_bytes, &reference.tag, &resolved.layers);

    // Preserve the exact manifest bytes. Re-encoding would change the digest
    // and break the release identity.
    let manifest_path = target_root.join("manifest.json");
    crate::control::write_atomic(&manifest_path, &resolved.bytes)
        .with_context(|| format!("writing {}", manifest_path.display()))?;
    let manifest_hash = hex_sha256(&resolved.bytes);
    if format!("sha256:{manifest_hash}") != resolved.digest {
        bail!("manifest file changed while writing");
    }
    tracker.complete("manifest.json", resolved.bytes.len() as u64);
    if blob_store {
        link_object_root(
            root,
            &manifest_path,
            &manifest_hash,
            resolved.bytes.len() as u64,
        );
    }
    files.push(FileEntry {
        path: "manifest.json".to_string(),
        size: resolved.bytes.len() as u64,
        sha256: manifest_hash,
    });
    bundle_layers.push(BundleLayer {
        path: "manifest.json".to_string(),
        role: "manifest".to_string(),
        media_type: resolved.media_type.clone(),
        digest: resolved.digest.clone(),
        size: resolved.bytes.len() as u64,
    });

    if facts.license.is_empty() {
        if let Some(layer) = resolved
            .layers
            .iter()
            .find(|layer| layer_role(&layer.media_type) == "license")
        {
            if let Ok(bytes) = client
                .fetch_blob(&reference, layer, LICENSE_LIMIT, &reference.scope())
                .await
            {
                facts.license = license_from_text(&String::from_utf8_lossy(&bytes));
                if !facts.license.is_empty() {
                    facts.license_source = "repository".to_string();
                }
            }
        }
    }

    let semaphore = Arc::new(Semaphore::new(jobs.max(1) as usize));
    let mut set: JoinSet<Result<(FileEntry, BundleLayer)>> = JoinSet::new();
    for plan in plans {
        let permit = semaphore.clone().acquire_owned().await?;
        let client = client.clone();
        let reference = reference.clone();
        let target_root = target_root.clone();
        let root = root.to_path_buf();
        let cancelled = cancelled.clone();
        let tracker_callback = tracker.callback(&plan.path);
        let plan_for_task = plan.clone();
        set.spawn(async move {
            let _permit = permit;
            if cancelled.load(Ordering::SeqCst) {
                bail!("download canceled");
            }
            let path = safe_join(&target_root, &plan_for_task.path)?;
            let hash = download_blob_with_retry(
                &client,
                &reference,
                &plan_for_task.descriptor,
                &path,
                replace,
                tracker_callback,
                cancelled.clone(),
            )
            .await?;
            if blob_store {
                link_object_root(&root, &path, &hash, plan_for_task.descriptor.size);
            }
            let entry = FileEntry {
                path: plan_for_task.path.clone(),
                size: plan_for_task.descriptor.size,
                sha256: hash,
            };
            let layer = BundleLayer {
                path: plan_for_task.path,
                role: plan_for_task.role,
                media_type: plan_for_task.descriptor.media_type,
                digest: plan_for_task.descriptor.digest,
                size: plan_for_task.descriptor.size,
            };
            Ok((entry, layer))
        });
    }
    let mut first_error: Option<anyhow::Error> = None;
    while let Some(result) = set.join_next().await {
        match result {
            Ok(Ok((entry, layer))) => {
                tracker.complete(&entry.path, entry.size);
                files.push(entry);
                bundle_layers.push(layer);
            }
            Ok(Err(err)) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
                cancelled.store(true, Ordering::SeqCst);
                set.abort_all();
            }
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(anyhow::anyhow!("download task ended: {err}"));
                }
                cancelled.store(true, Ordering::SeqCst);
                set.abort_all();
            }
        }
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    bundle_layers.sort_by(|left, right| left.path.cmp(&right.path));
    tracker.report("", 0);
    let total_bytes: u64 = files.iter().map(|file| file.size).sum();
    let documentation = bundle_layers
        .iter()
        .filter(|layer| layer.role == "license")
        .map(|layer| layer.path.clone())
        .collect();
    let repo_meta = RepoMetadata {
        license: facts.license.clone(),
        license_source: facts.license_source.clone(),
        gated: Value::Bool(false),
        last_modified: String::new(),
        used_storage: 0,
        documentation,
        bundle: Some(BundleMetadata {
            format: facts.format.clone(),
            family: facts.family.clone(),
            parameters: facts.parameters.clone(),
            quantization: facts.quantization.clone(),
            context_length: facts.context_length,
            manifest_digest: resolved.digest.clone(),
            media_type: resolved.media_type.clone(),
            platform: resolved.platform.clone(),
            layers: bundle_layers,
        }),
    };
    let mut lock = Lock {
        id: item.id.clone(),
        repo: reference.item_repo(),
        repo_type: "ollama".to_string(),
        commit: resolved.digest.clone(),
        revision_requested: reference.tag.clone(),
        downloaded_at: archive::now_iso(),
        source_url: reference.source_url(),
        source_revision_url: reference.source_url(),
        target: item.target.clone(),
        total_bytes,
        files,
        selection: Some(json!({
            "variant": if resolved.platform.is_empty() {
                resolved.digest.clone()
            } else {
                resolved.platform.clone()
            }
        })),
        repo_meta: Some(repo_meta),
        piece_size: None,
        pieces: None,
        piece_protocol: None,
        info_dict: None,
    };
    if let Some(config) = trust_config {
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
    }
    lock.write(root)?;
    Ok(lock)
}

fn link_object_root(root: &Path, path: &Path, digest: &str, size: u64) {
    match blob::link_verified_target(root, path, digest, size) {
        Ok(true) => {}
        Ok(false) => debug!(
            path = %path.display(),
            "object store link unavailable; bundle file stays independent"
        ),
        Err(err) => warn!(
            path = %path.display(),
            "object store link failed: {err:#}"
        ),
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_blob_with_retry(
    client: &OciClient,
    reference: &Reference,
    descriptor: &Descriptor,
    target: &Path,
    force: bool,
    progress: ProgressFn,
    cancelled: Arc<AtomicBool>,
) -> Result<String> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match download_blob(
            client, reference, descriptor, target, force, &progress, &cancelled,
        )
        .await
        {
            Ok(hash) => return Ok(hash),
            Err(err) if attempt >= MAX_ATTEMPTS || cancelled.load(Ordering::SeqCst) => {
                return Err(err)
                    .with_context(|| format!("download of {} failed", descriptor.digest))
            }
            Err(err) => {
                debug!(
                    digest = %descriptor.digest,
                    attempt,
                    "blob download failed, retrying: {err:#}"
                );
                tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
            }
        }
    }
}

async fn download_blob(
    client: &OciClient,
    reference: &Reference,
    descriptor: &Descriptor,
    target: &Path,
    force: bool,
    progress: &ProgressFn,
    cancelled: &AtomicBool,
) -> Result<String> {
    let expected = blob::normalize_sha256(&descriptor.digest)
        .with_context(|| format!("invalid blob digest: {}", descriptor.digest))?;
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    if target.is_file() {
        let meta = tokio::fs::metadata(target).await?;
        if meta.len() == descriptor.size {
            let path = target.to_path_buf();
            let hash = tokio::task::spawn_blocking(move || hf::hash_file_sync(&path))
                .await
                .context("hash task")??;
            if hash.eq_ignore_ascii_case(&expected) {
                return Ok(hash);
            }
            if !force {
                bail!(
                    "{} exists but does not match {}: use update or force to replace it",
                    target.display(),
                    descriptor.digest
                );
            }
            tokio::fs::remove_file(target).await.ok();
        } else if !force {
            bail!(
                "{} has {} bytes instead of {}: use update or force to replace it",
                target.display(),
                meta.len(),
                descriptor.size
            );
        } else {
            tokio::fs::remove_file(target).await.ok();
        }
    }
    let part = hf::part_path(target);
    let mut offset = match tokio::fs::metadata(&part).await {
        Ok(meta) => meta.len(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(err) => return Err(err).with_context(|| format!("reading {}", part.display())),
    };
    if offset > descriptor.size {
        tokio::fs::write(&part, b"").await?;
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
                    path: target
                        .file_name()
                        .map(|value| value.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    bytes_done: checked,
                    bytes_total: offset,
                    files_done: 0,
                    files_total: 0,
                    phase: "hash",
                });
            }
        }
    }
    let url = reference.blob_url(&descriptor.digest)?;
    client.ensure_host(url.host_str())?;
    let scope = reference.scope();
    let mut request = client.request(reqwest::Method::GET, url.clone(), &scope, None);
    if offset > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
    }
    let mut response = request
        .send()
        .await
        .with_context(|| format!("blob request for {}", descriptor.digest))?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        client
            .authorize(
                &scope,
                response.headers().get(reqwest::header::WWW_AUTHENTICATE),
            )
            .await?;
        let mut retry = client.request(reqwest::Method::GET, url, &scope, None);
        if offset > 0 {
            retry = retry.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        response = retry
            .send()
            .await
            .context("blob request after authentication")?;
    }
    let status = response.status();
    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && offset == descriptor.size {
        return finish_blob(&part, target, descriptor, hasher, progress, cancelled).await;
    }
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        bail!(
            "blob {} failed: HTTP {} {}",
            descriptor.digest,
            status.as_u16(),
            truncate(&body, 200)
        );
    }
    if status == reqwest::StatusCode::PARTIAL_CONTENT {
        if let Some(value) = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
        {
            match content_range_start(value) {
                Some(start) if start == offset => {}
                Some(start) => bail!(
                    "{}: server responded from byte {start} instead of {offset}",
                    descriptor.digest
                ),
                None => debug!(header = value, "unrecognized Content-Range"),
            }
        }
    }
    let mut file = if status == reqwest::StatusCode::PARTIAL_CONTENT {
        tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part)
            .await
            .with_context(|| format!("opening {}", part.display()))?
    } else {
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
    let name = target
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    progress(FileProgress {
        path: name.clone(),
        bytes_done: written,
        bytes_total: descriptor.size,
        files_done: 0,
        files_total: 0,
        phase: "download",
    });
    while let Some(chunk) = response
        .chunk()
        .await
        .with_context(|| format!("reading blob {}", descriptor.digest))?
    {
        if cancelled.load(Ordering::SeqCst) {
            file.flush().await.ok();
            bail!("download canceled");
        }
        file.write_all(&chunk)
            .await
            .with_context(|| format!("writing {}", part.display()))?;
        hasher.update(&chunk);
        written += chunk.len() as u64;
        if written - last_report >= PROGRESS_STEP {
            last_report = written;
            progress(FileProgress {
                path: name.clone(),
                bytes_done: written,
                bytes_total: descriptor.size,
                files_done: 0,
                files_total: 0,
                phase: "download",
            });
        }
    }
    file.flush().await?;
    file.sync_all().await.ok();
    drop(file);
    if written != descriptor.size {
        bail!(
            "{}: received {} bytes instead of {}",
            descriptor.digest,
            written,
            descriptor.size
        );
    }
    finish_blob(&part, target, descriptor, hasher, progress, cancelled).await
}

async fn finish_blob(
    part: &Path,
    target: &Path,
    descriptor: &Descriptor,
    hasher: Sha256,
    progress: &ProgressFn,
    cancelled: &AtomicBool,
) -> Result<String> {
    if cancelled.load(Ordering::SeqCst) {
        bail!("download canceled");
    }
    let expected = blob::normalize_sha256(&descriptor.digest)
        .with_context(|| format!("invalid blob digest: {}", descriptor.digest))?;
    let hash: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if hash != expected {
        tokio::fs::remove_file(part).await.ok();
        bail!(
            "{} does not match its digest (found sha256:{hash})",
            descriptor.digest
        );
    }
    if target.exists() {
        tokio::fs::remove_file(target).await.ok();
    }
    tokio::fs::rename(part, target)
        .await
        .with_context(|| format!("publishing {}", target.display()))?;
    progress(FileProgress {
        path: target
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_default(),
        bytes_done: descriptor.size,
        bytes_total: descriptor.size,
        files_done: 0,
        files_total: 0,
        phase: "download",
    });
    Ok(hash)
}

fn content_range_start(value: &str) -> Option<u64> {
    let value = value.trim();
    let value = value.strip_prefix("bytes")?.trim();
    let (range, _) = value.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    start.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::net::SocketAddr;
    use tokio::io::AsyncReadExt as _;
    use tokio::net::TcpListener;

    type Reply = (u16, Vec<(String, String)>, Vec<u8>);

    /// Minimal HTTP/1.1 registry for the tests. Every request is answered by
    /// the closure; responses use `Connection: close`, which keeps the parsing
    /// trivial and deterministic.
    fn fake_registry<F>(handler: F) -> String
    where
        F: Fn(&str, &HashMap<String, String>, &str) -> Reply + Send + Sync + 'static,
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let served_base = base.clone();
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            let listener = TcpListener::from_std(listener).unwrap();
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let handler = handler.clone();
                let served_base = served_base.clone();
                tokio::spawn(async move {
                    let mut buffer = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let read = socket.read(&mut chunk).await.unwrap_or(0);
                        if read == 0 {
                            break;
                        }
                        buffer.extend_from_slice(&chunk[..read]);
                        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&buffer).to_string();
                    let mut lines = text.split("\r\n");
                    let request = lines.next().unwrap_or("");
                    let mut parts = request.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");
                    let mut headers = HashMap::new();
                    for line in lines {
                        if let Some((key, value)) = line.split_once(':') {
                            headers
                                .insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
                        }
                    }
                    let (status, extra, body) =
                        handler(&format!("{method} {path}"), &headers, &served_base);
                    let reason = match status {
                        200 => "OK",
                        206 => "Partial Content",
                        302 => "Found",
                        401 => "Unauthorized",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let mut response = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (key, value) in extra {
                        response.push_str(&format!("{key}: {value}\r\n"));
                    }
                    response.push_str("\r\n");
                    let mut bytes = response.into_bytes();
                    bytes.extend_from_slice(&body);
                    let _ = socket.write_all(&bytes).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    fn descriptor(media_type: &str, bytes: &[u8]) -> Descriptor {
        Descriptor {
            media_type: media_type.to_string(),
            digest: format!("sha256:{}", hex_sha256(bytes)),
            size: bytes.len() as u64,
            ..Descriptor::default()
        }
    }

    fn descriptor_json(descriptor: &Descriptor) -> Value {
        json!({
            "mediaType": descriptor.media_type,
            "digest": descriptor.digest,
            "size": descriptor.size,
        })
    }

    fn manifest_bytes(config: &Descriptor, layers: &[Descriptor]) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "mediaType": MANIFEST_MEDIA_TYPE,
            "config": descriptor_json(config),
            "layers": layers.iter().map(descriptor_json).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn digest_of(bytes: &[u8]) -> String {
        format!("sha256:{}", hex_sha256(bytes))
    }

    fn registry_config(base: &str) -> RegistryConfig {
        RegistryConfig {
            ollama_registry: base.to_string(),
            allow_private_registry: true,
            ..RegistryConfig::default()
        }
    }

    fn no_progress() -> ProgressFn {
        Arc::new(|_| {})
    }

    fn temp_root(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "arca-ollama-{}-{}-{}",
            std::process::id(),
            name,
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn bundle_item(mut item: ManifestItem) -> ManifestItem {
        item.repo = "ollama://library/demo".to_string();
        item.revision = Some("7b".to_string());
        item.target = "01_modelli/demo".to_string();
        item
    }

    #[tokio::test]
    async fn downloads_a_complete_bundle_and_preserves_the_manifest() {
        let config_bytes =
            br#"{"model_format":"gguf","model_family":"demo","license":"mit","model_info":{"demo.context_length":4096}}"#
                .to_vec();
        let model_bytes = b"GGUF fake weights".to_vec();
        let template_bytes = b"{{ .Prompt }}".to_vec();
        let config = descriptor(CONFIG_MEDIA_TYPE, &config_bytes);
        let model = descriptor("application/vnd.ollama.image.model", &model_bytes);
        let template = descriptor("application/vnd.ollama.image.template", &template_bytes);
        let child = manifest_bytes(&config, &[model.clone(), template.clone()]);
        let child_digest = digest_of(&child);
        let index = serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "mediaType": INDEX_MEDIA_TYPE,
            "manifests": [{
                "mediaType": MANIFEST_MEDIA_TYPE,
                "digest": child_digest,
                "size": child.len(),
                "platform": {"os": "linux", "architecture": "amd64"},
            }],
        }))
        .unwrap();
        let index_digest = digest_of(&index);
        let index_server = index.clone();
        let child_server = child.clone();
        let child_digest_server = child_digest.clone();
        let config_bytes_server = config_bytes.clone();
        let model_bytes_server = model_bytes.clone();
        let template_bytes_server = template_bytes.clone();
        let config_digest = config.digest.clone();
        let model_digest = model.digest.clone();
        let template_digest = template.digest.clone();
        let base = fake_registry(move |request, _headers, _base| {
            if request.ends_with("/manifests/7b") {
                return (
                    200,
                    vec![("Docker-Content-Digest".to_string(), index_digest.clone())],
                    index_server.clone(),
                );
            }
            if request.ends_with(&format!("/manifests/{child_digest_server}")) {
                return (
                    200,
                    vec![(
                        "Docker-Content-Digest".to_string(),
                        child_digest_server.clone(),
                    )],
                    child_server.clone(),
                );
            }
            if request.ends_with(&format!("/blobs/{config_digest}")) {
                return (200, Vec::new(), config_bytes_server.clone());
            }
            if request.ends_with(&format!("/blobs/{model_digest}")) {
                return (200, Vec::new(), model_bytes_server.clone());
            }
            if request.ends_with(&format!("/blobs/{template_digest}")) {
                return (200, Vec::new(), template_bytes_server.clone());
            }
            (404, Vec::new(), Vec::new())
        });
        let root = temp_root("bundle");
        let config = registry_config(&base);
        let lock = download_bundle(
            &config,
            &bundle_item(item("demo")),
            &root,
            None,
            false,
            2,
            0,
            Arc::new(AtomicBool::new(false)),
            no_progress(),
            false,
            None,
        )
        .await
        .unwrap();
        assert_eq!(lock.repo, "ollama://library/demo");
        assert_eq!(lock.repo_type, "ollama");
        assert_eq!(lock.commit, child_digest);
        assert_eq!(lock.revision_requested, "7b");
        let target = root.join("01_modelli/demo");
        assert_eq!(std::fs::read(target.join("manifest.json")).unwrap(), child);
        assert_eq!(
            std::fs::read(target.join("model.gguf")).unwrap(),
            model_bytes
        );
        assert_eq!(
            std::fs::read(target.join("template")).unwrap(),
            template_bytes
        );
        let paths: Vec<&str> = lock.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["config.json", "manifest.json", "model.gguf", "template"]
        );
        let meta = lock.repo_meta.expect("bundle metadata");
        let bundle = meta.bundle.expect("bundle facts");
        assert_eq!(bundle.manifest_digest, child_digest);
        assert_eq!(bundle.format, "gguf");
        assert_eq!(bundle.family, "demo");
        assert_eq!(bundle.context_length, Some(4096));
        assert_eq!(
            bundle
                .layers
                .iter()
                .find(|layer| layer.path == "model.gguf")
                .map(|layer| layer.role.as_str()),
            Some("weights")
        );
        assert_eq!(meta.license, "mit");
    }

    #[tokio::test]
    async fn a_wrong_manifest_digest_header_is_rejected() {
        let child = manifest_bytes(
            &descriptor(CONFIG_MEDIA_TYPE, b"{}"),
            &[descriptor("application/vnd.ollama.image.model", b"weights")],
        );
        let base = fake_registry(move |_request, _headers, _base| {
            (
                200,
                vec![(
                    "Docker-Content-Digest".to_string(),
                    "sha256:0000".to_string(),
                )],
                child.clone(),
            )
        });
        let config = registry_config(&base);
        let err = inspect_item(&config, &bundle_item(item("demo")))
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("digest mismatch"), "{err:#}");
    }

    #[tokio::test]
    async fn resumes_a_partial_blob_with_a_range_request() {
        let config_bytes = b"{}".to_vec();
        let weights = b"abcdefghij".to_vec();
        let config = descriptor(CONFIG_MEDIA_TYPE, &config_bytes);
        let model = descriptor("application/vnd.ollama.image.model", &weights);
        let child = manifest_bytes(&config, std::slice::from_ref(&model));
        let child_digest = digest_of(&child);
        let expected_total = (config_bytes.len() + weights.len() + child.len()) as u64;
        let child_server = child.clone();
        let child_digest_server = child_digest.clone();
        let config_bytes_server = config_bytes.clone();
        let config_digest = config.digest.clone();
        let model_digest = model.digest.clone();
        let base = fake_registry(move |request, headers, _base| {
            if request.contains("/manifests/7b") {
                return (
                    200,
                    vec![(
                        "Docker-Content-Digest".to_string(),
                        child_digest_server.clone(),
                    )],
                    child_server.clone(),
                );
            }
            if request.ends_with(&format!("/blobs/{config_digest}")) {
                return (200, Vec::new(), config_bytes_server.clone());
            }
            if request.ends_with(&format!("/blobs/{model_digest}")) {
                assert_eq!(
                    headers.get("range").map(String::as_str),
                    Some("bytes=4-"),
                    "the client must resume from the part file"
                );
                return (
                    206,
                    vec![("Content-Range".to_string(), "bytes 4-9/10".to_string())],
                    b"efghij".to_vec(),
                );
            }
            (404, Vec::new(), Vec::new())
        });
        let root = temp_root("range");
        let target = root.join("01_modelli/demo");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("model.gguf.arca-part"), b"abcd").unwrap();
        let config = registry_config(&base);
        let lock = download_bundle(
            &config,
            &bundle_item(item("demo")),
            &root,
            None,
            false,
            1,
            0,
            Arc::new(AtomicBool::new(false)),
            no_progress(),
            false,
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            std::fs::read(root.join("01_modelli/demo/model.gguf")).unwrap(),
            weights
        );
        assert_eq!(lock.total_bytes, expected_total);
    }

    #[tokio::test]
    async fn follows_a_bearer_challenge_for_private_registries() {
        let config_bytes = b"{}".to_vec();
        let config = descriptor(CONFIG_MEDIA_TYPE, &config_bytes);
        let child = manifest_bytes(
            &config,
            &[descriptor("application/vnd.ollama.image.model", b"weights")],
        );
        let child_digest = digest_of(&child);
        let child_server = child.clone();
        let child_digest_server = child_digest.clone();
        let config_bytes_server = config_bytes.clone();
        let config_digest = config.digest.clone();
        let base = fake_registry(move |request, headers, base| {
            if request.starts_with("GET /token") {
                return (
                    200,
                    vec![("Content-Type".to_string(), "application/json".to_string())],
                    br#"{"token":"test-token"}"#.to_vec(),
                );
            }
            if headers.get("authorization").map(String::as_str) != Some("Bearer test-token") {
                return (
                    401,
                    vec![(
                        "WWW-Authenticate".to_string(),
                        format!(
                            "Bearer realm=\"{base}/token\",service=\"fake\",scope=\"repository:library/demo:pull\""
                        ),
                    )],
                    Vec::new(),
                );
            }
            if request.contains("/manifests/7b") {
                return (
                    200,
                    vec![(
                        "Docker-Content-Digest".to_string(),
                        child_digest_server.clone(),
                    )],
                    child_server.clone(),
                );
            }
            if request.ends_with(&format!("/blobs/{config_digest}")) {
                return (200, Vec::new(), config_bytes_server.clone());
            }
            (404, Vec::new(), Vec::new())
        });
        let config = registry_config(&base);
        let reference = reference_for_item(&config, &bundle_item(item("demo"))).unwrap();
        let client = OciClient::new(&config).unwrap();
        let manifest = client
            .fetch_manifest(&reference, "7b", &reference.scope())
            .await
            .unwrap();
        assert_eq!(manifest.digest, child_digest);
        assert_eq!(
            client.token_for(&reference.scope()).as_deref(),
            Some("test-token")
        );
    }

    #[tokio::test]
    async fn refuses_redirects_to_unknown_hosts() {
        let base = fake_registry(|_request, _headers, _base| {
            (
                302,
                vec![(
                    "Location".to_string(),
                    "http://example.com/manifest".to_string(),
                )],
                Vec::new(),
            )
        });
        let config = registry_config(&base);
        let err = inspect_item(&config, &bundle_item(item("demo")))
            .await
            .unwrap_err();
        let text = format!("{err:#}").to_ascii_lowercase();
        assert!(
            text.contains("redirect") || text.contains("allowlist"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn follows_a_blob_redirect_to_allowed_storage() {
        let blob_bytes = b"redirected layer bytes".to_vec();
        let blob_digest = digest_of(&blob_bytes);
        let storage_base = fake_registry({
            let blob_bytes = blob_bytes.clone();
            move |_request, _headers, _base| (200, Vec::new(), blob_bytes.clone())
        });
        let registry_base = fake_registry({
            let storage_base = storage_base.clone();
            let blob_digest = blob_digest.clone();
            move |request, _headers, _base| {
                if request.contains(&format!("/blobs/{blob_digest}")) {
                    (
                        302,
                        vec![(
                            "Location".to_string(),
                            format!("{storage_base}/storage/{blob_digest}"),
                        )],
                        Vec::new(),
                    )
                } else {
                    (404, Vec::new(), Vec::new())
                }
            }
        });
        let config = registry_config(&registry_base);
        let reference = reference_for_item(&config, &bundle_item(item("demo"))).expect("reference");
        let client = OciClient::new(&config).unwrap();
        let layer = Descriptor {
            media_type: "application/vnd.ollama.image.model".to_string(),
            digest: blob_digest,
            size: blob_bytes.len() as u64,
            ..Descriptor::default()
        };
        let fetched = client
            .fetch_blob(&reference, &layer, 1024, &reference.scope())
            .await
            .expect("redirected blob");
        assert_eq!(fetched, blob_bytes);
    }

    #[test]
    fn redirect_policy_allows_public_https_and_blocks_unsafe_targets() {
        let url = |value: &str| reqwest::Url::parse(value).unwrap();
        let extra = vec!["127.0.0.1".to_string()];
        assert!(redirect_allowed(
            &url("https://dd20bb891979d25aebc8bec07b2b3bbc.r2.cloudflarestorage.com/ollama/blob"),
            &[],
            false
        ));
        assert!(redirect_allowed(
            &url("https://example.com/manifest"),
            &[],
            false
        ));
        assert!(!redirect_allowed(
            &url("https://127.0.0.1/manifest"),
            &extra,
            false
        ));
        assert!(!redirect_allowed(
            &url("https://localhost/manifest"),
            &[],
            false
        ));
        assert!(!redirect_allowed(
            &url("http://127.0.0.1:9000/manifest"),
            &extra,
            false
        ));
        assert!(redirect_allowed(
            &url("http://127.0.0.1:9000/manifest"),
            &extra,
            true
        ));
        assert!(!redirect_allowed(
            &url("http://example.com/manifest"),
            &[],
            true
        ));
        assert!(!redirect_allowed(
            &url("ftp://example.com/manifest"),
            &[],
            false
        ));
    }

    #[tokio::test]
    async fn private_hosts_require_an_explicit_opt_in() {
        let base = fake_registry(|_request, _headers, _base| (404, Vec::new(), Vec::new()));
        let config = RegistryConfig {
            ollama_registry: base,
            ..RegistryConfig::default()
        };
        let err = inspect_item(&config, &bundle_item(item("demo")))
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("not allowlisted"), "{err:#}");
    }

    #[test]
    fn parses_every_documented_reference_form() {
        let cases = [
            (
                "https://ollama.com/library/qwen2.5-coder:7b",
                "registry.ollama.ai",
                "library/qwen2.5-coder",
                "7b",
            ),
            (
                "ollama://qwen2.5-coder:7b",
                "registry.ollama.ai",
                "library/qwen2.5-coder",
                "7b",
            ),
            (
                "qwen2.5-coder:7b",
                "registry.ollama.ai",
                "library/qwen2.5-coder",
                "7b",
            ),
            (
                "https://registry.ollama.ai/v2/library/qwen2.5-coder/manifests/7b",
                "registry.ollama.ai",
                "library/qwen2.5-coder",
                "7b",
            ),
            (
                "ollama://library/qwen2.5-coder",
                "registry.ollama.ai",
                "library/qwen2.5-coder",
                "latest",
            ),
        ];
        for (input, registry, repository, tag) in cases {
            let parsed = parse_reference(input).unwrap();
            assert_eq!(parsed.registry, registry, "{input}");
            assert_eq!(parsed.repository, repository, "{input}");
            assert_eq!(parsed.tag, tag, "{input}");
            assert_eq!(parsed.item_repo(), format!("ollama://{repository}"));
        }
    }

    #[test]
    fn rejects_unsafe_references() {
        for input in [
            "ollama://../etc",
            "ollama://library/name:na me",
            "ollama://library/name:",
            "ollama:///",
        ] {
            assert!(parse_reference(input).is_err(), "{input}");
        }
    }

    #[test]
    fn allowlist_blocks_private_and_unknown_hosts() {
        assert!(host_allowed("ollama.com", &[], false));
        assert!(host_allowed("registry.ollama.ai", &[], false));
        assert!(!host_allowed("127.0.0.1", &[], false));
        assert!(!host_allowed("localhost", &[], false));
        assert!(!host_allowed("example.com", &[], false));
        assert!(host_allowed("127.0.0.1", &[], true));
        assert!(host_allowed(
            "example.com",
            &["example.com".to_string()],
            false
        ));
    }

    #[test]
    fn parses_bearer_challenge_fields() {
        let challenge = parse_challenge(
            r#"Bearer realm="https://auth.example/token",service="registry",scope="repository:library/demo:pull""#,
        )
        .unwrap();
        assert_eq!(challenge.realm, "https://auth.example/token");
        assert_eq!(challenge.service, "registry");
        assert_eq!(challenge.scope, "repository:library/demo:pull");
    }

    #[test]
    fn selects_a_platform_or_an_explicit_digest() {
        let entries = vec![
            Descriptor {
                digest: "sha256:aa".to_string(),
                platform: Some(Platform {
                    os: "linux".to_string(),
                    architecture: "arm64".to_string(),
                    ..Platform::default()
                }),
                ..Descriptor::default()
            },
            Descriptor {
                digest: "sha256:bb".to_string(),
                platform: Some(Platform {
                    os: "linux".to_string(),
                    architecture: "amd64".to_string(),
                    ..Platform::default()
                }),
                ..Descriptor::default()
            },
        ];
        assert_eq!(select_variant(&entries, "").unwrap().digest, "sha256:bb");
        assert_eq!(
            select_variant(&entries, "linux/arm64").unwrap().digest,
            "sha256:aa"
        );
        assert!(select_variant(&entries, "windows/amd64").is_err());
    }

    #[test]
    fn layer_names_are_stable_and_do_not_collide() {
        let mut used = HashSet::new();
        assert_eq!(
            layer_path(
                "weights",
                "application/vnd.ollama.image.model",
                0,
                &mut used
            ),
            "model.gguf"
        );
        assert_eq!(
            layer_path(
                "weights",
                "application/vnd.ollama.image.model",
                1,
                &mut used
            ),
            "model-2.gguf"
        );
        assert_eq!(
            layer_path(
                "template",
                "application/vnd.ollama.image.template",
                2,
                &mut used
            ),
            "template"
        );
        assert_eq!(
            layer_path("other", "application/octet-stream", 3, &mut used),
            "layer-4.bin"
        );
    }

    #[test]
    fn extracts_bundle_metadata_from_the_config_layer() {
        let config = br#"{
            "model_format": "gguf",
            "model_family": "qwen2",
            "model_type": "7.6B",
            "license": "apache-2.0",
            "model_info": {
                "general.architecture": "qwen2",
                "general.parameter_count": 7616000000,
                "qwen2.context_length": 32768
            }
        }"#;
        let facts = parse_config(
            config,
            "qwen2.5-coder:7b-instruct-q4_K_M",
            &[Descriptor {
                media_type: "application/vnd.ollama.image.model".to_string(),
                ..Descriptor::default()
            }],
        );
        assert_eq!(facts.format, "gguf");
        assert_eq!(facts.family, "qwen2");
        assert_eq!(facts.parameters, "7.6B");
        assert_eq!(facts.quantization, "Q4_K_M");
        assert_eq!(facts.context_length, Some(32768));
        assert_eq!(facts.license, "apache-2.0");
    }

    #[test]
    fn detects_a_license_from_the_license_layer() {
        assert_eq!(
            license_from_text("Apache License\nVersion 2.0"),
            "Apache-2.0"
        );
        assert_eq!(license_from_text("MIT License"), "MIT");
        assert_eq!(
            license_from_text("GNU GENERAL PUBLIC LICENSE Version 3"),
            "GPL-3.0"
        );
        assert_eq!(
            license_from_text("LLAMA 3.2 COMMUNITY LICENSE AGREEMENT\nLlama 3.2 Version"),
            "Llama 3.2 Community License"
        );
        assert_eq!(
            license_from_text("Llama Community License"),
            "Llama Community License"
        );
        assert_eq!(license_from_text("something else"), "");
    }

    #[test]
    fn reference_for_item_uses_the_configured_registry() {
        let config = RegistryConfig {
            ollama_registry: "http://127.0.0.1:5000".to_string(),
            allow_private_registry: true,
            ..RegistryConfig::default()
        };
        let mut item = item("demo");
        item.repo = "ollama://library/demo".to_string();
        item.revision = Some("7b".to_string());
        let reference = reference_for_item(&config, &item).unwrap();
        assert_eq!(reference.registry, "127.0.0.1:5000");
        assert_eq!(reference.repository, "library/demo");
        assert_eq!(reference.tag, "7b");
    }

    fn item(id: &str) -> ManifestItem {
        ManifestItem {
            id: id.to_string(),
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
            target: format!("01_modelli/{id}"),
            revision: Some("latest".to_string()),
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

    #[test]
    fn config_facts_fall_back_to_the_tag() {
        let facts = parse_config(b"not json", "demo:7b-instruct-q4_K_M", &[]);
        assert_eq!(facts.parameters, "7B");
        assert_eq!(facts.quantization, "Q4_K_M");
    }
}
