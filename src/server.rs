use crate::config::Config;
use crate::control::Control;
use crate::index::{ArchiveIndex, FileEntry, Item};
use crate::jobs::JobManager;
use axum::{
    body::{to_bytes, Body},
    extract::{ConnectInfo, Path, Query, Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::RwLock;
use tower::ServiceExt;
use tower_http::{services::ServeFile, trace::TraceLayer};
use tracing::warn;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub index: Arc<RwLock<Arc<ArchiveIndex>>>,
    pub control: Arc<RwLock<Control>>,
    pub jobs: Arc<JobManager>,
    pub token: Arc<String>,
    pub started: Instant,
    /// Serializes manifest changes: preview and apply must not overlap,
    /// even with multiple admin tabs open.
    pub manifest_lock: Arc<tokio::sync::Mutex<()>>,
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
        .fallback(fallback)
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .layer(
            TraceLayer::new_for_http().make_span_with(|req: &axum::http::Request<Body>| {
                tracing::info_span!("http", method = %req.method(), path = %req.uri().path())
            }),
        )
        .with_state(state)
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
            if supplied != admin_token {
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

    if path == "/" || path == "/health" {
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
        .map(|t| t == state.token.as_str())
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
                        percent_decode_str(v).decode_utf8_lossy().as_ref() == state.token.as_str()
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

#[derive(Debug, Default, Deserialize)]
struct CatalogQuery {
    #[serde(default)]
    full: bool,
    #[serde(default)]
    complete: Option<bool>,
    #[serde(default)]
    kind: Option<String>,
}

async fn catalog(
    State(state): State<AppState>,
    Query(query): Query<CatalogQuery>,
) -> impl IntoResponse {
    let index = state.index.read().await.clone();
    let mut items = index.items.clone();
    if let Some(complete) = query.complete {
        items.retain(|i| i.complete == complete);
    }
    if let Some(kind) = &query.kind {
        items.retain(|i| i.kind.eq_ignore_ascii_case(kind));
    }
    if !query.full {
        for item in &mut items {
            item.files.clear();
        }
    }
    Json(json!({
        "schema": index.schema,
        "generated_at": index.generated_at,
        "volumes": index.volumes,
        "items": items,
        "totals": {
            "items": index.items.len(),
            "complete": index.complete_count(),
            "bytes_complete": index.total_bytes_complete(),
        }
    }))
}

async fn item_detail(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let index = state.index.read().await.clone();
    match index.items.iter().find(|i| i.id == id) {
        Some(item) => Json(item).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "item not found", "id": id })),
        )
            .into_response(),
    }
}

async fn public_doc(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match crate::docs::get_doc(&state.config, &id) {
        Some(doc) => Json(doc).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "documentation not available", "id": id })),
        )
            .into_response(),
    }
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
    if !item.complete {
        return error_response(StatusCode::CONFLICT, "item not yet complete");
    }
    let Some(rel) = normalize_rel(&raw_path) else {
        return error_response(StatusCode::BAD_REQUEST, "invalid path");
    };
    serve_item_path(&state, item, rel, req).await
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
        let Some(item) = find_hf_item(&index, &repo, Some(&revision), kind) else {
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
            let Some(item) = find_hf_item(&index, &repo, revision.as_deref(), kind) else {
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
            let Some(item) = find_hf_item(&index, &repo, Some(&revision), kind) else {
                return error_response(StatusCode::NOT_FOUND, "repository or revision not found");
            };
            Json(hf_tree_entries(item, query.recursive, path.as_deref())).into_response()
        }
        HfRoute::PathsInfo { .. } => {
            error_response(StatusCode::METHOD_NOT_ALLOWED, "use POST for paths-info")
        }
        HfRoute::Refs { repo } => {
            let index = state.index.read().await.clone();
            let Some(item) = find_hf_item(&index, &repo, None, kind) else {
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
    index: &'a ArchiveIndex,
    repo: &str,
    revision: Option<&str>,
    kind: &str,
) -> Option<&'a Item> {
    index.items.iter().find(|item| {
        item.complete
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
    let Some(item) = find_hf_item(&index, &repo, Some(&revision), kind) else {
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
const INDEX_JS: &str = include_str!("web/app.js");

async fn index_page() -> Response {
    let mut response = Html(
        INDEX_HTML
            .replace("/*{{CSS}}*/", INDEX_CSS)
            .replace("/*{{JS}}*/", INDEX_JS),
    )
    .into_response();
    // The HTML carries the whole UI. Do not let a browser keep an older build
    // in its heuristic cache after the executable is upgraded.
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
