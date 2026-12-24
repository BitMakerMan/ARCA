use crate::archive::safe_relative;
use crate::config::Config;
use crate::control::Control;
use crate::index::{ArchiveIndex, FileEntry, Item};
use crate::jobs::JobManager;
use axum::{
    body::{to_bytes, Body},
    extract::{ConnectInfo, Path, Query, Request, State},
    http::{header, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::RwLock;
use tower::ServiceExt;
use tower_http::{services::ServeFile, trace::TraceLayer};
use tracing::warn;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub config_path: std::path::PathBuf,
    pub index: Arc<RwLock<Arc<ArchiveIndex>>>,
    pub control: Arc<RwLock<Control>>,
    pub jobs: Arc<JobManager>,
    pub token: Arc<String>,
    pub started: Instant,
    /// Serializes manifest changes: preview and apply must not overlap,
    /// even with multiple admin tabs open.
    pub manifest_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes configuration edits so two admin tabs cannot replace the
    /// same file from the same base hash.
    pub config_lock: Arc<tokio::sync::Mutex<()>>,
}

fn item_public(state: &AppState, item: &Item) -> bool {
    let volume = state.config.volume(&item.volume);
    let volume_root = volume.map(|volume| volume.root.as_path());
    let lock =
        volume_root.and_then(|root| crate::archive::Lock::load(root, &item.id).ok().flatten());
    let manifest_item = volume_root.and_then(|root| {
        crate::archive::Manifest::load(root)
            .ok()
            .and_then(|manifest| {
                manifest
                    .items
                    .into_iter()
                    .find(|manifest_item| manifest_item.id == item.id)
            })
    });
    crate::trust::public_visible(
        &state.config,
        volume_root,
        lock.as_ref(),
        manifest_item.as_ref(),
        &item.id,
    )
}

fn item_trust_sidecar(state: &AppState, item: &Item) -> Option<crate::trust::LockSidecar> {
    let volume = state.config.volume(&item.volume)?;
    crate::trust::read_lock_sidecar(&volume.root, &item.id)
        .ok()
        .flatten()
}

fn item_trust_status(state: &AppState, item: &Item) -> crate::trust::ItemTrustStatus {
    let volume = state.config.volume(&item.volume);
    let volume_root = volume.map(|volume| volume.root.as_path());
    let lock =
        volume_root.and_then(|root| crate::archive::Lock::load(root, &item.id).ok().flatten());
    let manifest_item = volume_root.and_then(|root| {
        crate::archive::Manifest::load(root)
            .ok()
            .and_then(|manifest| {
                manifest
                    .items
                    .into_iter()
                    .find(|manifest_item| manifest_item.id == item.id)
            })
    });
    crate::trust::evaluate_item_status_for_config(
        &state.config,
        volume_root,
        lock.as_ref(),
        manifest_item.as_ref(),
        &item.id,
        crate::trust::TrustScope::Serving,
        false,
    )
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index_page))
        .route("/health", get(health))
        .route("/api/catalog", get(catalog))
        .route("/api/items/{id}", get(item_detail))
        .route("/api/docs/{id}", get(public_doc))
        .nest("/api/admin", crate::admin::router())
        .route(
            "/api/models/{*rest}",
            get(hf_model_get).post(hf_model_paths_info),
        )
        .route(
            "/api/datasets/{*rest}",
            get(hf_dataset_get).post(hf_dataset_paths_info),
        )
        .route("/files/{id}/{*path}", get(serve_file))
        .route("/zip/{id}", get(download_zip))
        .route("/v2", get(oci_version))
        .route("/v2/", get(oci_version))
        .route("/v2/{*rest}", get(oci_get))
        .fallback(fallback)
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .layer(
            TraceLayer::new_for_http().make_span_with(|req: &axum::http::Request<Body>| {
                tracing::info_span!("http", method = %req.method(), path = %req.uri().path())
            }),
        )
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Baseline browser-hardening headers for every response. CSP is added by the
/// index page (nonce) and the file routes (sandbox); a global CSP would either
/// block the embedded UI or weaken its nonce policy.
async fn security_headers(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    headers.insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    if path.starts_with("/api/admin") {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    // Archived files may be HTML/SVG. Keep them displayable as media, but a
    // document opened from the archive must not run script in the Arca origin.
    if path.starts_with("/files/")
        || path.starts_with("/api/models/")
        || path.starts_with("/api/datasets/")
    {
        headers.insert(
            HeaderName::from_static("content-security-policy"),
            HeaderValue::from_static("sandbox; default-src 'none'"),
        );
    }
    response
}

async fn auth(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    let admin_path = path.starts_with("/api/admin");

    if admin_path {
        if !state.config.admin_enabled() {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": "admin console disabled: non-local listen address without an admin token"
                })),
            )
                .into_response();
        }
        let admin_token = state.config.admin_token();
        if !admin_token.is_empty() {
            let supplied = req
                .headers()
                .get("x-arca-admin")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("");
            if !secret_eq(supplied, admin_token) {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({
                        "error": "missing or invalid admin token",
                        "admin_token_required": true
                    })),
                )
                    .into_response();
            }
        } else if !peer.ip().is_loopback() {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": "without an admin token the admin console is accessible only from localhost"
                })),
            )
                .into_response();
        } else {
            // A loopback peer is not enough: DNS rebinding makes a browser
            // connect to 127.0.0.1 while sending the attacker's Host. Without
            // a token, only a loopback Host keeps the admin console local.
            let host = req
                .headers()
                .get(header::HOST)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
                .or_else(|| req.uri().authority().map(|authority| authority.to_string()));
            if let Some(host) = host {
                if !is_loopback_host(&host) {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({
                            "error": "without an admin token the admin console requires a loopback Host"
                        })),
                    )
                        .into_response();
                }
            }
        }

        if !matches!(req.method().as_str(), "GET" | "HEAD") {
            if let Some(origin) = req
                .headers()
                .get(header::ORIGIN)
                .and_then(|value| value.to_str().ok())
            {
                let host = req
                    .headers()
                    .get(header::HOST)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("");
                let allowed =
                    origin == format!("http://{host}") || origin == format!("https://{host}");
                if !allowed {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({ "error": "origin not allowed for admin" })),
                    )
                        .into_response();
                }
            }
        }
    }

    // Registry version discovery is anonymous by design, like the OCI
    // specification's `/v2/` endpoint. Manifests and blobs keep the normal
    // token check.
    if path == "/" || path == "/health" || path == "/v2" || path == "/v2/" {
        return next.run(req).await;
    }
    if state.token.is_empty() {
        return next.run(req).await;
    }

    let header_ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| secret_eq(t, state.token.as_str()))
        .unwrap_or(false);

    let query_ok = req
        .uri()
        .query()
        .map(|q| {
            q.split('&').any(|part| {
                let mut it = part.splitn(2, '=');
                if it.next() != Some("token") {
                    return false;
                }
                it.next()
                    .map(|v| {
                        secret_eq(
                            percent_decode_str(v).decode_utf8_lossy().as_ref(),
                            state.token.as_str(),
                        )
                    })
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);

    if header_ok || query_ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({ "error": "missing or invalid token" })),
        )
            .into_response()
    }
}

fn secret_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    // Do not return early on a length mismatch: keep the loop and fold the
    // lengths into the accumulator so the comparison does not branch on the
    // secret. The loop still runs for max(len) bytes, which is unavoidable
    // without keyed hashing; token length is not treated as secret.
    let mut diff = left.len() ^ right.len();
    let max = left.len().max(right.len());
    for index in 0..max {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        diff |= usize::from(a ^ b);
    }
    diff == 0
}

fn is_loopback_host(raw: &str) -> bool {
    let host = raw.trim();
    if host.is_empty() {
        return false;
    }
    let host = if let Some(rest) = host.strip_prefix('[') {
        match rest.split_once(']') {
            Some((host, _)) => host,
            None => return false,
        }
    } else if host.matches(':').count() == 1 {
        match host.split_once(':') {
            Some((host, port)) if port.chars().all(|ch| ch.is_ascii_digit()) => host,
            _ => host,
        }
    } else {
        host
    };
    let host = host.trim_end_matches('.');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

fn csp_nonce() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable");
    let mut nonce = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(nonce, "{byte:02x}");
    }
    nonce
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let index = state.index.read().await.clone();
    Json(json!({
        "status": "ok",
        "product": "Arca",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started.elapsed().as_secs(),
        "generated_at": index.generated_at,
        "items": index.items.len(),
        "complete": index.complete_count(),
        "bytes": index.total_bytes_complete(),
        "auth_required": !state.token.is_empty(),
        "admin_enabled": state.config.admin_enabled(),
        "hf_compatible": true,
    }))
}

async fn oci_version() -> Response {
    crate::oci::version_response()
}

async fn oci_get(
    State(state): State<AppState>,
    Path(rest): Path<String>,
    req: Request,
) -> Response {
    let index = state.index.read().await.clone();
    let mut filtered = (*index).clone();
    filtered.items.retain(|item| item_public(&state, item));
    crate::oci::handle(&state.config, &filtered, &rest, req).await
}

#[derive(Debug, Default, Deserialize)]
struct CatalogQuery {
    #[serde(default)]
    full: bool,
    #[serde(default)]
    complete: Option<bool>,
    #[serde(default)]
    kind: Option<String>,
    /// UI language for published documentation metadata. Readers fall back
    /// to English, then to any published variant.
    #[serde(default)]
    lang: Option<String>,
}

async fn catalog(
    State(state): State<AppState>,
    Query(query): Query<CatalogQuery>,
) -> impl IntoResponse {
    let index = state.index.read().await.clone();
    let lang = query.lang.as_deref().unwrap_or("en");
    let mut items = index
        .items
        .clone()
        .into_iter()
        .filter(|item| item_public(&state, item))
        .collect::<Vec<_>>();
    if let Some(complete) = query.complete {
        items.retain(|i| i.complete == complete);
    }
    if let Some(kind) = &query.kind {
        items.retain(|i| i.kind.eq_ignore_ascii_case(kind));
    }
    let visible_total = items.len();
    let visible_complete = items.iter().filter(|item| item.complete).count();
    let visible_bytes: u64 = items
        .iter()
        .filter(|item| item.complete)
        .map(|item| item.size_bytes)
        .sum();
    let mut volumes = index.volumes.clone();
    for volume in &mut volumes {
        volume.items = items.iter().filter(|item| item.volume == volume.id).count();
        volume.complete = items
            .iter()
            .filter(|item| item.volume == volume.id && item.complete)
            .count();
    }
    let items: Vec<Value> = items
        .into_iter()
        .map(|mut item| {
            if !query.full {
                item.files.clear();
            }
            let mut value = serde_json::to_value(&item).unwrap_or_else(|_| json!({}));
            if let Some(docs) = crate::docs::catalog_metadata(&state.config, &item.id, lang) {
                value["docs"] = docs;
            }
            value
        })
        .collect();
    Json(json!({
        "schema": index.schema,
        "generated_at": index.generated_at,
        "volumes": volumes,
        "items": items,
        "totals": {
            "items": visible_total,
            "complete": visible_complete,
            "bytes_complete": visible_bytes,
        }
    }))
}

async fn item_detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DocQuery>,
) -> Response {
    let index = state.index.read().await.clone();
    match index.items.iter().find(|i| i.id == id) {
        Some(item) if item_public(&state, item) => {
            let mut value = serde_json::to_value(item).unwrap_or_else(|_| json!({}));
            let status = item_trust_status(&state, item);
            let mut trust =
                serde_json::to_value(&status).unwrap_or_else(|_| json!({ "state": status.state }));
            if let Some(sidecar) = item_trust_sidecar(&state, item) {
                if let Ok(sidecar_value) = serde_json::to_value(&sidecar) {
                    trust["sidecar"] = sidecar_value;
                }
            }
            value["trust"] = trust;
            if let Some(docs) = crate::docs::catalog_metadata(
                &state.config,
                &item.id,
                query.lang.as_deref().unwrap_or("en"),
            ) {
                value["docs"] = docs;
            }
            Json(value).into_response()
        }
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "item not found", "id": id })),
        )
            .into_response(),
    }
}

async fn public_doc(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DocQuery>,
) -> Response {
    let lang = query.lang.as_deref().unwrap_or("en");
    let index = state.index.read().await.clone();
    if let Some(item) = index.items.iter().find(|item| item.id == id) {
        if !item_public(&state, item) {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "documentation not available", "id": id })),
            )
                .into_response();
        }
    }
    match crate::docs::get_doc_in(&state.config, &id, lang) {
        Some(doc) => Json(doc).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "documentation not available", "id": id })),
        )
            .into_response(),
    }
}

#[derive(Debug, serde::Deserialize)]
struct DocQuery {
    lang: Option<String>,
}

async fn serve_file(
    State(state): State<AppState>,
    Path((id, raw_path)): Path<(String, String)>,
    req: Request,
) -> Response {
    let index = state.index.read().await.clone();
    let Some(item) = index.items.iter().find(|i| i.id == id) else {
        return error_response(StatusCode::NOT_FOUND, "item not found");
    };
    if !item_public(&state, item) {
        return error_response(StatusCode::NOT_FOUND, "item not found");
    }
    if !item.complete {
        return error_response(StatusCode::CONFLICT, "item not yet complete");
    }
    let Some(rel) = normalize_rel(&raw_path) else {
        return error_response(StatusCode::BAD_REQUEST, "invalid path");
    };
    serve_item_path(&state, item, rel, req).await
}

fn zip_build_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// A ZIP is a convenience export for git items only: these are source trees,
/// not multi-gigabyte weight files. The archive is generated once per release
/// and cached under `state/zips/<item>/<revision>.zip`; a newer revision
/// replaces the old cache entry. Every member is canonicalised and must stay
/// inside the item target, and its size must still match the lock.
async fn download_zip(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let index = state.index.read().await.clone();
    let Some(item) = index.items.iter().find(|item| item.id == id) else {
        return error_response(StatusCode::NOT_FOUND, "item not found");
    };
    if !item_public(&state, item) {
        return error_response(StatusCode::NOT_FOUND, "item not found");
    }
    if !item.kind.eq_ignore_ascii_case("git") {
        return error_response(
            StatusCode::BAD_REQUEST,
            "ZIP download is available only for git items",
        );
    }
    if !item.complete {
        return error_response(StatusCode::CONFLICT, "item not yet complete");
    }
    if item.files.is_empty() {
        return error_response(StatusCode::CONFLICT, "item has no files");
    }
    let Some(volume) = state.config.volume(&item.volume) else {
        return error_response(StatusCode::INTERNAL_SERVER_ERROR, "volume not configured");
    };

    let revision = short_hash(&item.revision);
    let cache_dir = state.config.state_dir().join("zips").join(&item.id);
    let zip_path = cache_dir.join(format!("{revision}.zip"));
    let ready = std::fs::metadata(&zip_path)
        .map(|meta| meta.is_file() && meta.len() > 0)
        .unwrap_or(false);
    if !ready {
        let _guard = zip_build_lock().lock().await;
        let ready_now = std::fs::metadata(&zip_path)
            .map(|meta| meta.is_file() && meta.len() > 0)
            .unwrap_or(false);
        if !ready_now {
            let source = volume.root.join(&item.target);
            let files = item.files.clone();
            let out = zip_path.clone();
            let built =
                tokio::task::spawn_blocking(move || build_git_zip(&source, &files, &out)).await;
            match built {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    warn!(item = %item.id, "cannot build ZIP: {err:#}");
                    return error_response(StatusCode::INTERNAL_SERVER_ERROR, "cannot build ZIP");
                }
                Err(err) => {
                    warn!(item = %item.id, "ZIP task failed: {err}");
                    return error_response(StatusCode::INTERNAL_SERVER_ERROR, "cannot build ZIP");
                }
            }
        }
    }

    let file_name = format!("arcad-{}-{revision}.zip", item.id);
    match ServeFile::new(zip_path).oneshot(req).await {
        Ok(resp) => {
            let (mut parts, body) = resp.into_parts();
            if let Ok(value) =
                HeaderValue::from_str(&format!("attachment; filename=\"{file_name}\""))
            {
                parts.headers.insert(header::CONTENT_DISPOSITION, value);
            }
            if let Ok(value) = HeaderValue::from_str(&item.id) {
                parts.headers.insert("x-arca-item", value);
            }
            if !item.revision.is_empty() {
                if let Ok(value) = HeaderValue::from_str(&item.revision) {
                    parts.headers.insert("x-repo-commit", value);
                }
            }
            Response::from_parts(parts, Body::new(body))
        }
        Err(err) => {
            warn!(item = %item.id, "cannot send ZIP: {err}");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "error reading ZIP")
        }
    }
}

fn short_hash(value: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    hex::encode(&hasher.finalize()[..8])
}

fn build_git_zip(source: &FsPath, files: &[FileEntry], out: &FsPath) -> anyhow::Result<()> {
    use anyhow::{bail, Context};

    let root = std::fs::canonicalize(source)
        .with_context(|| format!("cannot access {}", source.display()))?;
    if !root.is_dir() {
        bail!("item target is not a directory");
    }
    let parent = out.parent().context("ZIP path has no parent")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("cannot create {}", parent.display()))?;
    let tmp = out.with_extension("part");
    let result = (|| -> anyhow::Result<()> {
        let file = std::fs::File::create(&tmp)
            .with_context(|| format!("cannot create {}", tmp.display()))?;
        let mut writer = zip::ZipWriter::new(std::io::BufWriter::new(file));
        for entry in files {
            let rel = FsPath::new(&entry.path);
            if !safe_relative(rel) {
                bail!("unsafe path in lock: {}", entry.path);
            }
            let full = root.join(rel);
            let resolved = std::fs::canonicalize(&full)
                .with_context(|| format!("cannot access {}", entry.path))?;
            if !resolved.starts_with(&root) {
                bail!("path escapes the item target: {}", entry.path);
            }
            let meta = std::fs::metadata(&resolved)
                .with_context(|| format!("cannot stat {}", entry.path))?;
            if !meta.is_file() {
                bail!("not a regular file: {}", entry.path);
            }
            if meta.len() != entry.size {
                bail!(
                    "file changed on disk: {} (lock {}, disk {})",
                    entry.path,
                    entry.size,
                    meta.len()
                );
            }
            let mut input = std::fs::File::open(&resolved)
                .with_context(|| format!("cannot open {}", entry.path))?;
            // Only large members switch to ZIP64, keeping the archive readable
            // by older extractors for ordinary source trees.
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(0o644)
                .large_file(meta.len() > u32::MAX as u64);
            writer.start_file(entry.path.replace('\\', "/"), options)?;
            std::io::copy(&mut input, &mut writer)?;
        }
        let mut buffered = writer.finish()?;
        buffered.flush()?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if out.exists() {
        std::fs::remove_file(out).with_context(|| format!("cannot replace {}", out.display()))?;
    }
    std::fs::rename(&tmp, out).with_context(|| format!("cannot publish {}", out.display()))?;
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path != out && path.extension().and_then(|value| value.to_str()) == Some("zip") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    Ok(())
}

async fn serve_item_path(state: &AppState, item: &Item, rel: String, req: Request) -> Response {
    let Some(entry) = item.files.iter().find(|f| f.path == rel) else {
        return error_response(StatusCode::NOT_FOUND, "file not present in item");
    };
    let Some(volume) = state.config.volume(&item.volume) else {
        return error_response(StatusCode::INTERNAL_SERVER_ERROR, "volume not configured");
    };

    let candidate = volume.root.join(&item.target).join(&entry.path);
    let root = match tokio::fs::canonicalize(&volume.root).await {
        Ok(v) => v,
        Err(err) => {
            warn!(volume = %volume.id, "volume root not accessible: {err}");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "volume not accessible");
        }
    };
    let full = match tokio::fs::canonicalize(&candidate).await {
        Ok(v) => v,
        Err(err) => {
            warn!(file = %candidate.display(), "file not accessible: {err}");
            return error_response(StatusCode::NOT_FOUND, "file not found on disk");
        }
    };
    if !full.starts_with(&root) {
        return error_response(StatusCode::FORBIDDEN, "path outside the volume");
    }

    match ServeFile::new(full.clone()).oneshot(req).await {
        Ok(resp) => {
            let (mut parts, body) = resp.into_parts();
            // Any archived file reached here may be an HTML or SVG document,
            // including the Hugging Face-compatible `/resolve/` routes that do
            // not match the prefix list in `security_headers`. The sandbox CSP
            // keeps such a document in an opaque origin and blocks script.
            parts.headers.insert(
                HeaderName::from_static("content-security-policy"),
                HeaderValue::from_static("sandbox; default-src 'none'"),
            );
            if let Ok(value) = HeaderValue::from_str(&item.id) {
                parts.headers.insert("x-arca-item", value);
            }
            if !item.revision.is_empty() {
                if let Ok(value) = HeaderValue::from_str(&item.revision) {
                    parts.headers.insert("x-repo-commit", value);
                }
            }
            if !entry.sha256.is_empty() {
                if let Ok(value) = HeaderValue::from_str(&entry.sha256) {
                    parts.headers.insert("x-arca-sha256", value.clone());
                    parts.headers.insert("x-linked-etag", value);
                }
                if let Ok(value) = HeaderValue::from_str(&format!("\"{}\"", entry.sha256)) {
                    parts.headers.insert(header::ETAG, value);
                }
            }
            if let Ok(value) = HeaderValue::from_str(&entry.size.to_string()) {
                parts.headers.insert("x-linked-size", value);
            }
            // PDFs are meant to be read in the browser. Serve them inline; the
            // sandbox headers still keep the document away from the Arca origin.
            if rel.to_ascii_lowercase().ends_with(".pdf") {
                parts.headers.insert(
                    header::CONTENT_DISPOSITION,
                    HeaderValue::from_static("inline"),
                );
            }
            Response::from_parts(parts, Body::new(body))
        }
        Err(err) => {
            warn!(file = %full.display(), "error while sending: {err}");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "error reading file")
        }
    }
}

async fn fallback(State(state): State<AppState>, req: Request) -> Response {
    let path = req.uri().path().to_string();
    if let Some((repo, revision, filename, kind)) = parse_resolve_path(&path) {
        let index = state.index.read().await.clone();
        let Some(item) = find_hf_item(&state, &index, &repo, Some(&revision), kind) else {
            return error_response(StatusCode::NOT_FOUND, "repository or revision not found");
        };
        let Some(rel) = normalize_rel(&filename) else {
            return error_response(StatusCode::BAD_REQUEST, "invalid path");
        };
        return serve_item_path(&state, item, rel, req).await;
    }
    error_response(StatusCode::NOT_FOUND, "resource not found")
}

#[derive(Debug, Default, Deserialize)]
struct HfTreeQuery {
    #[serde(default)]
    recursive: bool,
}

enum HfRoute {
    Info {
        repo: String,
        revision: Option<String>,
    },
    Tree {
        repo: String,
        revision: String,
        path: Option<String>,
    },
    PathsInfo {
        repo: String,
        revision: String,
    },
    Refs {
        repo: String,
    },
}

async fn hf_model_get(
    State(state): State<AppState>,
    Path(rest): Path<String>,
    Query(query): Query<HfTreeQuery>,
) -> Response {
    hf_get(&state, &rest, "model", &query).await
}

async fn hf_dataset_get(
    State(state): State<AppState>,
    Path(rest): Path<String>,
    Query(query): Query<HfTreeQuery>,
) -> Response {
    hf_get(&state, &rest, "dataset", &query).await
}

async fn hf_get(state: &AppState, rest: &str, kind: &str, query: &HfTreeQuery) -> Response {
    let Some(route) = parse_hf_route(rest) else {
        return error_response(StatusCode::NOT_FOUND, "resource not found");
    };
    match route {
        HfRoute::Info { repo, revision } => {
            let index = state.index.read().await.clone();
            let Some(item) = find_hf_item(state, &index, &repo, revision.as_deref(), kind) else {
                return error_response(StatusCode::NOT_FOUND, "repository or revision not found");
            };
            Json(hf_repo_info(item, kind)).into_response()
        }
        HfRoute::Tree {
            repo,
            revision,
            path,
        } => {
            let index = state.index.read().await.clone();
            let Some(item) = find_hf_item(state, &index, &repo, Some(&revision), kind) else {
                return error_response(StatusCode::NOT_FOUND, "repository or revision not found");
            };
            Json(hf_tree_entries(item, query.recursive, path.as_deref())).into_response()
        }
        HfRoute::PathsInfo { .. } => {
            error_response(StatusCode::METHOD_NOT_ALLOWED, "use POST for paths-info")
        }
        HfRoute::Refs { repo } => {
            let index = state.index.read().await.clone();
            let Some(item) = find_hf_item(state, &index, &repo, None, kind) else {
                return error_response(StatusCode::NOT_FOUND, "repository not found");
            };
            Json(json!({
                "branches": [{
                    "name": "main",
                    "ref": "refs/heads/main",
                    "targetCommit": &item.revision
                }],
                "converts": [],
                "tags": [],
                "pullRequests": []
            }))
            .into_response()
        }
    }
}

fn parse_hf_route(rest: &str) -> Option<HfRoute> {
    let rest = rest.trim_matches('/');
    if rest.is_empty() {
        return None;
    }
    if let Some(repo) = rest.strip_suffix("/refs") {
        if !repo.is_empty() {
            return Some(HfRoute::Refs {
                repo: repo.to_string(),
            });
        }
    }
    if let Some(idx) = rest.rfind("/paths-info/") {
        let repo = &rest[..idx];
        let revision = &rest[idx + "/paths-info/".len()..];
        if !repo.is_empty() && !revision.is_empty() {
            return Some(HfRoute::PathsInfo {
                repo: repo.to_string(),
                revision: revision.to_string(),
            });
        }
    }
    if let Some(idx) = rest.rfind("/tree/") {
        let repo = &rest[..idx];
        let tail = &rest[idx + "/tree/".len()..];
        let (revision, path) = match tail.split_once('/') {
            Some((revision, path)) if !path.is_empty() => (revision, Some(path.to_string())),
            _ => (tail, None),
        };
        if !repo.is_empty() && !revision.is_empty() {
            return Some(HfRoute::Tree {
                repo: repo.to_string(),
                revision: revision.to_string(),
                path,
            });
        }
    }
    if let Some(idx) = rest.rfind("/revision/") {
        let repo = &rest[..idx];
        let revision = &rest[idx + "/revision/".len()..];
        if !repo.is_empty() && !revision.is_empty() {
            return Some(HfRoute::Info {
                repo: repo.to_string(),
                revision: Some(revision.to_string()),
            });
        }
    }
    Some(HfRoute::Info {
        repo: rest.to_string(),
        revision: None,
    })
}

fn find_hf_item<'a>(
    state: &AppState,
    index: &'a ArchiveIndex,
    repo: &str,
    revision: Option<&str>,
    kind: &str,
) -> Option<&'a Item> {
    index.items.iter().find(|item| {
        item.complete
            && item_public(state, item)
            && hf_kind_matches(item, kind)
            && item.repo.eq_ignore_ascii_case(repo)
            && revision
                .map(|revision| revision_matches(item, revision))
                .unwrap_or(true)
    })
}

fn hf_kind_matches(item: &Item, kind: &str) -> bool {
    let item_kind = item.kind.to_ascii_lowercase();
    let repo_type = item.repo_type.to_ascii_lowercase();
    match kind {
        "dataset" => item_kind == "dataset" || repo_type == "dataset",
        "model" => {
            item_kind == "model"
                || repo_type == "model"
                || (item_kind.is_empty() && repo_type.is_empty())
        }
        _ => true,
    }
}

fn revision_matches(item: &Item, revision: &str) -> bool {
    let revision = revision.trim();
    if revision.is_empty() {
        return false;
    }
    if revision.eq_ignore_ascii_case("main") || revision == item.revision {
        return true;
    }
    if revision == item.revision_requested {
        return true;
    }
    revision.len() >= 7 && item.revision.starts_with(revision)
}

fn hf_repo_info(item: &Item, kind: &str) -> Value {
    let siblings: Vec<Value> = item
        .files
        .iter()
        .map(|file| {
            let lfs = if file.sha256.is_empty() {
                Value::Null
            } else {
                json!({
                    "sha256": &file.sha256,
                    "size": file.size,
                    "pointerSize": 134
                })
            };
            json!({
                "rfilename": &file.path,
                "size": file.size,
                "blobId": &file.sha256,
                "lfs": lfs
            })
        })
        .collect();
    let mut info = json!({
        "id": &item.repo,
        "sha": &item.revision,
        "lastModified": hf_datetime(&item.downloaded_at),
        "private": false,
        "gated": &item.gated,
        "disabled": false,
        "downloads": 0,
        "likes": 0,
        "tags": &item.tags,
        "siblings": siblings,
        "usedStorage": item.size_bytes,
    });
    if kind == "model" {
        info["modelId"] = json!(&item.repo);
    }
    info
}

fn hf_datetime(value: &str) -> String {
    DateTime::parse_from_rfc3339(value)
        .map(|date| {
            date.with_timezone(&Utc)
                .format("%Y-%m-%dT%H:%M:%S%.6fZ")
                .to_string()
        })
        .unwrap_or_else(|_| "1970-01-01T00:00:00.000000Z".to_string())
}

fn hf_tree_entries(item: &Item, recursive: bool, path: Option<&str>) -> Vec<Value> {
    let prefix = path
        .map(|path| path.trim_matches('/'))
        .filter(|path| !path.is_empty());
    let mut entries = Vec::new();
    let mut dirs = std::collections::BTreeSet::new();
    for file in &item.files {
        let relative = match prefix {
            Some(prefix) => {
                let prefix = format!("{prefix}/");
                match file.path.strip_prefix(&prefix) {
                    Some(relative) => relative,
                    None => continue,
                }
            }
            None => file.path.as_str(),
        };
        if recursive {
            entries.push(hf_file_json(file));
        } else if let Some((dir, _)) = relative.split_once('/') {
            if let Some(prefix) = prefix {
                dirs.insert(format!("{prefix}/{dir}"));
            } else {
                dirs.insert(dir.to_string());
            }
        } else {
            entries.push(hf_file_json(file));
        }
    }
    for dir in dirs {
        entries.push(json!({ "type": "dir", "path": dir, "oid": "" }));
    }
    entries
}

fn hf_file_json(file: &FileEntry) -> Value {
    let lfs = if file.sha256.is_empty() {
        Value::Null
    } else {
        json!({
            "oid": &file.sha256,
            "size": file.size,
            "pointerSize": 134
        })
    };
    json!({
        "type": "file",
        "path": &file.path,
        "size": file.size,
        "oid": &file.sha256,
        "lfs": lfs
    })
}

async fn hf_model_paths_info(
    State(state): State<AppState>,
    Path(rest): Path<String>,
    req: Request,
) -> Response {
    hf_paths_info(&state, &rest, req, "model").await
}

async fn hf_dataset_paths_info(
    State(state): State<AppState>,
    Path(rest): Path<String>,
    req: Request,
) -> Response {
    hf_paths_info(&state, &rest, req, "dataset").await
}

async fn hf_paths_info(state: &AppState, rest: &str, req: Request, kind: &str) -> Response {
    let Some(HfRoute::PathsInfo { repo, revision }) = parse_hf_route(rest) else {
        return error_response(StatusCode::NOT_FOUND, "resource not found");
    };
    let index = state.index.read().await.clone();
    let Some(item) = find_hf_item(state, &index, &repo, Some(&revision), kind) else {
        return error_response(StatusCode::NOT_FOUND, "repository or revision not found");
    };

    let body = match to_bytes(req.into_body(), 2 * 1024 * 1024).await {
        Ok(body) => body,
        Err(_) => return error_response(StatusCode::BAD_REQUEST, "invalid request body"),
    };
    let text = String::from_utf8_lossy(&body);
    let mut wanted: Vec<String> = Vec::new();
    if text.trim_start().starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            if let Some(paths) = value.get("paths").and_then(|paths| paths.as_array()) {
                for path in paths {
                    if let Some(path) = path.as_str() {
                        wanted.push(path.to_string());
                    }
                }
            }
        }
    } else {
        for pair in text.split('&') {
            let mut parts = pair.splitn(2, '=');
            if parts.next() != Some("paths") {
                continue;
            }
            if let Some(value) = parts.next() {
                let decoded = percent_decode_str(&value.replace('+', " "))
                    .decode_utf8_lossy()
                    .to_string();
                wanted.push(decoded);
            }
        }
    }

    let mut entries = Vec::new();
    for path in wanted {
        let path = path.trim_matches('/').replace('\\', "/");
        if path.is_empty() || path.split('/').any(|part| part == "..") {
            continue;
        }
        if let Some(file) = item.files.iter().find(|file| file.path == path) {
            entries.push(hf_file_json(file));
        } else if item
            .files
            .iter()
            .any(|file| file.path.strip_prefix(&format!("{path}/")).is_some())
        {
            entries.push(json!({ "type": "dir", "path": path, "oid": "" }));
        }
    }
    Json(entries).into_response()
}

fn parse_resolve_path(path: &str) -> Option<(String, String, String, &'static str)> {
    let decoded = percent_decode_str(path).decode_utf8().ok()?;
    let trimmed = decoded.trim_start_matches('/');
    let (repo, rest) = trimmed.split_once("/resolve/")?;
    let (revision, filename) = rest.split_once('/')?;
    let (repo, kind) = match repo.strip_prefix("datasets/") {
        Some(repo) => (repo, "dataset"),
        None => (repo, "model"),
    };
    if repo.is_empty() || revision.is_empty() || filename.is_empty() {
        return None;
    }
    Some((
        repo.to_string(),
        revision.to_string(),
        filename.to_string(),
        kind,
    ))
}

fn error_response(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn normalize_rel(raw: &str) -> Option<String> {
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    let normalized = decoded.replace('\\', "/");
    let mut parts = Vec::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.contains('\0') {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

const INDEX_HTML: &str = include_str!("web/index.html");
const INDEX_CSS: &str = include_str!("web/style.css");
const INDEX_I18N: &str = include_str!("web/i18n.js");
const INDEX_JS: &str = include_str!("web/app.js");

async fn index_page() -> Response {
    let nonce = csp_nonce();
    let mut response = Html(
        INDEX_HTML
            .replace("/*{{CSS}}*/", INDEX_CSS)
            .replace("/*{{I18N}}*/", INDEX_I18N)
            .replace("/*{{JS}}*/", INDEX_JS)
            .replace("{{NONCE}}", &nonce),
    )
    .into_response();
    // The HTML carries the whole UI. Do not let a browser keep an older build
    // in its heuristic cache after the executable is upgraded.
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let policy = format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; \
         img-src 'self' data:; connect-src 'self'; font-src 'self'; \
         base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
    );
    headers.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_bytes(policy.as_bytes()).expect("CSP header is ASCII"),
    );
    response
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use crate::index::VolumeInfo;

    #[test]
    fn loopback_host_accepts_only_loopback_names() {
        for host in [
            "localhost",
            "localhost:8080",
            "LOCALHOST.",
            "127.0.0.1",
            "127.0.0.1:8080",
            "127.1.2.3:9",
            "[::1]",
            "[::1]:8080",
            "::1",
        ] {
            assert!(is_loopback_host(host), "expected loopback: {host}");
        }
        for host in [
            "",
            "evil.example",
            "evil.example:8080",
            "192.168.1.10:8080",
            "8.8.8.8",
            "[2001:db8::1]:8080",
            "localhost.evil.example",
            "127.0.0.1.evil.example",
            "[::1",
        ] {
            assert!(!is_loopback_host(host), "expected non-loopback: {host}");
        }
    }

    #[test]
    fn secret_eq_matches_exactly() {
        assert!(secret_eq("", ""));
        assert!(secret_eq("token", "token"));
        assert!(!secret_eq("token", "Token"));
        assert!(!secret_eq("token", "token "));
        assert!(!secret_eq("token", "tok"));
    }

    #[tokio::test]
    async fn index_page_sets_a_matching_nonce_policy() {
        let response = index_page().await;
        let policy = response
            .headers()
            .get("content-security-policy")
            .expect("CSP header")
            .to_str()
            .expect("ASCII CSP")
            .to_string();
        assert!(policy.contains("default-src 'none'"));
        assert!(policy.contains("frame-ancestors 'none'"));
        assert!(policy.contains("script-src 'nonce-"));
        assert!(policy.contains("style-src 'nonce-"));

        let marker = "script-src 'nonce-";
        let start = policy.find(marker).expect("script nonce") + marker.len();
        let end = policy[start..].find('\'').expect("nonce terminator") + start;
        let nonce = &policy[start..end];
        assert_eq!(nonce.len(), 32);

        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("index body");
        let html = String::from_utf8(body.to_vec()).expect("UTF-8 index");
        assert!(html.contains(&format!("<style nonce=\"{nonce}\">")));
        assert!(html.contains(&format!("<script nonce=\"{nonce}\">")));
        assert!(!html.contains("{{NONCE}}"));
    }

    #[test]
    fn downloads_workspace_is_a_first_class_view() {
        assert!(INDEX_HTML.contains("id=\"view-downloads\""));
        assert!(INDEX_HTML.contains("data-view=\"downloads\""));
        assert!(INDEX_HTML.contains("data-downloads-mode=\"web\""));
        assert!(INDEX_HTML.contains("data-downloads-mode=\"disk\""));
        assert!(INDEX_HTML.contains("data-downloads-mode=\"queue\""));
        assert!(INDEX_HTML.contains("id=\"downloadsTokenForm\""));
        assert!(INDEX_HTML.contains("data-admin-tab=\"plan\""));
        for legacy in ["download", "jobs", "import", "operations", "manifest"] {
            let tab = format!("data-admin-tab=\"{legacy}\"");
            assert!(
                !INDEX_HTML.contains(&tab),
                "legacy admin tab should be gone: {tab}"
            );
        }
        assert!(INDEX_JS.contains("function loadDownloads"));
        assert!(INDEX_JS.contains("function renderDownloads"));
        assert!(INDEX_JS.contains("function openPlanPage"));
        assert!(INDEX_JS.contains("function adminPlanPageHTML"));
    }

    #[test]
    fn update_check_is_wired_into_the_admin_console() {
        assert!(INDEX_HTML.contains("id=\"adminUpdate\""));
        assert!(INDEX_JS.contains("function loadUpdateStatus"));
        assert!(INDEX_JS.contains("function updateCardHTML"));
        assert!(INDEX_JS.contains("data-update-check"));
        assert!(INDEX_JS.contains("data-update-dismiss"));
        assert!(!INDEX_JS.contains("data-update-install"));
    }

    #[test]
    fn cockpit_and_volume_overview_are_wired() {
        assert!(INDEX_HTML.contains("id=\"cockpit\""));
        assert!(INDEX_HTML.contains("data-cockpit-goto=\"downloads\""));
        assert!(INDEX_HTML.contains("data-cockpit-goto=\"volumes\""));
        assert!(INDEX_HTML.contains("id=\"volumesSummary\""));
        assert!(INDEX_HTML.contains("id=\"volumesUpdated\""));
        assert!(INDEX_HTML.contains("data-volumes-refresh"));
        assert!(INDEX_HTML.contains("data-admin-goto=\"volumes\""));
        assert!(INDEX_JS.contains("function renderCockpit"));
        assert!(INDEX_JS.contains("function pollCockpit"));
        assert!(INDEX_JS.contains("function downloadBusyHTML"));
        assert!(INDEX_JS.contains("function updateDownloadPhase"));
        assert!(INDEX_JS.contains("function refreshVolumeDetails"));
        assert!(INDEX_JS.contains("function publicVolumeCardHTML"));
        assert!(INDEX_JS.contains("function cockpitProgressVisible"));
        assert!(INDEX_JS.contains("function progressUnit"));
        assert!(INDEX_JS.contains("function sampleCockpit"));
        assert!(INDEX_JS.contains("function jobDisplayTitle"));
        assert!(INDEX_JS.contains("t(\"in queue\")"));
        assert!(INDEX_JS.contains("t(\"server unreachable\")"));
        assert!(INDEX_JS.contains("data-proposal-open"));
        assert!(!INDEX_HTML.contains("headerStatus"));
        assert!(INDEX_I18N.contains("\"How volumes work\""));
        assert!(INDEX_I18N.contains("\"Last job\""));
        assert!(INDEX_I18N.contains("\"in queue\""));
        assert!(INDEX_CSS.contains(".cockpit-inner"));
        assert!(INDEX_CSS.contains(".download-busy"));
    }

    #[test]
    fn documentation_ui_is_localized_and_uses_catalog_metadata() {
        for key in [
            "Highlights",
            "Use cases",
            "Hardware",
            "Approved",
            "Latest documentation job:",
            "Documentation errors",
            "Documentation proposals ready",
            "Review the pending proposal",
            "Read the full card",
        ] {
            assert!(
                INDEX_I18N.contains(&format!("\"{key}\":")),
                "missing Italian translation for docs key: {key}"
            );
        }
        assert!(INDEX_JS.contains("function docsBadgeHTML"));
        assert!(INDEX_JS.contains("function docsPanelHTML"));
        assert!(INDEX_JS.contains("/api/catalog?lang="));
        assert!(INDEX_JS.contains("item.docs"));
        assert!(INDEX_JS.contains("loadCatalog().catch"));
        assert!(INDEX_JS.contains("function itemDocs"));
        assert!(INDEX_JS.contains("lang_requested"));
        assert!(INDEX_JS.contains("function pollCatalog"));
        assert!(INDEX_JS.contains("function scheduleCatalogRefresh"));
        assert!(INDEX_JS.contains("cockpitActiveIds"));
        assert!(INDEX_JS.contains("catalogSignature"));
        assert!(INDEX_JS.contains("lang_fallback"));
    }

    #[test]
    fn single_item_status_is_singular_in_italian() {
        assert_eq!(
            INDEX_JS
                .matches("(ready ? \"Completed\" : \"planned\")")
                .count(),
            2
        );
        assert!(INDEX_I18N.contains("\"Completed\": \"Completato\""));
        assert!(INDEX_I18N.contains("\"Complete\": \"Completi\""));
    }

    #[test]
    fn workflow_actions_are_pinned_to_full_commit_shas() {
        const WORKFLOWS: &[(&str, &str)] = &[
            ("ci.yml", include_str!("../.github/workflows/ci.yml")),
            ("crash.yml", include_str!("../.github/workflows/crash.yml")),
            (
                "fuzz-nightly.yml",
                include_str!("../.github/workflows/fuzz-nightly.yml"),
            ),
            (
                "interop.yml",
                include_str!("../.github/workflows/interop.yml"),
            ),
            (
                "release.yml",
                include_str!("../.github/workflows/release.yml"),
            ),
            ("soak.yml", include_str!("../.github/workflows/soak.yml")),
        ];
        for (name, body) in WORKFLOWS {
            for (index, line) in body.lines().enumerate() {
                let trimmed = line.trim_start().trim_start_matches("- ").trim_start();
                let Some(spec) = trimmed.strip_prefix("uses:") else {
                    continue;
                };
                let spec = spec.trim();
                let Some((action, rest)) = spec.rsplit_once('@') else {
                    panic!("{name}:{}: action without a revision: {spec}", index + 1);
                };
                let rev = rest.split_whitespace().next().unwrap_or("");
                assert_eq!(
                    rev.len(),
                    40,
                    "{name}:{}: {action} is not pinned to a full SHA",
                    index + 1
                );
                assert!(
                    rev.chars().all(|c| c.is_ascii_hexdigit()),
                    "{name}:{}: {action} has a non-hex revision",
                    index + 1
                );
                assert!(
                    rest.contains('#'),
                    "{name}:{}: {action} is missing the version comment",
                    index + 1
                );
            }
        }
    }

    #[test]
    fn git_zip_and_pdf_preview_are_wired() {
        assert!(INDEX_JS.contains("function zipHref"));
        assert!(INDEX_JS.contains("/zip/"));
        assert!(INDEX_JS.contains("card-zip"));
        assert!(INDEX_JS.contains("Download ZIP"));
        assert!(INDEX_JS.contains("Open PDF in a new tab"));
        assert!(INDEX_CSS.contains(".card-cell"));
        assert!(INDEX_CSS.contains(".card-zip"));
        assert!(INDEX_CSS.contains(".file-pdf"));
        assert!(INDEX_I18N.contains("\"Download ZIP\""));
        assert!(INDEX_I18N.contains("\"Open PDF in a new tab\""));
    }

    #[test]
    fn search_uses_description_and_tokenized_terms() {
        assert!(INDEX_JS.contains("function normalizeSearch"));
        assert!(INDEX_JS.contains("terms.every"));
        assert!(INDEX_JS.contains("docs.description"));
        assert!(INDEX_JS.contains("docs.hardware"));
        assert!(INDEX_HTML.contains("ID, repo, description, tag…"));
        assert!(INDEX_HTML.contains("not file contents"));
    }

    #[test]
    fn wip_and_p2p_warnings_are_visible() {
        assert!(INDEX_HTML.contains("Work in progress."));
        assert!(INDEX_HTML.contains("Peer-to-peer sharing is experimental"));
        assert!(INDEX_JS.contains("experimentalNotice"));
        assert!(INDEX_JS.contains("Experimental · do not use yet"));
        assert!(INDEX_I18N.contains("\"Work in progress.\""));
        assert!(INDEX_I18N.contains("\"Experimental · do not use yet\""));
    }

    #[test]
    fn trust_status_and_admin_controls_are_visible_and_translated() {
        for needle in [
            "function trustDetailHTML",
            "function adminTrustDetailHTML",
            "function adminTrustSummaryHTML",
            "data-trust-action",
            "/api/admin/trust/verify",
            "/api/admin/trust/sign",
            "trustWarningText",
            "checked live, not persisted",
        ] {
            assert!(INDEX_JS.contains(needle), "missing UI wiring: {needle}");
        }
        for (english, italian) in [
            ("Trust status", "Stato di fiducia"),
            ("Trust state", "Stato di fiducia"),
            ("Checked at", "Verificato il"),
            ("Re-verify", "Riverifica"),
            ("Sign item", "Firma elemento"),
            ("Quarantined", "In quarantena"),
            (
                "Quarantined: blocked in every trust mode. Recovery is explicit and audited.",
                "In quarantena: bloccato in ogni modalità di fiducia. Il recupero è esplicito e verificato nell'audit.",
            ),
        ] {
            assert!(
                INDEX_I18N.contains(&format!("\"{english}\": \"{italian}\"")),
                "missing Italian translation for {english}"
            );
        }
    }

    const SANDBOX_CSP: &str = "sandbox; default-src 'none'";

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(bytes))
    }

    struct Fixture {
        root: std::path::PathBuf,
        state: AppState,
    }

    fn fixture(stamp: &str) -> Fixture {
        let root =
            std::env::temp_dir().join(format!("arca-server-csp-{}-{stamp}", std::process::id()));
        let data = root.join("data");
        std::fs::create_dir_all(data.join("01_modelli/demo")).unwrap();
        std::fs::create_dir_all(data.join("02_dataset/data")).unwrap();
        let html = b"<html><body><script>alert(document.cookie)</script></body></html>";
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
        let pdf = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\ntrailer\n<<>>\n%%EOF\n";
        for name in ["page.html", "image.svg", "paper.pdf"] {
            let bytes: &[u8] = match name {
                "page.html" => html,
                "image.svg" => svg,
                _ => pdf,
            };
            std::fs::write(data.join("01_modelli/demo").join(name), bytes).unwrap();
            std::fs::write(data.join("02_dataset/data").join(name), bytes).unwrap();
        }
        let files: Vec<Value> = ["page.html", "image.svg", "paper.pdf"]
            .iter()
            .map(|name| {
                let bytes: &[u8] = match *name {
                    "page.html" => html,
                    "image.svg" => svg,
                    _ => pdf,
                };
                json!({ "path": name, "size": bytes.len(), "sha256": sha256_hex(bytes) })
            })
            .collect();
        let model: Item = serde_json::from_value(json!({
            "id": "demo",
            "kind": "model",
            "repo": "org/demo",
            "revision": "abc1234",
            "volume": "vol",
            "target": "01_modelli/demo",
            "complete": true,
            "files": files,
        }))
        .unwrap();
        let dataset: Item = serde_json::from_value(json!({
            "id": "data",
            "kind": "dataset",
            "repo": "org/data",
            "revision": "abc1234",
            "volume": "vol",
            "target": "02_dataset/data",
            "complete": true,
            "files": files,
        }))
        .unwrap();
        let index = ArchiveIndex {
            schema: 1,
            generated_at: "test".to_string(),
            volumes: vec![VolumeInfo {
                id: "vol".to_string(),
                root: data.display().to_string(),
                items: 2,
                complete: 2,
                read_only: false,
            }],
            items: vec![model, dataset],
        };
        let config_path = root.join("arca.toml");
        std::fs::write(
            &config_path,
            format!(
                "[server]\nbind = \"127.0.0.1:0\"\n\n[admin]\nstate_dir = \"state\"\n\n[[volumes]]\nid = \"vol\"\nroot = '{}'\n",
                data.display()
            ),
        )
        .unwrap();
        let config = Arc::new(Config::load(&config_path).unwrap());
        let control = Arc::new(RwLock::new(Control::load(&config).unwrap()));
        let index = Arc::new(RwLock::new(Arc::new(index)));
        let jobs = JobManager::new(
            config.clone(),
            config_path.clone(),
            control.clone(),
            index.clone(),
        );
        Fixture {
            root,
            state: AppState {
                config,
                config_path,
                index,
                control,
                jobs,
                token: Arc::new(String::new()),
                started: Instant::now(),
                manifest_lock: Arc::new(tokio::sync::Mutex::new(())),
                config_lock: Arc::new(tokio::sync::Mutex::new(())),
            },
        }
    }

    async fn routed_request(
        state: &AppState,
        method: axum::http::Method,
        uri: &str,
        range: Option<&str>,
    ) -> Response {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1:8080")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 50000))));
        if let Some(range) = range {
            req.headers_mut()
                .insert(header::RANGE, HeaderValue::from_str(range).unwrap());
        }
        router(state.clone()).oneshot(req).await.unwrap()
    }

    async fn routed_json_request(
        state: &AppState,
        method: axum::http::Method,
        uri: &str,
        body: Value,
    ) -> Response {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1:8080")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 50000))));
        router(state.clone()).oneshot(req).await.unwrap()
    }

    /// Archived HTML/SVG must never run script in the Arca origin, including
    /// the Hugging Face-compatible resolve routes that bypass the prefix
    /// list in `security_headers`.
    #[tokio::test]
    async fn archived_documents_are_sandboxed_on_every_file_route() {
        let fixture = fixture("sandbox");
        let routes = [
            "/files/demo/page.html",
            "/org/demo/resolve/main/page.html",
            "/datasets/org/data/resolve/main/page.html",
            "/files/demo/image.svg",
            "/org/demo/resolve/main/image.svg",
            "/datasets/org/data/resolve/main/image.svg",
            "/files/demo/paper.pdf",
            "/org/demo/resolve/main/paper.pdf",
            "/datasets/org/data/resolve/main/paper.pdf",
        ];
        for route in routes {
            let get = routed_request(&fixture.state, axum::http::Method::GET, route, None).await;
            assert_eq!(get.status(), StatusCode::OK, "GET {route}");
            assert_eq!(
                get.headers()
                    .get("content-security-policy")
                    .map(|value| value.to_str().unwrap()),
                Some(SANDBOX_CSP),
                "GET {route} must carry the sandbox CSP"
            );

            let head = routed_request(&fixture.state, axum::http::Method::HEAD, route, None).await;
            assert_eq!(head.status(), StatusCode::OK, "HEAD {route}");
            assert_eq!(
                head.headers()
                    .get("content-security-policy")
                    .map(|value| value.to_str().unwrap()),
                Some(SANDBOX_CSP),
                "HEAD {route} must carry the sandbox CSP"
            );
            let head_body = to_bytes(head.into_body(), usize::MAX).await.unwrap();
            assert!(head_body.is_empty(), "HEAD {route} must not return bytes");

            let ranged = routed_request(
                &fixture.state,
                axum::http::Method::GET,
                route,
                Some("bytes=0-1"),
            )
            .await;
            assert_eq!(
                ranged.status(),
                StatusCode::PARTIAL_CONTENT,
                "Range {route}"
            );
            assert_eq!(
                ranged
                    .headers()
                    .get("content-security-policy")
                    .map(|value| value.to_str().unwrap()),
                Some(SANDBOX_CSP),
                "Range {route} must carry the sandbox CSP"
            );
            assert!(ranged
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.starts_with("bytes 0-1/"))
                .unwrap_or(false));
            let body = to_bytes(ranged.into_body(), usize::MAX).await.unwrap();
            assert_eq!(body.len(), 2, "Range {route} must return two bytes");
        }
        let _ = std::fs::remove_dir_all(&fixture.root);
    }

    #[tokio::test]
    async fn resolve_routes_keep_hugging_face_response_headers() {
        let fixture = fixture("hf");
        for route in [
            "/org/demo/resolve/main/paper.pdf",
            "/datasets/org/data/resolve/main/paper.pdf",
        ] {
            let response =
                routed_request(&fixture.state, axum::http::Method::GET, route, None).await;
            assert_eq!(response.status(), StatusCode::OK, "{route}");
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_DISPOSITION)
                    .map(|value| value.to_str().unwrap()),
                Some("inline"),
                "PDF must stay inline on {route}"
            );
            assert!(response.headers().get("x-arca-sha256").is_some());
            assert!(response.headers().get("x-linked-size").is_some());
            assert!(response.headers().get(header::ETAG).is_some());
            assert!(response.headers().get("x-repo-commit").is_some());
        }
        let _ = std::fs::remove_dir_all(&fixture.root);
    }

    fn strict_server_fixture(stamp: &str) -> Fixture {
        let root =
            std::env::temp_dir().join(format!("arca-server-trust-{}-{stamp}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let config_dir = root.join("config");
        let data = root.join("data");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::create_dir_all(data.join("01_modelli/signed")).unwrap();
        std::fs::create_dir_all(data.join("01_modelli/unsigned")).unwrap();
        let content = b"trusted bytes";
        std::fs::write(data.join("01_modelli/signed/a.txt"), content).unwrap();
        std::fs::write(data.join("01_modelli/unsigned/a.txt"), content).unwrap();
        let mut manifest = crate::archive::Manifest::empty(&data, "Trust");
        for (id, target) in [
            ("signed", "01_modelli/signed"),
            ("unsigned", "01_modelli/unsigned"),
        ] {
            manifest.items.push(
                serde_json::from_value(json!({
                    "id": id,
                    "kind": "model",
                    "repo": format!("org/{id}"),
                    "license": "mit",
                    "redistributable": true,
                    "target": target,
                }))
                .unwrap(),
            );
        }
        manifest.save(&data).unwrap();
        for (id, target, sign) in [
            ("signed", "01_modelli/signed", true),
            ("unsigned", "01_modelli/unsigned", false),
        ] {
            let lock = crate::archive::Lock {
                id: id.to_string(),
                repo: format!("org/{id}"),
                repo_type: "model".to_string(),
                commit: "abc1234".to_string(),
                revision_requested: "main".to_string(),
                downloaded_at: "2026-01-01T00:00:00Z".to_string(),
                source_url: String::new(),
                source_revision_url: String::new(),
                target: target.to_string(),
                total_bytes: content.len() as u64,
                files: vec![crate::archive::FileEntry {
                    path: "a.txt".to_string(),
                    size: content.len() as u64,
                    sha256: sha256_hex(content),
                }],
                selection: None,
                repo_meta: None,
                piece_size: None,
                pieces: None,
                piece_protocol: None,
                info_dict: None,
            };
            lock.write_lock_only(&data).unwrap();
            if sign {
                crate::trust::sign_item(
                    &data,
                    true,
                    &lock,
                    crate::trust::test_support::test_key(),
                    None,
                    "2026-12-24T00:00:00Z",
                )
                .unwrap();
            }
        }
        let config_path = config_dir.join("arca.toml");
        std::fs::write(
            &config_path,
            "[server]\nbind = \"127.0.0.1:0\"\n\n[admin]\nstate_dir = \"state\"\n\n[[volumes]]\nid = \"vol\"\nroot = \"../data\"\n\n[trust]\nmode = \"strict\"\n",
        )
        .unwrap();
        crate::trust::test_support::write_keys_file(
            &config_dir.join("trust-keys.toml"),
            &["seeding", "runner", "import"],
        );
        let config = Arc::new(Config::load(&config_path).unwrap());
        let control = Arc::new(RwLock::new(Control::load(&config).unwrap()));
        let index = Arc::new(RwLock::new(Arc::new(crate::index::build(&config).unwrap())));
        let jobs = JobManager::new(
            config.clone(),
            config_path.clone(),
            control.clone(),
            index.clone(),
        );
        Fixture {
            root,
            state: AppState {
                config,
                config_path,
                index,
                control,
                jobs,
                token: Arc::new(String::new()),
                started: Instant::now(),
                manifest_lock: Arc::new(tokio::sync::Mutex::new(())),
                config_lock: Arc::new(tokio::sync::Mutex::new(())),
            },
        }
    }

    async fn json_body(response: Response) -> Value {
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn strict_mode_hides_unsigned_items_on_public_routes_but_admin_sees_them() {
        let fixture = strict_server_fixture("strict-visibility");
        let catalog = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/catalog",
            None,
        )
        .await;
        assert_eq!(catalog.status(), StatusCode::OK);
        let body = json_body(catalog).await;
        let ids: Vec<&str> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert_eq!(ids, vec!["signed"]);
        assert_eq!(body["totals"]["items"], 1);

        let signed = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/items/signed",
            None,
        )
        .await;
        assert_eq!(signed.status(), StatusCode::OK);
        let signed_body = json_body(signed).await;
        assert!(signed_body["trust"]["sidecar"]["signature"].is_string());

        let unsigned = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/items/unsigned",
            None,
        )
        .await;
        assert_eq!(unsigned.status(), StatusCode::NOT_FOUND);

        let signed_file = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/files/signed/a.txt",
            None,
        )
        .await;
        assert_eq!(signed_file.status(), StatusCode::OK);
        let unsigned_file = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/files/unsigned/a.txt",
            None,
        )
        .await;
        assert_eq!(unsigned_file.status(), StatusCode::NOT_FOUND);

        let signed_resolve = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/org/signed/resolve/main/a.txt",
            None,
        )
        .await;
        assert_eq!(signed_resolve.status(), StatusCode::OK);
        let unsigned_resolve = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/org/unsigned/resolve/main/a.txt",
            None,
        )
        .await;
        assert_eq!(unsigned_resolve.status(), StatusCode::NOT_FOUND);
        let unsigned_refs = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/models/org/unsigned/refs",
            None,
        )
        .await;
        assert_eq!(unsigned_refs.status(), StatusCode::NOT_FOUND);

        let admin = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/admin/status",
            None,
        )
        .await;
        assert_eq!(admin.status(), StatusCode::OK);
        let admin_body = json_body(admin).await;
        assert_eq!(admin_body["index"]["items"], 2);
        assert_eq!(admin_body["trust"]["mode"], "strict");
        let _ = std::fs::remove_dir_all(&fixture.root);
    }

    #[tokio::test]
    async fn local_only_keeps_unsigned_items_but_blocks_quarantined_ones_everywhere() {
        let fixture = fixture("quarantined");
        let state_dir = fixture.state.config.state_dir();
        let mut store = crate::trust::TrustStore::load(state_dir).unwrap();
        store
            .insert(crate::trust::BlockedItem {
                item_id: "demo".to_string(),
                reason: "content_mismatch".to_string(),
                key_id: None,
                content_root: None,
                recorded_at: "2026-12-24T00:00:00Z".to_string(),
                target: Some("01_modelli/demo".to_string()),
                destination: None,
                volume: Some("vol".to_string()),
                volume_root: None,
                detail: Some("tampered".to_string()),
            })
            .unwrap();
        let catalog = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/catalog",
            None,
        )
        .await;
        let body = json_body(catalog).await;
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        assert_eq!(body["items"][0]["id"], "data");
        for route in ["/api/items/demo", "/files/demo/page.html"] {
            let response =
                routed_request(&fixture.state, axum::http::Method::GET, route, None).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{route}");
        }
        let visible = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/files/data/page.html",
            None,
        )
        .await;
        assert_eq!(visible.status(), StatusCode::OK);
        let admin = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/admin/status",
            None,
        )
        .await;
        let admin_body = json_body(admin).await;
        assert_eq!(admin_body["index"]["items"], 2);
        assert_eq!(admin_body["trust"]["blocked"], 1);
        let _ = std::fs::remove_dir_all(&fixture.root);
    }

    #[tokio::test]
    async fn item_api_and_admin_trust_report_per_item_status_without_secrets() {
        let fixture = strict_server_fixture("trust-status-api");
        let signed = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/items/signed",
            None,
        )
        .await;
        assert_eq!(signed.status(), StatusCode::OK);
        let signed_body = json_body(signed).await;
        assert_eq!(signed_body["trust"]["state"], "verified");
        assert_eq!(signed_body["trust"]["verified"], true);
        assert_eq!(signed_body["trust"]["trusted"], true);
        assert_eq!(signed_body["trust"]["allowed"], true);
        assert_eq!(signed_body["trust"]["reason"], "trusted");
        assert_eq!(signed_body["trust"]["mode"], "strict");
        assert_eq!(signed_body["trust"]["checked_at_source"], "live");
        assert!(signed_body["trust"]["checked_at"].is_string());
        assert!(signed_body["trust"]["key_id"]
            .as_str()
            .is_some_and(|value| value.starts_with("rsa4096:")));
        assert!(signed_body["trust"]["content_root"]
            .as_str()
            .is_some_and(|value| value.starts_with("sha256:")));
        assert_eq!(signed_body["trust"]["signed_at"], "2026-12-24T00:00:00Z");
        assert!(signed_body["trust"]["sidecar"]["signature"].is_string());

        let unsigned = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/items/unsigned",
            None,
        )
        .await;
        assert_eq!(unsigned.status(), StatusCode::NOT_FOUND);

        let admin = routed_request(
            &fixture.state,
            axum::http::Method::GET,
            "/api/admin/trust",
            None,
        )
        .await;
        assert_eq!(admin.status(), StatusCode::OK);
        let admin_body = json_body(admin).await;
        assert_eq!(admin_body["mode"], "strict");
        assert_eq!(admin_body["counts"]["total"], 2);
        assert_eq!(admin_body["counts"]["verified"], 1);
        assert_eq!(admin_body["counts"]["unsigned"], 1);
        assert_eq!(admin_body["checked_at_source"], "live");
        let items = admin_body["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let unsigned_item = items
            .iter()
            .find(|item| item["item_id"] == "unsigned")
            .unwrap();
        assert_eq!(unsigned_item["state"], "unsigned");
        assert_eq!(unsigned_item["verified"], false);
        assert_eq!(unsigned_item["trusted"], false);
        assert_eq!(unsigned_item["key_id"], Value::Null);
        assert_eq!(unsigned_item["sidecar_present"], false);
        let signed_item = items
            .iter()
            .find(|item| item["item_id"] == "signed")
            .unwrap();
        assert_eq!(signed_item["state"], "verified");
        assert_eq!(signed_item["verified"], true);
        for secret in ["PRIVATE KEY", "BEGIN RSA", "BEGIN PRIVATE", "admin"] {
            assert!(
                !admin_body.to_string().contains(secret),
                "admin trust response leaked {secret}"
            );
        }
        let _ = std::fs::remove_dir_all(&fixture.root);
    }

    #[tokio::test]
    async fn admin_verify_detects_tampering_and_sign_only_writes_sidecar_with_audit() {
        let fixture = strict_server_fixture("trust-admin-actions");
        let data = fixture.root.join("data");
        let item_file = data.join("01_modelli/signed/a.txt");
        std::fs::write(&item_file, b"tampered bytes").unwrap();
        let verify_tampered = routed_json_request(
            &fixture.state,
            axum::http::Method::POST,
            "/api/admin/trust/verify",
            json!({ "id": "signed" }),
        )
        .await;
        assert_eq!(verify_tampered.status(), StatusCode::OK);
        let tampered_body = json_body(verify_tampered).await;
        assert_eq!(tampered_body["ok"], true);
        assert_eq!(tampered_body["verify_disk"], true);
        assert_eq!(tampered_body["audited"], true);
        assert_eq!(tampered_body["item"]["state"], "tampered");
        assert_eq!(tampered_body["item"]["verified"], false);
        assert_eq!(tampered_body["item"]["reason"], "content_mismatch");

        std::fs::write(&item_file, b"trusted bytes").unwrap();
        let verify_clean = routed_json_request(
            &fixture.state,
            axum::http::Method::POST,
            "/api/admin/trust/verify",
            json!({ "id": "signed", "verify_disk": true }),
        )
        .await;
        assert_eq!(verify_clean.status(), StatusCode::OK);
        let clean_body = json_body(verify_clean).await;
        assert_eq!(clean_body["item"]["state"], "verified");
        assert_eq!(clean_body["item"]["verified"], true);

        let lock_path = data.join("00_meta/locks/unsigned.json");
        let manifest_path = data.join("manifest.json");
        let lock_before = std::fs::read(&lock_path).unwrap();
        let manifest_before = std::fs::read(&manifest_path).unwrap();
        let key_path = fixture.root.join("private.pkey");
        crate::trust::test_support::test_key()
            .write_private_key_file(&key_path)
            .unwrap();
        let sign = routed_json_request(
            &fixture.state,
            axum::http::Method::POST,
            "/api/admin/trust/sign",
            json!({
                "id": "unsigned",
                "key_path": key_path.display().to_string(),
                "name": "Admin Publisher",
                "signed_at": "2026-12-24T00:00:00Z",
            }),
        )
        .await;
        assert_eq!(sign.status(), StatusCode::OK);
        let sign_body = json_body(sign).await;
        assert_eq!(sign_body["ok"], true);
        assert_eq!(sign_body["audited"], true);
        assert_eq!(sign_body["item"]["state"], "verified");
        assert_eq!(
            sign_body["sidecar"]["publisher"]["key_id"],
            crate::trust::test_support::test_key().key_id()
        );
        assert_eq!(
            sign_body["sidecar"]["content_root"],
            sign_body["item"]["content_root"]
        );
        assert!(!sign_body.to_string().contains("PRIVATE KEY"));
        assert_eq!(std::fs::read(&lock_path).unwrap(), lock_before);
        assert_eq!(std::fs::read(&manifest_path).unwrap(), manifest_before);
        assert!(data.join("00_meta/trust/items/unsigned.json").exists());

        let audit = crate::trust::audit_events(fixture.state.config.state_dir()).unwrap();
        assert!(audit
            .iter()
            .any(|event| event.action == "verify" && event.item_id == "signed"));
        assert!(audit
            .iter()
            .any(|event| event.action == "sign" && event.item_id == "unsigned"));

        let recover = routed_json_request(
            &fixture.state,
            axum::http::Method::POST,
            "/api/admin/trust/recover",
            json!({ "id": "unsigned" }),
        )
        .await;
        assert_eq!(recover.status(), StatusCode::OK);
        let recover_body = json_body(recover).await;
        assert_eq!(recover_body["ok"], false);
        let _ = std::fs::remove_dir_all(&fixture.root);
    }

    #[test]
    fn git_zip_contains_locked_files_and_rejects_unsafe_paths() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("arca-zip-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("README.md"), b"hello").unwrap();
        std::fs::write(root.join("src/main.rs"), b"fn main() {}").unwrap();

        let out = root.join("cache").join("test.zip");
        let files = vec![
            FileEntry {
                path: "README.md".to_string(),
                size: 5,
                sha256: String::new(),
            },
            FileEntry {
                path: "src/main.rs".to_string(),
                size: 12,
                sha256: String::new(),
            },
        ];
        build_git_zip(&root, &files, &out).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        assert!(archive.by_name("README.md").is_ok());
        assert!(archive.by_name("src/main.rs").is_ok());

        let unsafe_path = vec![FileEntry {
            path: "../outside.txt".to_string(),
            size: 0,
            sha256: String::new(),
        }];
        assert!(build_git_zip(&root, &unsafe_path, &root.join("cache").join("bad.zip")).is_err());

        let wrong_size = vec![FileEntry {
            path: "README.md".to_string(),
            size: 999,
            sha256: String::new(),
        }];
        assert!(build_git_zip(&root, &wrong_size, &root.join("cache").join("bad2.zip")).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
