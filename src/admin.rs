use crate::control::Control;
use crate::docs;
use crate::engine::{self, PlanStatus};
use crate::import::ImportMode;
use crate::index::human_bytes;
use crate::jobs::log_tail;
use crate::llm::{self, ChatRequest};
use crate::server::AppState;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::time::Instant;

/// Provider and task tests may have to wait for a cold model load. The normal
/// chat timeout stays short; the admin test buttons get a longer budget.
const TEST_TIMEOUT_SECS: u64 = 900;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/status", get(status))
        .route("/plan", post(plan_preview))
        .route("/control", get(get_control).put(put_control))
        .route("/providers/models", post(provider_models))
        .route("/providers/test", post(provider_test))
        .route("/tasks/test", post(task_test))
        .route("/jobs", get(jobs_list).post(job_create))
        .route("/jobs/{id}", get(job_detail))
        .route("/jobs/{id}/{action}", post(job_action))
        .route("/jobs/{id}/log", get(job_log))
        .route("/docs", get(docs_list))
        .route("/docs/generate", post(docs_generate))
        .merge(crate::planning::router())
        .route("/proposals", get(proposals_list))
        .route("/proposals/{id}", get(proposal_get))
        .route("/proposals/{id}/approve", post(proposal_approve))
        .route("/proposals/{id}/reject", post(proposal_reject))
        .route("/index", post(index_rebuild))
        .route("/sources/scan", post(source_scan))
        .route("/fs/list", post(fs_list))
        .route("/fs/usage", post(fs_usage))
        .route("/import/preview", post(import_preview))
        .route("/import/apply", post(import_apply))
        .route("/sharing/status", get(sharing_status))
        .route("/sharing/enable", post(sharing_enable))
        .route("/sharing/disable", post(sharing_disable))
        .route("/sharing/start", post(sharing_start))
        .route("/sharing/stop", post(sharing_stop))
        .route("/sharing/pause", post(sharing_pause))
        .route("/sharing/cancel", post(sharing_cancel))
        .route("/sharing/resume", post(sharing_resume))
        .route("/sharing/backfill", post(sharing_backfill))
        .route(
            "/sharing/reachability/reprobe",
            post(sharing_reachability_reprobe),
        )
        .route(
            "/sharing/reachability/cleanup",
            post(sharing_reachability_cleanup),
        )
}

fn ok(value: Value) -> Response {
    Json(value).into_response()
}

fn bad(message: impl std::fmt::Display) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.to_string() })),
    )
        .into_response()
}

fn internal(message: impl std::fmt::Display) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": message.to_string() })),
    )
        .into_response()
}

fn string_list(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str())
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn dedupe_ids(ids: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
}

fn text_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}

fn text_list(value: &Value, key: &str) -> Vec<String> {
    match value.get(key) {
        Some(Value::Array(_)) => string_list(value, key),
        Some(Value::String(text)) => text
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Read-only preview of what a selection would contain. The same
/// `engine::select_items` and plan calculation used by the CLI, exposed to the
/// admin UI so the user can inspect disk, reserve and budget before queueing.
async fn plan_preview(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let requested = text_field(&body, "volume");
    let volume = if requested.is_empty() {
        match state.config.volumes.first() {
            Some(volume) => volume,
            None => return bad("no volume configured"),
        }
    } else {
        match state.config.volume(&requested) {
            Some(volume) => volume,
            None => return bad(format!("volume {requested} not configured")),
        }
    };

    let tier = {
        let value = text_field(&body, "tier");
        if value.is_empty() {
            "core".to_string()
        } else {
            value
        }
    };
    if !matches!(tier.as_str(), "core" | "extended" | "optional" | "all") {
        return bad(format!("invalid tier {tier}"));
    }
    let kind = text_field(&body, "kind");
    let category = text_field(&body, "category");
    let only = text_list(&body, "only");
    let include_optional = body
        .get("include_optional")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let options = engine::SelectionOptions {
        tier,
        only,
        kind: if kind.is_empty() { None } else { Some(kind) },
        category: if category.is_empty() {
            None
        } else {
            Some(category)
        },
        include_optional,
    };

    match engine::plan(&state.config, &options, Some(&volume.id)) {
        Ok(report) => {
            let rows: Vec<Value> = report
                .rows
                .iter()
                .map(|row| {
                    let status = match row.status {
                        PlanStatus::Complete => "complete",
                        PlanStatus::Planned => "planned",
                        PlanStatus::Unsupported => "unsupported",
                    };
                    json!({
                        "id": row.id,
                        "kind": row.kind,
                        "tier": row.tier,
                        "target": row.target,
                        "expected_bytes": row.expected_bytes,
                        "status": status,
                        "detail": row.detail,
                    })
                })
                .collect();
            let complete = report
                .rows
                .iter()
                .filter(|row| matches!(row.status, PlanStatus::Complete))
                .count();
            let planned = report
                .rows
                .iter()
                .filter(|row| matches!(row.status, PlanStatus::Planned))
                .count();
            let unsupported = report
                .rows
                .iter()
                .filter(|row| matches!(row.status, PlanStatus::Unsupported))
                .count();
            let missing_bytes = report.selected_bytes.saturating_sub(report.complete_bytes);
            let required_bytes = missing_bytes.saturating_add(report.reserve_bytes);
            let over_budget = report.selected_bytes > report.budget_bytes;
            let insufficient_space = required_bytes > report.free_bytes;
            ok(json!({
                "ok": true,
                "volume": {
                    "id": report.volume,
                    "root": report.root.display().to_string(),
                    "read_only": volume.read_only,
                },
                "selection": {
                    "tier": options.tier,
                    "kind": options.kind,
                    "category": options.category,
                    "only": options.only,
                    "include_optional": options.include_optional,
                },
                "counts": {
                    "manifest": report.manifest_items,
                    "selected": report.rows.len(),
                    "complete": complete,
                    "planned": planned,
                    "unsupported": unsupported,
                },
                "summary": {
                    "selected_bytes": report.selected_bytes,
                    "complete_bytes": report.complete_bytes,
                    "missing_bytes": missing_bytes,
                    "free_bytes": report.free_bytes,
                    "reserve_bytes": report.reserve_bytes,
                    "budget_bytes": report.budget_bytes,
                    "required_bytes": required_bytes,
                    "budget_left_bytes": report.budget_bytes.saturating_sub(report.selected_bytes),
                    "over_budget": over_budget,
                    "insufficient_space": insufficient_space,
                },
                "rows": rows,
            }))
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn status(State(state): State<AppState>) -> Response {
    let archive = state.index.read().await.clone();
    let control = state.control.read().await.clone();
    let jobs = state.jobs.summary();
    let proposals = docs::list_proposals(&state.config);
    let pending = proposals
        .iter()
        .filter(|proposal| proposal.get("status").and_then(|v| v.as_str()) == Some("pending"))
        .count();
    let docs_count = docs::list_docs(&state.config, &archive)
        .iter()
        .filter(|doc| doc.get("has_docs").and_then(|v| v.as_bool()) == Some(true))
        .count();
    ok(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "admin_enabled": state.config.admin_enabled(),
        "admin_token_required": !state.config.admin_token().is_empty(),
        "loopback_only": state.config.admin_token().is_empty(),
        "bind": state.config.server.bind,
        "state_dir": state.config.state_dir().display().to_string(),
        "engine": {
            "reserve_gb": control.engine.reserve_gb,
            "download_jobs": control.engine.download_jobs,
        },
        "index": {
            "items": archive.items.len(),
            "complete": archive.complete_count(),
            "bytes": archive.total_bytes_complete(),
            "human": human_bytes(archive.total_bytes_complete()),
            "generated_at": archive.generated_at,
        },
        "providers": control.providers.len(),
        "tasks_enabled": {
            "docs": control.tasks.docs.enabled,
            "tags": control.tasks.tags.enabled,
            "curator": control.tasks.curator.enabled,
        },
        "docs": docs_count,
        "proposals_pending": pending,
        "jobs": jobs,
        "sharing": state.jobs.sharing_status(),
    }))
}

async fn get_control(State(state): State<AppState>) -> Response {
    let control = state.control.read().await.clone();
    ok(json!({
        "control": control.masked(),
        "admin_token_required": !state.config.admin_token().is_empty(),
    }))
}

async fn put_control(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let previous = state.control.read().await.clone();
    let mut next: Control = match serde_json::from_value(body) {
        Ok(control) => control,
        Err(err) => return bad(format!("invalid configuration: {err}")),
    };
    next.merge_secrets(&previous);
    next.merge_discovery(&previous);
    next.normalize_paths(&state.config);
    let errors = next.validate();
    if !errors.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid configuration", "details": errors })),
        )
            .into_response();
    }
    if let Err(err) = next.save(&state.config) {
        return internal(format!("failed to save configuration: {err:#}"));
    }
    *state.control.write().await = next.clone();
    ok(json!({ "ok": true, "control": next.masked() }))
}

async fn provider_by_id(
    state: &AppState,
    id: &str,
) -> Option<(crate::control::Provider, Option<String>)> {
    let control = state.control.read().await;
    control
        .provider(id)
        .map(|provider| (provider.clone(), control.key_for(provider)))
}

async fn provider_models(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(id) = body.get("provider").and_then(|v| v.as_str()) else {
        return bad("missing provider");
    };
    let Some((provider, key)) = provider_by_id(&state, id).await else {
        return bad(format!("provider {id} not found"));
    };
    match llm::discover_models(&provider, key.as_deref()).await {
        Ok(catalog) => {
            let fetched_at = catalog.fetched_at.clone();
            let mut next = state.control.read().await.clone();
            let Some(current) = next.provider(&provider.id) else {
                return bad(format!("provider {id} was removed during discovery"));
            };
            if current.base_url.trim_end_matches('/') != provider.base_url.trim_end_matches('/') {
                return bad("provider changed during discovery; retry");
            }
            next.set_model_catalog(&provider.id, catalog.models.clone(), fetched_at.clone());
            if let Err(err) = next.save(&state.config) {
                return internal(format!("failed to save model catalog: {err:#}"));
            }
            *state.control.write().await = next.clone();
            let models: Vec<String> = catalog
                .models
                .iter()
                .map(|model| model.id.clone())
                .collect();
            ok(json!({
                "ok": true,
                "provider": provider.id,
                "source": catalog.source,
                "fetched_at": fetched_at,
                "models": models,
                "count": catalog.models.len(),
                "catalog": catalog.models,
                "warnings": catalog.warnings,
                "control": next.masked(),
            }))
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn provider_test(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(id) = body.get("provider").and_then(|v| v.as_str()) else {
        return bad("missing provider");
    };
    let Some((provider, key)) = provider_by_id(&state, id).await else {
        return bad(format!("provider {id} not found"));
    };
    let model = body
        .get("model")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| provider.models.first().cloned());
    let Some(model) = model else {
        return bad("no model specified and no saved model for the provider");
    };
    let started = Instant::now();
    let request = ChatRequest {
        model: model.clone(),
        system: "You are a test endpoint. Reply only with OK.".to_string(),
        user: "ping".to_string(),
        max_tokens: 64,
        temperature: 0.0,
    };
    match llm::chat_with_timeout(&provider, key.as_deref(), &request, TEST_TIMEOUT_SECS).await {
        Ok(reply) => {
            let reply = llm::truncate(&reply, 200);
            let note = if reply.trim().is_empty() {
                "the model returned no text; the tokens may have gone to reasoning"
            } else {
                ""
            };
            ok(json!({
                "ok": true,
                "provider": provider.id,
                "model": model,
                "latency_ms": started.elapsed().as_millis(),
                "reply": reply,
                "note": note,
            }))
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn task_test(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(name) = body.get("task").and_then(|v| v.as_str()) else {
        return bad("missing task");
    };
    let control = state.control.read().await.clone();
    let Some(task) = control.task(name) else {
        return bad(format!("unknown task {name}"));
    };
    let Some(provider) = control.provider(&task.provider) else {
        return bad(format!("provider {} not found", task.provider));
    };
    let model = if task.model.is_empty() {
        provider.models.first().cloned().unwrap_or_default()
    } else {
        task.model.clone()
    };
    if model.is_empty() {
        return bad("missing model for the task");
    }
    let key = control.key_for(provider);
    let started = Instant::now();
    let request = ChatRequest {
        model: model.clone(),
        system: "Reply ONLY with a valid JSON object.".to_string(),
        user: "Return exactly {\"ok\":true,\"task\":\"test\"} with no other text.".to_string(),
        max_tokens: task.max_tokens.clamp(128, 512),
        temperature: 0.0,
    };
    match llm::chat_with_timeout(provider, key.as_deref(), &request, TEST_TIMEOUT_SECS).await {
        Ok(reply) => {
            let parsed = llm::extract_json(&reply);
            let json_valid = parsed.is_ok();
            let error = parsed.err().map(|e| e.to_string()).unwrap_or_default();
            let error = if error.is_empty() && reply.trim().is_empty() {
                "the model returned no text; the tokens may have gone to reasoning".to_string()
            } else {
                error
            };
            ok(json!({
                "ok": json_valid,
                "provider": provider.id,
                "model": model,
                "latency_ms": started.elapsed().as_millis(),
                "json_valid": json_valid,
                "reply": llm::truncate(&reply, 400),
                "error": error,
            }))
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn jobs_list(State(state): State<AppState>) -> Response {
    ok(json!({
        "jobs": state.jobs.list(),
        "summary": state.jobs.summary(),
    }))
}

async fn job_detail(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.jobs.get(&id) {
        Some(job) => ok(json!({ "job": job })),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "job not found" })),
        )
            .into_response(),
    }
}

async fn job_create(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(kind) = body.get("kind").and_then(|v| v.as_str()) else {
        return bad("missing job kind");
    };
    let mut item_ids = string_list(&body, "item_ids");
    dedupe_ids(&mut item_ids);
    let mut params = body.get("params").cloned().unwrap_or_else(|| json!({}));
    let archive = state.index.read().await.clone();
    let control = state.control.read().await.clone();

    if matches!(kind, "download" | "verify") {
        if item_ids.is_empty() {
            return bad("no items selected");
        }
        let requested = params
            .get("volume")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let target_volume = if requested.is_empty() {
            archive
                .items
                .iter()
                .find(|item| item.id == item_ids[0])
                .map(|item| item.volume.clone())
                .unwrap_or_default()
        } else {
            requested
        };
        if target_volume.is_empty() || state.config.volume(&target_volume).is_none() {
            return bad(format!("volume {target_volume} not configured"));
        }
        if kind == "download" {
            if let Some(volume) = state.config.volume(&target_volume) {
                if volume.read_only {
                    return bad(format!(
                        "volume {} is read-only: enable write access in the configuration",
                        volume.id
                    ));
                }
            }
        }
        for id in &item_ids {
            match archive.items.iter().find(|item| &item.id == id) {
                Some(item) if item.volume == target_volume => {}
                Some(item) => {
                    return bad(format!(
                        "item {id} is on volume {}, not {target_volume}: a job stays on a single volume",
                        item.volume
                    ))
                }
                None => return bad(format!("item {id} not found")),
            }
        }
        params["volume"] = json!(target_volume);
    }

    match kind {
        "download" => {
            let force = params
                .get("force")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            for id in &item_ids {
                let Some(item) = archive.items.iter().find(|item| &item.id == id) else {
                    return bad(format!("item {id} not found"));
                };
                if item.complete && !force {
                    return bad(format!(
                        "item {id} is already complete; use force to download it again"
                    ));
                }
            }
        }
        "verify" => {
            for id in &item_ids {
                match archive.items.iter().find(|item| &item.id == id) {
                    Some(item) if item.complete => {}
                    Some(_) => return bad(format!("item {id} is not complete")),
                    None => return bad(format!("item {id} not found")),
                }
            }
        }
        "docs" => {
            if item_ids.is_empty() {
                return bad("no items specified");
            }
            if !control.tasks.docs.enabled {
                return bad(
                    "docs task disabled: configure a provider and model in the Engines tab",
                );
            }
            for id in &item_ids {
                if !archive.items.iter().any(|item| &item.id == id) {
                    return bad(format!("item {id} not found"));
                }
            }
        }
        "index" => {}
        "import_scan" => {
            let Some(path) = params.get("path").and_then(|v| v.as_str()) else {
                return bad("missing path");
            };
            if !PathBuf::from(path).is_dir() {
                return bad(format!("folder not accessible: {path}"));
            }
        }
        "import" => {
            let Some(source) = params.get("source").and_then(|v| v.as_str()) else {
                return bad("missing source folder");
            };
            if !std::path::Path::new(source).is_dir() {
                return bad(format!("folder not accessible: {source}"));
            }
            let id = params
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if id.is_empty() {
                return bad("missing id");
            }
            let mode = params
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("adopt");
            let mode = match ImportMode::parse(mode) {
                Ok(mode) => mode,
                Err(err) => return bad(format!("{err:#}")),
            };
            let requested = params
                .get("volume")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let volume_id = if requested.is_empty() {
                state
                    .config
                    .volumes
                    .first()
                    .map(|volume| volume.id.clone())
                    .unwrap_or_default()
            } else {
                requested
            };
            let Some(volume) = state.config.volume(&volume_id) else {
                return bad(format!("volume {volume_id} not configured"));
            };
            if volume.read_only {
                return bad(format!(
                    "volume {} is read-only: enable write access in the configuration",
                    volume.id
                ));
            }
            if mode != ImportMode::Adopt
                && params
                    .get("target")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .is_empty()
            {
                return bad("target required for copy, hardlink and move");
            }
            params["volume"] = json!(volume_id);
        }
        _ => return bad(format!("unsupported job kind: {kind}")),
    }
    match state.jobs.enqueue(
        kind,
        item_ids,
        params,
        body.get("title")
            .and_then(|v| v.as_str())
            .map(|v| v.to_string()),
    ) {
        Ok(job) => ok(json!({ "ok": true, "job": job })),
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn job_action(
    State(state): State<AppState>,
    Path((id, action)): Path<(String, String)>,
) -> Response {
    let result = match action.as_str() {
        "pause" => state.jobs.pause(&id).map(|_| json!({ "ok": true })),
        "resume" => state.jobs.resume(&id).map(|_| json!({ "ok": true })),
        "cancel" => state.jobs.cancel(&id).map(|_| json!({ "ok": true })),
        "retry" => state
            .jobs
            .retry(&id)
            .map(|job| json!({ "ok": true, "job": job })),
        _ => Err(anyhow::anyhow!("unknown action: {action}")),
    };
    match result {
        Ok(value) => {
            let job = state.jobs.get(&id);
            ok(json!({ "result": value, "job": job }))
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

#[derive(Debug, Deserialize)]
struct LogQuery {
    #[serde(default = "default_tail")]
    tail: usize,
}

fn default_tail() -> usize {
    400
}

async fn job_log(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Response {
    let Some(job) = state.jobs.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "job not found" })),
        )
            .into_response();
    };
    let log = log_tail(std::path::Path::new(&job.log_path), query.tail.min(5000));
    ok(json!({ "id": id, "log": log, "status": job.status }))
}

async fn docs_list(State(state): State<AppState>) -> Response {
    let archive = state.index.read().await.clone();
    ok(json!({ "items": docs::list_docs(&state.config, &archive) }))
}

async fn docs_generate(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let control = state.control.read().await.clone();
    if !control.tasks.docs.enabled {
        return bad("docs task disabled: configure a provider and model in the Engines tab");
    }
    let mut item_ids = string_list(&body, "item_ids");
    if let Some(id) = body.get("id").and_then(|v| v.as_str()) {
        item_ids.push(id.to_string());
    }
    dedupe_ids(&mut item_ids);
    let archive = state.index.read().await.clone();
    if body.get("all").and_then(|v| v.as_bool()).unwrap_or(false) {
        for item in archive.items.iter().filter(|item| item.complete) {
            if docs::get_doc(&state.config, &item.id).is_none() {
                item_ids.push(item.id.clone());
            }
        }
        dedupe_ids(&mut item_ids);
    }
    if item_ids.is_empty() {
        return bad("no items to document");
    }
    for id in &item_ids {
        if !archive.items.iter().any(|item| &item.id == id) {
            return bad(format!("item {id} not found"));
        }
    }
    match state.jobs.enqueue(
        "docs",
        item_ids,
        json!({ "manual": true }),
        Some("Manual documentation".to_string()),
    ) {
        Ok(job) => ok(json!({ "ok": true, "job": job })),
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn proposals_list(State(state): State<AppState>) -> Response {
    let archive = state.index.read().await.clone();
    let mut proposals = docs::list_proposals(&state.config);
    for proposal in &mut proposals {
        let item_id = proposal
            .get("item_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let signature = archive
            .items
            .iter()
            .find(|item| item.id == item_id)
            .map(docs::signature);
        let source_signature = proposal
            .get("source_signature")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        proposal["stale"] = json!(signature
            .map(|signature| signature != source_signature)
            .unwrap_or(true));
    }
    ok(json!({ "proposals": proposals }))
}

async fn proposal_get(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(proposal) = docs::get_proposal(&state.config, &id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "proposal not found" })),
        )
            .into_response();
    };
    let archive = state.index.read().await.clone();
    let stale = archive
        .items
        .iter()
        .find(|item| item.id == proposal.item_id)
        .map(|item| docs::signature(item) != proposal.source_signature)
        .unwrap_or(true);
    let mut value = serde_json::to_value(&proposal).unwrap_or_else(|_| json!({}));
    value["stale"] = json!(stale);
    ok(json!({ "proposal": value }))
}

async fn proposal_approve(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let apply_tags = body
        .get("apply_tags")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    let archive = state.index.read().await.clone();
    match docs::approve(&state.config, &archive, &id, apply_tags, force) {
        Ok(mut value) => {
            if apply_tags {
                match state.jobs.rebuild_index().await {
                    Ok(index) => {
                        value["index"] = json!({
                            "items": index.items.len(),
                            "complete": index.complete_count(),
                        });
                    }
                    Err(err) => {
                        value["warning"] =
                            json!(format!("curation applied, index not updated: {err:#}"));
                    }
                }
            }
            ok(value)
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn proposal_reject(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let reason = body
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("rejected by the user");
    match docs::reject(&state.config, &id, reason) {
        Ok(value) => ok(value),
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn index_rebuild(State(state): State<AppState>) -> Response {
    match state.jobs.rebuild_index().await {
        Ok(index) => ok(json!({
            "ok": true,
            "items": index.items.len(),
            "complete": index.complete_count(),
            "bytes": index.total_bytes_complete(),
            "human": human_bytes(index.total_bytes_complete()),
            "generated_at": index.generated_at,
        })),
        Err(err) => internal(format!("index not updated: {err:#}")),
    }
}

async fn source_scan(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(path) = body.get("path").and_then(|v| v.as_str()) else {
        return bad("missing path");
    };
    if !PathBuf::from(path).is_dir() {
        return bad(format!("folder not accessible: {path}"));
    }
    let params = json!({
        "path": path,
        "depth": body.get("depth").cloned().unwrap_or(json!(12)),
        "max_entries": body.get("max_entries").cloned().unwrap_or(json!(200000)),
    });
    match state.jobs.enqueue(
        "import_scan",
        Vec::new(),
        params,
        Some(format!("Scan {}", path)),
    ) {
        Ok(job) => ok(json!({ "ok": true, "job": job })),
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn fs_list(Json(body): Json<Value>) -> Response {
    let requested = body
        .get("path")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if requested.is_empty() {
        return ok(json!({
            "ok": true,
            "path": "",
            "parent": "",
            "roots": fs_roots(),
            "entries": [],
        }));
    }
    let directory = PathBuf::from(&requested);
    if !directory.is_absolute() {
        return bad("an absolute path is required: pick a drive or type the full path");
    }
    if !directory.is_dir() {
        return bad(format!("folder not accessible: {requested}"));
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    let read_dir = match std::fs::read_dir(&directory) {
        Ok(read_dir) => read_dir,
        Err(err) => return bad(format!("cannot read {requested}: {err}")),
    };
    for entry in read_dir {
        if entries.len() >= 2000 {
            truncated = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('$') || name == "System Volume Information" {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let is_dir = file_type.is_dir();
        if !is_dir && !file_type.is_file() {
            continue;
        }
        let size = if is_dir {
            0
        } else {
            entry.metadata().map(|meta| meta.len()).unwrap_or(0)
        };
        entries.push(json!({
            "name": name,
            "path": entry.path().to_string_lossy(),
            "dir": is_dir,
            "size": size,
        }));
    }
    entries.sort_by(|left, right| {
        let left_dir = left.get("dir").and_then(Value::as_bool).unwrap_or(false);
        let right_dir = right.get("dir").and_then(Value::as_bool).unwrap_or(false);
        right_dir.cmp(&left_dir).then_with(|| {
            let left_name = left
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let right_name = right
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            left_name.cmp(&right_name)
        })
    });
    let parent = directory
        .parent()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    ok(json!({
        "ok": true,
        "path": directory.to_string_lossy(),
        "parent": parent,
        "roots": fs_roots(),
        "entries": entries,
        "truncated": truncated,
    }))
}

#[derive(Default)]
struct UsageScan {
    bytes: u64,
    files: u64,
    dirs: u64,
    skipped: u64,
    errors: u64,
    entries: u64,
    truncated: bool,
}

const FS_USAGE_MAX_ENTRIES: u64 = 150_000;
const FS_USAGE_BUDGET_MS: u128 = 6_000;

/// Metadata-only recursive size. It never opens files or reads their content,
/// so it is safe to call while another process is writing elsewhere in the
/// archive. Symlinks are skipped to avoid loops and surprises.
fn scan_usage(root: &FsPath, started: Instant) -> UsageScan {
    let mut out = UsageScan::default();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        if out.truncated {
            break;
        }
        let read_dir = match std::fs::read_dir(&directory) {
            Ok(read_dir) => read_dir,
            Err(_) => {
                out.errors += 1;
                continue;
            }
        };
        for entry in read_dir {
            if out.entries >= FS_USAGE_MAX_ENTRIES
                || started.elapsed().as_millis() > FS_USAGE_BUDGET_MS
            {
                out.truncated = true;
                break;
            }
            out.entries += 1;
            let Ok(entry) = entry else {
                out.errors += 1;
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('$') || name == "System Volume Information" {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                out.errors += 1;
                continue;
            };
            if file_type.is_symlink() {
                out.skipped += 1;
                continue;
            }
            if file_type.is_dir() {
                out.dirs += 1;
                stack.push(entry.path());
            } else if file_type.is_file() {
                match entry.metadata() {
                    Ok(meta) => {
                        out.files += 1;
                        out.bytes = out.bytes.saturating_add(meta.len());
                    }
                    Err(_) => out.errors += 1,
                }
            }
        }
    }
    out
}

/// Lightweight folder weight for the import field and the browser. A full
/// recursive hash belongs to the import preview; this endpoint only walks
/// metadata, with an entry and time cap, so empty folders are obvious before
/// hashing hundreds of gigabytes.
async fn fs_usage(Json(body): Json<Value>) -> Response {
    let requested = body
        .get("path")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if requested.is_empty() {
        return bad("a folder path is required");
    }
    let directory = PathBuf::from(&requested);
    if !directory.is_absolute() {
        return bad("an absolute path is required: pick a drive or type the full path");
    }
    if !directory.is_dir() {
        return bad(format!("folder not accessible: {requested}"));
    }
    let display = directory.to_string_lossy().to_string();
    let started = Instant::now();
    let scan = match tokio::task::spawn_blocking(move || scan_usage(&directory, started)).await {
        Ok(scan) => scan,
        Err(err) => return internal(format!("folder scan failed: {err}")),
    };
    ok(json!({
        "ok": true,
        "path": display,
        "bytes": scan.bytes,
        "files": scan.files,
        "dirs": scan.dirs,
        "skipped": scan.skipped,
        "errors": scan.errors,
        "truncated": scan.truncated,
        "elapsed_ms": started.elapsed().as_millis(),
    }))
}

fn fs_roots() -> Vec<Value> {
    #[cfg(windows)]
    {
        let mut roots = Vec::new();
        for letter in b'A'..=b'Z' {
            let path = format!("{}:\\", letter as char);
            if FsPath::new(&path).exists() {
                roots.push(json!({ "name": path.clone(), "path": path }));
            }
        }
        roots
    }
    #[cfg(not(windows))]
    {
        let mut roots = vec![json!({ "name": "/", "path": "/" })];
        for candidate in ["/mnt", "/media", "/home"] {
            if FsPath::new(candidate).is_dir() {
                roots.push(json!({ "name": candidate, "path": candidate }));
            }
        }
        roots
    }
}

async fn import_preview(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    enqueue_import(&state, body, true)
}

async fn import_apply(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    if body.get("confirm").and_then(|value| value.as_bool()) != Some(true) {
        return bad("missing confirmation: send confirm=true to actually import");
    }
    enqueue_import(&state, body, false)
}

fn enqueue_import(state: &AppState, body: Value, dry_run: bool) -> Response {
    let Some(source) = body.get("source").and_then(|v| v.as_str()) else {
        return bad("missing source folder");
    };
    let source = source.trim();
    if !std::path::Path::new(source).is_dir() {
        return bad(format!("folder not accessible: {source}"));
    }
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
    if id.is_empty() {
        return bad("missing id");
    }
    let mode = match ImportMode::parse(body.get("mode").and_then(|v| v.as_str()).unwrap_or("copy"))
    {
        Ok(mode) => mode,
        Err(err) => return bad(format!("{err:#}")),
    };
    let requested = body
        .get("volume")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let volume_id = if requested.is_empty() {
        state
            .config
            .volumes
            .first()
            .map(|volume| volume.id.clone())
            .unwrap_or_default()
    } else {
        requested
    };
    let Some(volume) = state.config.volume(&volume_id) else {
        return bad(format!("volume {volume_id} not configured"));
    };
    if volume.read_only {
        return bad(format!(
            "volume {} is read-only: enable write access in the configuration",
            volume.id
        ));
    }
    let target = body
        .get("target")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if mode != ImportMode::Adopt && target.is_empty() {
        return bad("target required for copy, hardlink and move");
    }
    let params = json!({
        "source": source,
        "id": id,
        "mode": mode,
        "volume": volume_id,
        "target": target,
        "kind": body.get("kind").and_then(|v| v.as_str()).filter(|value| !value.trim().is_empty()).unwrap_or("manual"),
        "tier": body.get("tier").and_then(|v| v.as_str()).filter(|value| !value.trim().is_empty()).unwrap_or("core"),
        "repo": body.get("repo").and_then(|v| v.as_str()).unwrap_or(""),
        "force": body.get("force").and_then(|v| v.as_bool()).unwrap_or(false),
        "dry_run": dry_run,
    });
    let title = if dry_run {
        format!("Import preview {id}")
    } else {
        format!("Import {id}")
    };
    match state
        .jobs
        .enqueue("import", Vec::new(), params, Some(title))
    {
        Ok(job) => ok(json!({ "ok": true, "job": job })),
        Err(err) => bad(format!("{err:#}")),
    }
}

fn share_ids(body: &Value) -> Option<Vec<String>> {
    let mut ids = string_list(body, "ids");
    if let Some(id) = body.get("id").and_then(Value::as_str) {
        let id = id.trim();
        if !id.is_empty() {
            ids.push(id.to_string());
        }
    }
    dedupe_ids(&mut ids);
    if ids.is_empty() {
        None
    } else {
        Some(ids)
    }
}

fn share_result(result: anyhow::Result<Value>) -> Response {
    match result {
        Ok(value) => ok(value),
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn sharing_status(State(state): State<AppState>) -> Response {
    ok(json!({ "ok": true, "sharing": state.jobs.sharing_status() }))
}

async fn sharing_enable(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(ids) = share_ids(&body) else {
        return bad("missing item id");
    };
    let mode = match crate::sharing::state::ItemMode::parse(
        body.get("mode").and_then(Value::as_str).unwrap_or("auto"),
    ) {
        Ok(mode) => mode,
        Err(err) => return bad(format!("{err:#}")),
    };
    for id in &ids {
        if let Err(err) = state.jobs.sharing_enable(id, mode) {
            return bad(format!("{err:#}"));
        }
    }
    ok(
        json!({ "ok": true, "items": ids, "mode": mode.as_str(), "sharing": state.jobs.sharing_status() }),
    )
}

async fn sharing_disable(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(ids) = share_ids(&body) else {
        return bad("missing item id");
    };
    for id in &ids {
        match state.jobs.sharing_disable(id) {
            Ok(_) => {}
            Err(err) => return bad(format!("{err:#}")),
        }
    }
    ok(json!({ "ok": true, "items": ids, "sharing": state.jobs.sharing_status() }))
}

async fn sharing_start(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    match state.jobs.sharing_start(share_ids(&body)).await {
        Ok(results) => ok(json!({
            "ok": results.iter().all(|result| result.started),
            "results": results,
            "sharing": state.jobs.sharing_status(),
        })),
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn sharing_stop(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    share_result(
        state
            .jobs
            .sharing_stop(share_ids(&body))
            .map(|count| json!({ "ok": true, "stopped": count })),
    )
}

async fn sharing_pause(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    share_result(
        state
            .jobs
            .sharing_pause(share_ids(&body))
            .map(|count| json!({ "ok": true, "paused": count })),
    )
}

async fn sharing_cancel(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    share_result(
        state
            .jobs
            .sharing_cancel(share_ids(&body))
            .map(|count| json!({ "ok": true, "cancelled": count })),
    )
}

async fn sharing_resume(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    match state.jobs.sharing_start(share_ids(&body)).await {
        Ok(results) => ok(json!({ "ok": true, "results": results })),
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn sharing_backfill(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let ids = share_ids(&body);
    let jobs = state.jobs.clone();
    match tokio::task::spawn_blocking(move || jobs.sharing_backfill(ids)).await {
        Ok(Ok(summary)) => ok(json!({ "ok": true, "backfill": summary })),
        Ok(Err(err)) => bad(format!("{err:#}")),
        Err(err) => internal(format!("backfill task failed: {err}")),
    }
}

async fn sharing_reachability_reprobe(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Response {
    let count = state.jobs.sharing_reachability_reprobe(share_ids(&body));
    ok(json!({
        "ok": true,
        "reprobed": count,
        "sharing": state.jobs.sharing_status(),
    }))
}

async fn sharing_reachability_cleanup(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Response {
    let count = state.jobs.sharing_reachability_cleanup(share_ids(&body));
    ok(json!({
        "ok": true,
        "cleaned": count,
        "sharing": state.jobs.sharing_status(),
    }))
}

#[cfg(test)]
mod usage_tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("arca-admin-{name}-{}-{stamp}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn usage_counts_nested_files_and_skips_system_folders() {
        let root = temp_dir("usage");
        std::fs::write(root.join("a.bin"), b"12345").unwrap();
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("b.bin"), b"123").unwrap();
        std::fs::create_dir_all(root.join("$RECYCLE.BIN")).unwrap();
        std::fs::write(root.join("$RECYCLE.BIN/ignored.bin"), b"1234567").unwrap();

        let scan = scan_usage(&root, Instant::now());
        assert_eq!(scan.files, 2);
        assert_eq!(scan.dirs, 1);
        assert_eq!(scan.bytes, 8);
        assert!(!scan.truncated);
        assert_eq!(scan.errors, 0);

        let _ = std::fs::remove_dir_all(&root);
    }
}
