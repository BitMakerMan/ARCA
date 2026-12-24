use crate::control::Control;
use crate::docs;
use crate::engine::{self, PlanStatus};
use crate::import::ImportMode;
use crate::index::human_bytes;
use crate::jobs::log_tail;
use crate::llm::{self, ChatRequest};
use crate::server::AppState;
use crate::sharing::manager::SharingStatus;
use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::time::{Duration, Instant};

/// Provider and task tests may have to wait for a cold model load. The normal
/// chat timeout stays short; the admin test buttons get a longer budget.
const TEST_TIMEOUT_SECS: u64 = 900;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/status", get(status))
        .route("/update", get(update_status))
        .route("/update/check", post(update_check))
        .route("/plan", post(plan_preview))
        .route("/control", get(get_control).put(put_control))
        .route("/settings", get(settings_view))
        .route("/settings/access", put(settings_access_save))
        .route("/settings/advanced", put(settings_advanced_save))
        .route("/settings/hf", put(settings_hf_save))
        .route("/settings/hf/test", post(settings_hf_test))
        .route("/settings/sharing", put(settings_sharing_save))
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
        .route("/releases/backfill", post(releases_backfill))
        .route("/releases/prune", post(releases_prune))
        .route("/releases/pin", post(releases_pin))
        .route("/objects/ingest", post(objects_ingest))
        .route("/objects/gc", post(objects_gc))
        .route("/sources/scan", post(source_scan))
        .route("/fs/list", post(fs_list))
        .route("/fs/usage", post(fs_usage))
        .route("/volumes", get(volumes_list).post(volume_add))
        .route("/volumes/check", post(volume_check))
        .route("/volumes/{id}", patch(volume_update))
        .route("/import/preview", post(import_preview))
        .route("/import/apply", post(import_apply))
        .route("/trust", get(trust_status))
        .route("/trust/verify", post(trust_verify_item))
        .route("/trust/sign", post(trust_sign_item))
        .route("/trust/recover", post(trust_recover))
        .route("/trust/keys/add", post(trust_key_add))
        .route("/trust/keys/revoke", post(trust_key_revoke))
        .route("/trust/keys/retire", post(trust_key_retire))
        .route("/sharing/status", get(sharing_status))
        .route(
            "/sharing/settings",
            get(sharing_settings).put(sharing_settings_save),
        )
        .route("/sharing/download", post(sharing_download))
        .route("/sharing/master", post(sharing_master))
        .route("/sharing/metrics", get(sharing_metrics))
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

fn conflict(value: Value) -> Response {
    (StatusCode::CONFLICT, Json(value)).into_response()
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

fn refresh_requested(params: &Value) -> bool {
    ["force", "update"]
        .iter()
        .any(|key| params.get(key).and_then(Value::as_bool).unwrap_or(false))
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

    let reserve_gb = state.control.read().await.engine.reserve_gb;
    match engine::plan(&state.config, &options, Some(&volume.id), Some(reserve_gb)) {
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
    let trust_blocked = crate::trust::TrustStore::load(state.config.state_dir())
        .map(|store| store.len())
        .unwrap_or(0);
    let trust_mode = crate::trust::TrustMode::parse(&state.config.trust.mode)
        .map(|mode| mode.as_str().to_string())
        .unwrap_or_else(|_| state.config.trust.mode.clone());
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
        "trust": {
            "mode": trust_mode,
            "quarantine": state.config.trust.quarantine,
            "blocked": trust_blocked,
        },
        "jobs": jobs,
        "sharing": state.jobs.sharing_status(),
    }))
}

async fn trust_status(State(state): State<AppState>) -> Response {
    let policy = match crate::trust::TrustPolicy::from_config(&state.config) {
        Ok(policy) => policy,
        Err(err) => return internal(format!("cannot load trust policy: {err}")),
    };
    let store = match crate::trust::TrustStore::load(state.config.state_dir()) {
        Ok(store) => store,
        Err(err) => return internal(format!("cannot load trust state: {err:#}")),
    };
    let now = chrono::Utc::now();
    let lifecycle = policy.keys().lifecycle_entries(now);
    let active_keys = lifecycle.iter().filter(|entry| entry.active).count();
    let retired_keys = lifecycle
        .iter()
        .filter(|entry| entry.state == crate::trust::KeyLifecycleState::Retired)
        .count();
    let revoked_keys = lifecycle
        .iter()
        .filter(|entry| entry.state == crate::trust::KeyLifecycleState::Revoked)
        .count();
    let archive = state.index.read().await.clone();
    let mut items = Vec::with_capacity(archive.items.len());
    let mut seen = std::collections::BTreeSet::new();
    for item in &archive.items {
        seen.insert(item.id.clone());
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
        items.push(crate::trust::evaluate_item_status_at(
            &policy,
            &store,
            volume_root,
            lock.as_ref(),
            manifest_item.as_ref(),
            &item.id,
            crate::trust::TrustScope::Serving,
            false,
            now,
        ));
    }
    for blocked in store.entries() {
        if seen.contains(&blocked.item_id) {
            continue;
        }
        items.push(crate::trust::evaluate_item_status_at(
            &policy,
            &store,
            None,
            None,
            None,
            &blocked.item_id,
            crate::trust::TrustScope::Serving,
            false,
            now,
        ));
    }
    items.sort_by(|left, right| left.item_id.cmp(&right.item_id));
    let counts = crate::trust::ItemTrustCounts::from_statuses(&items);
    ok(json!({
        "ok": true,
        "mode": policy.mode().as_str(),
        "keys_file": policy.keys_file().display().to_string(),
        "quarantine": policy.quarantine(),
        "require_for_sharing": state.config.trust.require_for_sharing,
        "require_for_runner": state.config.trust.require_for_runner,
        "max_signature_age_secs": policy.max_signature_age_secs(),
        "require_current_revision": policy.require_current_revision(),
        "keys": policy.keys().len(),
        "active_keys": active_keys,
        "retired_keys": retired_keys,
        "revoked_keys": revoked_keys,
        "revocations": policy.keys().revocations().count(),
        "key_lifecycle": lifecycle,
        "blocked": store.entries().cloned().collect::<Vec<_>>(),
        "counts": counts,
        "checked_at": now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "checked_at_source": crate::trust::CHECKED_AT_SOURCE,
        "items": items,
    }))
}

async fn trust_key_add(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    use base64::Engine as _;
    let Some(encoded) = body
        .get("public_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return bad("missing public_key (base64 SPKI DER)");
    };
    let der = match base64::engine::general_purpose::STANDARD.decode(encoded) {
        Ok(der) => der,
        Err(_) => return bad("public_key is not valid standard base64 SPKI DER"),
    };
    let public_key = match crate::trust::PublicKey::from_spki_der(&der) {
        Ok(key) => key,
        Err(err) => return bad(format!("invalid public_key: {err}")),
    };
    let mut scopes = Vec::new();
    for raw in string_list(&body, "scopes") {
        let Some(scope) = crate::trust::TrustScope::parse_policy_scope(&raw) else {
            return bad(format!(
                "invalid scope {raw:?} (allowed: seeding, runner, import)"
            ));
        };
        scopes.push(scope);
    }
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let not_after = body
        .get("not_after")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let keys_file = state.config.trust.keys_file.clone();
    let state_dir = state.config.state_dir().to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        let entry = crate::trust::add_key(
            &keys_file,
            &public_key,
            name.as_deref(),
            &scopes,
            not_after.as_deref(),
        )?;
        crate::trust::append_lifecycle_audit(
            &state_dir,
            "key_add",
            None,
            Some(&entry.key_id),
            "key_added",
            None,
            Some(&format!(
                "scopes={:?} not_after={:?} name={:?}",
                entry.scopes, entry.not_after, entry.name
            )),
        )?;
        Ok::<_, anyhow::Error>(entry)
    })
    .await;
    match result {
        Ok(Ok(entry)) => ok(json!({ "ok": true, "key": entry })),
        Ok(Err(err)) => bad(format!("cannot add public key: {err:#}")),
        Err(err) => internal(format!("key add task failed: {err}")),
    }
}

async fn trust_key_revoke(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(key_id) = body
        .get("key_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return bad("missing key_id");
    };
    let Some(reason) = body
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return bad("missing reason");
    };
    let effective = body
        .get("effective")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let keys_file = state.config.trust.keys_file.clone();
    let state_dir = state.config.state_dir().to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        let entry = crate::trust::revoke_key(&keys_file, &key_id, effective.as_deref(), &reason)?;
        crate::trust::append_lifecycle_audit(
            &state_dir,
            "key_revoke",
            None,
            Some(&entry.key_id),
            &reason,
            None,
            entry
                .revocation_effective
                .as_deref()
                .map(|value| format!("effective {value}"))
                .as_deref(),
        )?;
        Ok::<_, anyhow::Error>(entry)
    })
    .await;
    match result {
        Ok(Ok(entry)) => ok(json!({ "ok": true, "key": entry })),
        Ok(Err(err)) => bad(format!("cannot revoke key: {err:#}")),
        Err(err) => internal(format!("key revoke task failed: {err}")),
    }
}

async fn trust_key_retire(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(key_id) = body
        .get("key_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return bad("missing key_id");
    };
    let effective = body
        .get("effective")
        .or_else(|| body.get("not_after"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let keys_file = state.config.trust.keys_file.clone();
    let state_dir = state.config.state_dir().to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        let entry = crate::trust::retire_key(&keys_file, &key_id, effective.as_deref())?;
        crate::trust::append_lifecycle_audit(
            &state_dir,
            "key_retire",
            None,
            Some(&entry.key_id),
            "retired",
            None,
            entry
                .not_after
                .as_deref()
                .map(|value| format!("retired at {value}"))
                .as_deref(),
        )?;
        Ok::<_, anyhow::Error>(entry)
    })
    .await;
    match result {
        Ok(Ok(entry)) => ok(json!({ "ok": true, "key": entry })),
        Ok(Err(err)) => bad(format!("cannot retire key: {err:#}")),
        Err(err) => internal(format!("key retire task failed: {err}")),
    }
}

async fn trust_recover(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(id) = body
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return bad("missing id");
    };
    let restore = body
        .get("restore")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let state_dir = state.config.state_dir().to_path_buf();
    let id = id.to_string();
    let recover_id = id.clone();
    match tokio::task::spawn_blocking(move || {
        crate::trust::recover_item(&state_dir, &recover_id, restore)
    })
    .await
    {
        Ok(Ok(Some(entry))) => ok(json!({ "ok": true, "recovered": entry })),
        Ok(Ok(None)) => ok(json!({ "ok": false, "error": "item is not blocked", "id": id })),
        Ok(Err(err)) => internal(format!("cannot recover item: {err:#}")),
        Err(err) => internal(format!("recovery task failed: {err}")),
    }
}

fn locate_trust_item(
    config: &crate::config::Config,
    id: &str,
    volume: Option<&str>,
) -> Result<
    (
        String,
        PathBuf,
        crate::archive::Lock,
        Option<crate::archive::ManifestItem>,
    ),
    anyhow::Error,
> {
    let volumes: Vec<&crate::config::VolumeConfig> = match volume {
        Some(volume_id) => {
            let Some(volume) = config.volume(volume_id) else {
                return Err(anyhow::anyhow!("volume {volume_id} not configured"));
            };
            vec![volume]
        }
        None => config.volumes.iter().collect(),
    };
    for volume in volumes {
        if let Ok(Some(lock)) = crate::archive::Lock::load(&volume.root, id) {
            let item = crate::archive::Manifest::load(&volume.root)
                .ok()
                .and_then(|manifest| manifest.items.into_iter().find(|item| item.id == id));
            return Ok((volume.id.clone(), volume.root.clone(), lock, item));
        }
    }
    Err(anyhow::anyhow!(
        "item {id} has no lock on a configured volume"
    ))
}

async fn trust_verify_item(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(id) = body
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return bad("missing id");
    };
    let verify_disk = body
        .get("verify_disk")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let volume = body
        .get("volume")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let config = state.config.clone();
    let item_id = id.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<_, anyhow::Error> {
        let (volume_id, volume_root, lock, item) =
            locate_trust_item(&config, &item_id, volume.as_deref())?;
        let policy = crate::trust::TrustPolicy::from_config(&config)
            .map_err(|error| anyhow::anyhow!("cannot load trust policy: {error}"))?;
        let store = crate::trust::TrustStore::load(config.state_dir())
            .map_err(|error| anyhow::anyhow!("cannot load trust state: {error}"))?;
        let status = crate::trust::evaluate_item_status(
            &policy,
            &store,
            Some(&volume_root),
            Some(&lock),
            item.as_ref(),
            &item_id,
            crate::trust::TrustScope::Serving,
            verify_disk,
        );
        crate::trust::append_lifecycle_audit(
            config.state_dir(),
            "verify",
            Some(&item_id),
            status.key_id.as_deref(),
            status.state.as_str(),
            status.content_root.as_deref(),
            Some(&format!(
                "admin re-verify (disk_verified={verify_disk}, reason={})",
                status.reason.as_str()
            )),
        )?;
        Ok((volume_id, status))
    })
    .await;
    match result {
        Ok(Ok((volume_id, status))) => ok(json!({
            "ok": true,
            "volume": volume_id,
            "verify_disk": verify_disk,
            "item": status,
            "audited": true,
        })),
        Ok(Err(err)) => bad(format!("cannot verify item: {err:#}")),
        Err(err) => internal(format!("verification task failed: {err}")),
    }
}

async fn trust_sign_item(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(id) = body
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return bad("missing id");
    };
    let Some(key_path) = body
        .get("key_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return bad("missing key_path");
    };
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let signed_at = body
        .get("signed_at")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let volume = body
        .get("volume")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let config = state.config.clone();
    let item_id = id.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<_, anyhow::Error> {
        let (volume_id, volume_root, lock, item) =
            locate_trust_item(&config, &item_id, volume.as_deref())?;
        let writable = config
            .volume(&volume_id)
            .map(|volume| !volume.read_only)
            .unwrap_or(false);
        if !writable {
            return Err(anyhow::anyhow!(
                "volume {volume_id} is read-only: refusing to write a trust sidecar"
            ));
        }
        let signing_key = crate::trust::SigningKey::load_pkcs8_pem_file(FsPath::new(&key_path))
            .map_err(|error| anyhow::anyhow!("cannot load private key: {error}"))?;
        let replacing = crate::trust::read_lock_sidecar(&volume_root, &lock.id)
            .ok()
            .flatten()
            .is_some();
        let signed_at = signed_at.unwrap_or_else(crate::trust::signed_at_now);
        let (sidecar, path) = crate::trust::sign_item(
            &volume_root,
            writable,
            &lock,
            &signing_key,
            name.as_deref(),
            &signed_at,
        )?;
        crate::trust::append_lifecycle_audit(
            config.state_dir(),
            if replacing { "resign" } else { "sign" },
            Some(&sidecar.item_id),
            Some(&sidecar.publisher.key_id),
            "signed",
            Some(&sidecar.content_root),
            Some(if replacing {
                "admin re-signed item with a new signature"
            } else {
                "admin signed item"
            }),
        )?;
        let policy = crate::trust::TrustPolicy::from_config(&config)
            .map_err(|error| anyhow::anyhow!("cannot load trust policy: {error}"))?;
        let store = crate::trust::TrustStore::load(config.state_dir())
            .map_err(|error| anyhow::anyhow!("cannot load trust state: {error}"))?;
        let status = crate::trust::evaluate_item_status(
            &policy,
            &store,
            Some(&volume_root),
            Some(&lock),
            item.as_ref(),
            &item_id,
            crate::trust::TrustScope::Serving,
            false,
        );
        Ok((volume_id, sidecar, path, status))
    })
    .await;
    match result {
        Ok(Ok((volume_id, sidecar, path, status))) => ok(json!({
            "ok": true,
            "volume": volume_id,
            "sidecar": sidecar,
            "path": path.display().to_string(),
            "item": status,
            "audited": true,
        })),
        Ok(Err(err)) => bad(format!("cannot sign item: {err:#}")),
        Err(err) => internal(format!("signing task failed: {err}")),
    }
}

async fn update_status(State(state): State<AppState>) -> Response {
    ok(crate::update::status(&state.config, false).await)
}

async fn update_check(State(state): State<AppState>) -> Response {
    ok(crate::update::status(&state.config, true).await)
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

async fn settings_view(State(state): State<AppState>) -> Response {
    let path = state.config_path.clone();
    let control = state.control.read().await.clone();
    let result = tokio::task::spawn_blocking(move || {
        // Re-read the file: saves update `arca.toml` immediately, while the
        // running process keeps the startup snapshot until it restarts.
        let config = crate::config::Config::load(&path)?;
        let access = crate::settings::access(&path, &config)?;
        let advanced = crate::settings::advanced(&path, &config)?;
        let hf = crate::settings::hf_view(
            &control,
            &config,
            crate::settings::hf_token_in_config(&path)?,
        );
        let sharing = crate::sharing::settings::view(&path, &config)?;
        Ok::<_, anyhow::Error>(json!({
            "access": access,
            "advanced": advanced,
            "hf": hf,
            "sharing": sharing,
            "engine": control.engine,
            "version": env!("CARGO_PKG_VERSION"),
        }))
    })
    .await;
    match result {
        Ok(Ok(value)) => ok(value),
        Ok(Err(err)) => internal(format!("cannot load settings: {err:#}")),
        Err(err) => internal(format!("settings task failed: {err}")),
    }
}

async fn settings_access_save(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let path = state.config_path.clone();
    let _guard = state.config_lock.lock().await;
    let result =
        tokio::task::spawn_blocking(move || crate::settings::save_access(&path, &body)).await;
    match result {
        Ok(Ok(saved)) => ok(json!({
            "ok": true,
            "restart_required": !saved.backup.is_empty(),
            "sha256": saved.sha256,
            "backup": saved.backup,
        })),
        Ok(Err(err)) => settings_error(err),
        Err(err) => internal(format!("settings task failed: {err}")),
    }
}

async fn settings_advanced_save(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Response {
    let path = state.config_path.clone();
    let _guard = state.config_lock.lock().await;
    let result =
        tokio::task::spawn_blocking(move || crate::settings::save_advanced(&path, &body)).await;
    match result {
        Ok(Ok(saved)) => ok(json!({
            "ok": true,
            "restart_required": !saved.backup.is_empty(),
            "sha256": saved.sha256,
            "backup": saved.backup,
        })),
        Ok(Err(err)) => settings_error(err),
        Err(err) => internal(format!("settings task failed: {err}")),
    }
}

async fn settings_hf_save(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let previous = state.control.read().await.clone();
    let mut next = previous.clone();
    if let Some(endpoint) = body.get("endpoint").and_then(Value::as_str) {
        next.hf.endpoint = endpoint.trim().trim_end_matches('/').to_string();
    }
    if let Some(value) = body.get("token").and_then(Value::as_str) {
        let value = value.trim();
        if value != "***" {
            next.hf.token = value.to_string();
        }
    }
    if let Some(value) = body.get("token_env").and_then(Value::as_str) {
        next.hf.token_env = value.trim().to_string();
    }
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
        return internal(format!("failed to save Hugging Face settings: {err:#}"));
    }
    *state.control.write().await = next.clone();
    ok(json!({
        "ok": true,
        "hf": crate::settings::hf_view(
            &next,
            &state.config,
            crate::settings::hf_token_in_config(&state.config_path).unwrap_or(false),
        ),
    }))
}

async fn settings_hf_test(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let control = state.control.read().await.clone();
    let endpoint = body
        .get("endpoint")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| control.hf_endpoint(&state.config));
    let token = body
        .get("token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "***")
        .map(str::to_string)
        .or_else(|| control.hf_token(&state.config));
    match crate::settings::test_hf(&endpoint, token).await {
        Ok(value) => ok(value),
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn settings_sharing_save(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(base) = body
        .get("base_sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return bad("missing base_sha256: reload the settings before saving");
    };
    let base = base.to_string();
    let patch = body
        .get("settings")
        .cloned()
        .unwrap_or_else(|| Value::Object(Default::default()));
    let path = state.config_path.clone();
    let _guard = state.config_lock.lock().await;
    let result = tokio::task::spawn_blocking(move || {
        crate::sharing::settings::save_structured(&path, &patch, &base)
    })
    .await;
    match result {
        Ok(Ok(saved)) => ok(json!({
            "ok": true,
            "restart_required": true,
            "settings": saved,
        })),
        Ok(Err(err)) => {
            if err
                .downcast_ref::<crate::sharing::settings::SettingsConflict>()
                .is_some()
            {
                return conflict(json!({ "error": format!("{err:#}") }));
            }
            settings_error(err)
        }
        Err(err) => internal(format!("settings task failed: {err}")),
    }
}

fn settings_error(err: anyhow::Error) -> Response {
    if err
        .downcast_ref::<crate::settings::SettingsConflict>()
        .is_some()
    {
        return conflict(json!({ "error": format!("{err:#}") }));
    }
    bad(format!("{err:#}"))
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
    let candidates = match docs::task_candidates(&control, task, None) {
        Ok(candidates) => candidates,
        Err(err) => return bad(format!("{err:#}")),
    };
    let started = Instant::now();
    let mut errors = Vec::new();
    let mut attempts = 0usize;
    for (provider, model, key) in candidates {
        attempts += 1;
        let request = ChatRequest {
            model: model.clone(),
            system: "Reply ONLY with a valid JSON object.".to_string(),
            user: "Return exactly {\"ok\":true,\"task\":\"test\"} with no other text.".to_string(),
            max_tokens: task.max_tokens.clamp(128, 512),
            temperature: 0.0,
        };
        match llm::chat_with_timeout(&provider, key.as_deref(), &request, TEST_TIMEOUT_SECS).await {
            Ok(reply) => {
                let parsed = llm::extract_json(&reply);
                let json_valid = parsed.is_ok();
                let error = parsed.err().map(|e| e.to_string()).unwrap_or_default();
                let error = if error.is_empty() && reply.trim().is_empty() {
                    "the model returned no text; the tokens may have gone to reasoning".to_string()
                } else {
                    error
                };
                return ok(json!({
                    "ok": json_valid,
                    "provider": provider.id,
                    "model": model,
                    "attempts": attempts,
                    "fallback_used": attempts > 1,
                    "latency_ms": started.elapsed().as_millis(),
                    "json_valid": json_valid,
                    "reply": llm::truncate(&reply, 400),
                    "error": error,
                    "previous_errors": errors,
                }));
            }
            Err(err) => errors.push(format!("{}: {err:#}", provider.id)),
        }
    }
    bad(format!("all providers failed: {}", errors.join(" | ")))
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
            let refresh = refresh_requested(&params);
            for id in &item_ids {
                let Some(item) = archive.items.iter().find(|item| &item.id == id) else {
                    return bad(format!("item {id} not found"));
                };
                if item.complete && !refresh {
                    return bad(format!(
                        "item {id} is already complete; use force or update to download it again"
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
            let job = state.jobs.get(&action_result_job_id(&id, &value));
            ok(json!({ "result": value, "job": job }))
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

fn action_result_job_id(source_id: &str, value: &Value) -> String {
    value
        .get("job")
        .and_then(|job| job.get("id"))
        .and_then(Value::as_str)
        .unwrap_or(source_id)
        .to_string()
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
    let mut langs: Vec<String> = body
        .get("langs")
        .and_then(|v| v.as_array())
        .map(|values| {
            values
                .iter()
                .filter_map(|v| v.as_str())
                .filter_map(docs::normalize_lang)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if langs.is_empty() {
        if let Some(lang) = body.get("lang").and_then(|v| v.as_str()) {
            if let Some(lang) = docs::normalize_lang(lang) {
                langs.push(lang.to_string());
            }
        }
    }
    if langs.is_empty() {
        langs.push("en".to_string());
    }
    docs::dedupe_langs(&mut langs);
    let archive = state.index.read().await.clone();
    let all = body.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
    let in_flight = state.jobs.active_docs_variants(None);
    if all {
        let pending = docs::pending_signatures(&state.config);
        for item in archive.items.iter().filter(|item| item.complete) {
            let published = docs::published_langs(&state.config, &item.id);
            // A current pending proposal already waits for review, and an
            // active docs job already covers its variants. Queueing either
            // again would only create duplicates.
            let needed = docs::variants_to_generate(item, &langs, &published, &pending);
            if needed
                .iter()
                .any(|lang| !in_flight.contains(&(item.id.clone(), lang.clone())))
            {
                item_ids.push(item.id.clone());
            }
        }
        dedupe_ids(&mut item_ids);
    }
    if item_ids.is_empty() {
        return bad(if all {
            "nothing to generate: every selected language is already published, pending or in progress"
        } else {
            "no items to document"
        });
    }
    for id in &item_ids {
        if !archive.items.iter().any(|item| &item.id == id) {
            return bad(format!("item {id} not found"));
        }
    }
    if !all {
        let busy: Vec<String> = item_ids
            .iter()
            .flat_map(|id| {
                langs
                    .iter()
                    .filter(|lang| in_flight.contains(&(id.clone(), (*lang).clone())))
                    .map(move |lang| format!("{id} [{lang}]"))
            })
            .collect();
        if !busy.is_empty() {
            return bad(format!(
                "documentation already queued or running for {}",
                busy.join(", ")
            ));
        }
    }
    match state.jobs.enqueue(
        "docs",
        item_ids,
        json!({ "manual": true, "langs": langs, "only_missing": all }),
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

async fn releases_backfill(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let apply = body.get("apply").and_then(Value::as_bool).unwrap_or(false);
    let requested = body
        .get("volume")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if !requested.is_empty() && state.config.volume(&requested).is_none() {
        return bad(format!("unknown volume: {requested}"));
    }
    let volumes: Vec<&crate::config::VolumeConfig> = state
        .config
        .volumes
        .iter()
        .filter(|volume| requested.is_empty() || volume.id == requested)
        .collect();
    if volumes.is_empty() {
        return bad("no volume configured");
    }
    let mut reports = Vec::new();
    let mut warnings = Vec::new();
    let mut totals = json!({
        "volumes": 0,
        "eligible": 0,
        "written": 0,
        "existing": 0,
        "repaired": 0,
        "skipped": 0,
        "content_bytes": 0,
    });
    for volume in volumes {
        match crate::release::backfill_volume(volume, apply) {
            Ok(report) => {
                if let Some(object) = totals.as_object_mut() {
                    object.insert(
                        "volumes".to_string(),
                        json!(object.get("volumes").and_then(Value::as_u64).unwrap_or(0) + 1),
                    );
                    object.insert(
                        "eligible".to_string(),
                        json!(
                            object.get("eligible").and_then(Value::as_u64).unwrap_or(0)
                                + report.eligible as u64
                        ),
                    );
                    object.insert(
                        "written".to_string(),
                        json!(
                            object.get("written").and_then(Value::as_u64).unwrap_or(0)
                                + report.written as u64
                        ),
                    );
                    object.insert(
                        "existing".to_string(),
                        json!(
                            object.get("existing").and_then(Value::as_u64).unwrap_or(0)
                                + report.existing as u64
                        ),
                    );
                    object.insert(
                        "repaired".to_string(),
                        json!(
                            object.get("repaired").and_then(Value::as_u64).unwrap_or(0)
                                + report.repaired as u64
                        ),
                    );
                    object.insert(
                        "skipped".to_string(),
                        json!(
                            object.get("skipped").and_then(Value::as_u64).unwrap_or(0)
                                + report.skipped as u64
                        ),
                    );
                    object.insert(
                        "content_bytes".to_string(),
                        json!(
                            object
                                .get("content_bytes")
                                .and_then(Value::as_u64)
                                .unwrap_or(0)
                                + report.content_bytes
                        ),
                    );
                }
                warnings.extend(report.warnings.iter().cloned());
                reports.push(report);
            }
            Err(err) => {
                if !requested.is_empty() {
                    return bad(format!("{err:#}"));
                }
                warnings.push(format!("{}: {err:#}", volume.id));
            }
        }
    }
    let wrote = reports
        .iter()
        .any(|report| report.written > 0 || report.repaired > 0);
    let index = if apply && wrote {
        match state.jobs.rebuild_index().await {
            Ok(index) => json!({
                "items": index.items.len(),
                "complete": index.complete_count(),
                "generated_at": index.generated_at,
            }),
            Err(err) => {
                warnings.push(format!("index not rebuilt immediately: {err:#}"));
                Value::Null
            }
        }
    } else {
        Value::Null
    };
    ok(json!({
        "ok": true,
        "apply": apply,
        "totals": totals,
        "volumes": reports,
        "warnings": warnings,
        "index": index,
    }))
}

async fn releases_prune(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let apply = body.get("apply").and_then(Value::as_bool).unwrap_or(false);
    let artifact = body
        .get("artifact")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if artifact.is_empty() {
        return bad("artifact is required");
    }
    let requested = body
        .get("volume")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if !requested.is_empty() && state.config.volume(&requested).is_none() {
        return bad(format!("unknown volume: {requested}"));
    }
    let keep = body
        .get("keep")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or_else(|| state.config.registry.keep_for(&artifact));
    let mut reports = Vec::new();
    let mut warnings = Vec::new();
    for volume in state
        .config
        .volumes
        .iter()
        .filter(|volume| requested.is_empty() || volume.id == requested)
    {
        if apply && volume.read_only {
            if !requested.is_empty() {
                return bad(format!("volume {} is read-only", volume.id));
            }
            warnings.push(format!("{}: read-only, nothing pruned", volume.id));
            continue;
        }
        match crate::retention::prune(&volume.root, &volume.id, &artifact, keep, apply) {
            Ok(report) => {
                warnings.extend(report.warnings.iter().cloned());
                reports.push(report);
            }
            Err(err) => {
                if !requested.is_empty() {
                    return bad(format!("{err:#}"));
                }
                warnings.push(format!("{}: {err:#}", volume.id));
            }
        }
    }
    let changed = reports.iter().any(|report| report.removed > 0);
    let index = if apply && changed {
        match state.jobs.rebuild_index().await {
            Ok(index) => json!({
                "items": index.items.len(),
                "complete": index.complete_count(),
                "generated_at": index.generated_at,
            }),
            Err(err) => {
                warnings.push(format!("index not rebuilt immediately: {err:#}"));
                Value::Null
            }
        }
    } else {
        Value::Null
    };
    let kept: usize = reports.iter().map(|report| report.kept).sum();
    let pinned: usize = reports.iter().map(|report| report.pinned).sum();
    let candidates: usize = reports.iter().map(|report| report.candidates).sum();
    let removed: usize = reports.iter().map(|report| report.removed).sum();
    ok(json!({
        "ok": true,
        "artifact": artifact,
        "keep": keep,
        "available": keep.saturating_add(1),
        "apply": apply,
        "kept": kept,
        "pinned": pinned,
        "candidates": candidates,
        "removed": removed,
        "volumes": reports,
        "warnings": warnings,
        "index": index,
    }))
}

async fn releases_pin(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let artifact = body
        .get("artifact")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let release = body
        .get("release")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if artifact.is_empty() || release.is_empty() {
        return bad("artifact and release are required");
    }
    let volume_id = body
        .get("volume")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if volume_id.is_empty() {
        return bad("volume is required");
    }
    let volume = match state.config.volume(&volume_id) {
        Some(volume) => volume,
        None => return bad(format!("unknown volume: {volume_id}")),
    };
    if volume.read_only {
        return bad(format!("volume {} is read-only", volume.id));
    }
    let pinned = body.get("pinned").and_then(Value::as_bool).unwrap_or(true);
    match crate::retention::set_pinned(&volume.root, &volume.id, &artifact, &release, pinned) {
        Ok(descriptor) => {
            let index = match state.jobs.rebuild_index().await {
                Ok(index) => json!({
                    "items": index.items.len(),
                    "complete": index.complete_count(),
                    "generated_at": index.generated_at,
                }),
                Err(err) => json!({ "warning": format!("index not rebuilt immediately: {err:#}") }),
            };
            ok(json!({
                "ok": true,
                "artifact": artifact,
                "release": descriptor.release,
                "pinned": descriptor.pinned,
                "volume": volume.id,
                "index": index,
            }))
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn objects_ingest(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let requested = body
        .get("volume")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if !requested.is_empty() && state.config.volume(&requested).is_none() {
        return bad(format!("unknown volume: {requested}"));
    }
    let mut reports = Vec::new();
    let mut warnings = Vec::new();
    for volume in state
        .config
        .volumes
        .iter()
        .filter(|volume| requested.is_empty() || volume.id == requested)
    {
        match crate::blob::ingest_volume(volume) {
            Ok(report) => {
                warnings.extend(report.warnings.iter().cloned());
                reports.push(report);
            }
            Err(err) => {
                if !requested.is_empty() {
                    return bad(format!("{err:#}"));
                }
                warnings.push(format!("{}: {err:#}", volume.id));
            }
        }
    }
    ok(json!({
        "ok": true,
        "volumes": reports,
        "warnings": warnings,
    }))
}

async fn objects_gc(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let apply = body.get("apply").and_then(Value::as_bool).unwrap_or(false);
    let requested = body
        .get("volume")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if !requested.is_empty() && state.config.volume(&requested).is_none() {
        return bad(format!("unknown volume: {requested}"));
    }
    let mut reports = Vec::new();
    let mut warnings = Vec::new();
    for volume in state
        .config
        .volumes
        .iter()
        .filter(|volume| requested.is_empty() || volume.id == requested)
    {
        match crate::blob::gc_volume(volume, apply) {
            Ok(report) => {
                warnings.extend(report.warnings.iter().cloned());
                reports.push(report);
            }
            Err(err) => {
                if !requested.is_empty() {
                    return bad(format!("{err:#}"));
                }
                warnings.push(format!("{}: {err:#}", volume.id));
            }
        }
    }
    let mut totals = json!({
        "volumes": 0,
        "objects": 0,
        "live": 0,
        "pinned": 0,
        "recent": 0,
        "unreferenced": 0,
        "reclaimable_bytes": 0,
        "deleted": 0,
        "deleted_bytes": 0,
    });
    if let Some(object) = totals.as_object_mut() {
        for report in &reports {
            let add = |object: &mut serde_json::Map<String, Value>, key: &str, value: u64| {
                object.insert(
                    key.to_string(),
                    json!(object.get(key).and_then(Value::as_u64).unwrap_or(0) + value),
                );
            };
            add(object, "volumes", 1);
            add(object, "objects", report.objects as u64);
            add(object, "live", report.live as u64);
            add(object, "pinned", report.pinned as u64);
            add(object, "recent", report.recent as u64);
            add(object, "unreferenced", report.unreferenced as u64);
            add(object, "reclaimable_bytes", report.reclaimable_bytes);
            add(object, "deleted", report.deleted as u64);
            add(object, "deleted_bytes", report.deleted_bytes);
        }
    }
    ok(json!({
        "ok": true,
        "apply": apply,
        "totals": totals,
        "volumes": reports,
        "warnings": warnings,
    }))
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

async fn volumes_list(State(state): State<AppState>) -> Response {
    let path = state.config_path.clone();
    let config = state.config.clone();
    let index = state.index.read().await.clone();
    match tokio::task::spawn_blocking(move || {
        let sha256 = crate::volumes::config_sha256(&path)?;
        Ok::<_, anyhow::Error>((sha256, crate::volumes::list(&config, &index)))
    })
    .await
    {
        Ok(Ok((sha256, volumes))) => ok(json!({
            "ok": true,
            "config_path": state.config_path.display().to_string(),
            "sha256": sha256,
            "volumes": volumes,
        })),
        Ok(Err(err)) => internal(format!("cannot read volumes: {err:#}")),
        Err(err) => internal(format!("volume task failed: {err}")),
    }
}

async fn volume_check(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let root = body
        .get("root")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if root.is_empty() {
        return bad("missing volume path");
    }
    let mode = match crate::volumes::VolumeMode::parse(
        body.get("mode").and_then(Value::as_str).unwrap_or("new"),
    ) {
        Ok(mode) => mode,
        Err(err) => return bad(format!("{err:#}")),
    };
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    let create = body.get("create").and_then(Value::as_bool).unwrap_or(false);
    let read_only = body
        .get("read_only")
        .and_then(Value::as_bool)
        .unwrap_or(mode == crate::volumes::VolumeMode::Adopt);
    let config = state.config.clone();
    let root = std::path::PathBuf::from(root);
    let id = id.to_string();
    match tokio::task::spawn_blocking(move || {
        crate::volumes::check(&config, &id, &root, mode, create, read_only)
    })
    .await
    {
        Ok(Ok(check)) => ok(json!({ "ok": true, "check": check })),
        Ok(Err(err)) => bad(format!("{err:#}")),
        Err(err) => internal(format!("volume check task failed: {err}")),
    }
}

async fn volume_add(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let id = body
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if id.is_empty() {
        return bad("missing volume id");
    }
    let root = body
        .get("root")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if root.is_empty() {
        return bad("missing volume path");
    }
    let Some(base) = body
        .get("base_sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return bad("missing base_sha256: reload the volumes before adding one");
    };
    let mode = match crate::volumes::VolumeMode::parse(
        body.get("mode").and_then(Value::as_str).unwrap_or("new"),
    ) {
        Ok(mode) => mode,
        Err(err) => return bad(format!("{err:#}")),
    };
    let create = body.get("create").and_then(Value::as_bool).unwrap_or(false);
    let read_only = body
        .get("read_only")
        .and_then(Value::as_bool)
        .unwrap_or(mode == crate::volumes::VolumeMode::Adopt);
    let name = body
        .get("archive_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let id = id.to_string();
    let base = base.to_string();
    let root = std::path::PathBuf::from(root);
    let path = state.config_path.clone();
    let _guard = state.config_lock.lock().await;
    match tokio::task::spawn_blocking(move || {
        crate::volumes::add(&path, &base, &id, &root, mode, create, read_only, &name)
    })
    .await
    {
        Ok(Ok(saved)) => ok(json!({ "ok": true, "restart_required": true, "saved": saved })),
        Ok(Err(err)) => {
            let message = format!("{err:#}");
            if message.contains("changed on disk") {
                return conflict(json!({ "error": message }));
            }
            bad(message)
        }
        Err(err) => internal(format!("volume add task failed: {err}")),
    }
}

async fn volume_update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let Some(base) = body
        .get("base_sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return bad("missing base_sha256: reload the volumes before saving");
    };
    let Some(read_only) = body.get("read_only").and_then(Value::as_bool) else {
        return bad("missing read_only");
    };
    let base = base.to_string();
    let path = state.config_path.clone();
    let _guard = state.config_lock.lock().await;
    match tokio::task::spawn_blocking(move || {
        crate::volumes::set_read_only(&path, &base, &id, read_only)
    })
    .await
    {
        Ok(Ok(saved)) => ok(json!({ "ok": true, "restart_required": true, "saved": saved })),
        Ok(Err(err)) => {
            let message = format!("{err:#}");
            if message.contains("changed on disk") {
                return conflict(json!({ "error": message }));
            }
            bad(message)
        }
        Err(err) => internal(format!("volume update task failed: {err}")),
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

async fn sharing_master(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(enabled) = body.get("enabled").and_then(Value::as_bool) else {
        return bad("missing enabled: pass true or false");
    };
    match state.jobs.sharing_set_master(enabled).await {
        Ok(report) => ok(json!({
            "ok": true,
            "enabled": enabled,
            "stopped": report.requested,
            "timed_out": report.timed_out,
            "sharing": state.jobs.sharing_status(),
        })),
        Err(err) => internal(format!("cannot change the global sharing switch: {err:#}")),
    }
}

async fn sharing_settings(State(state): State<AppState>) -> Response {
    let path = state.jobs.config_path().to_path_buf();
    match tokio::task::spawn_blocking(move || crate::sharing::settings::load(&path)).await {
        Ok(Ok(settings)) => ok(json!({ "ok": true, "settings": settings })),
        Ok(Err(err)) => internal(format!("cannot load sharing settings: {err:#}")),
        Err(err) => internal(format!("sharing settings task failed: {err}")),
    }
}

async fn sharing_settings_save(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(text) = body
        .get("toml")
        .or_else(|| body.get("text"))
        .and_then(Value::as_str)
    else {
        return bad("missing the [sharing] TOML block");
    };
    if text.len() > 256 * 1024 {
        return bad("the [sharing] block is too large (limit 256 KiB)");
    }
    let Some(base) = body
        .get("base_sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return bad("missing base_sha256: reload the settings before saving");
    };
    let text = text.to_string();
    let base = base.to_string();
    let path = state.jobs.config_path().to_path_buf();
    let _guard = state.config_lock.lock().await;
    match tokio::task::spawn_blocking(move || crate::sharing::settings::save(&path, &text, &base))
        .await
    {
        Ok(Ok(saved)) => ok(json!({
            "ok": true,
            "restart_required": true,
            "settings": saved,
        })),
        Ok(Err(err)) => {
            if err
                .downcast_ref::<crate::sharing::settings::SettingsConflict>()
                .is_some()
            {
                return conflict(json!({ "error": format!("{err:#}") }));
            }
            bad(format!("{err:#}"))
        }
        Err(err) => internal(format!("sharing settings task failed: {err}")),
    }
}

async fn sharing_download(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(input) = body
        .get("magnet")
        .or_else(|| body.get("input"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return bad("missing a magnet link or info hash");
    };
    let id = body
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let target = body
        .get("target")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let input = input.to_string();
    let id = id.to_string();
    let target = target.to_string();
    let jobs = state.jobs.clone();
    let result = tokio::time::timeout(
        Duration::from_secs(75),
        jobs.sharing_download_metadata(&input, &id, &target),
    )
    .await;
    match result {
        Ok(Ok(report)) => ok(json!({
            "ok": true,
            "download": report,
            "sharing": state.jobs.sharing_status(),
        })),
        Ok(Err(err)) => bad(format!("{err:#}")),
        Err(_) => bad("metadata discovery timed out after 75 seconds"),
    }
}

const SHARING_METRIC_CONTENT_TYPE: &str =
    "application/openmetrics-text; version=1.0.0; charset=utf-8";
const SHARING_METRIC_SERIES_CAP: usize = 100;

const SHARING_SESSION_STATES: [&str; 9] = [
    "idle",
    "starting",
    "running",
    "complete",
    "paused",
    "cancelled",
    "stopped",
    "failed",
    "other",
];

const SHARING_PEER_STATES: [&str; 6] = [
    "connecting",
    "connected",
    "choked",
    "interested",
    "requesting",
    "banned",
];

const METADATA_FETCH_OUTCOMES: [&str; 3] = ["started", "succeeded", "failed"];

const REACHABILITY_OUTCOMES: [&str; 5] = [
    "mapped",
    "direct",
    "unreachable",
    "skipped",
    "gateway_missing",
];

const MAPPING_OUTCOMES: [&str; 7] = [
    "add_ok",
    "add_fail",
    "renew_ok",
    "renew_fail",
    "delete_ok",
    "delete_fail",
    "conflict",
];

const DISCOVERY_ENDPOINT_SOURCES: [&str; 3] = ["dns_seed", "dht", "pex"];

const DISCOVERY_FAILURE_SOURCES: [&str; 2] = ["dns_seed", "dht"];

const DISCOVERY_ANNOUNCE_OUTCOMES: [&str; 2] = ["allowed", "refused"];

const GLOBAL_CONNECTION_REJECTION_REASONS: [&str; 2] = ["concurrency", "rate"];

fn session_state_label(state: &str) -> &'static str {
    match state {
        "idle" => "idle",
        "starting" => "starting",
        "running" => "running",
        "complete" => "complete",
        "paused" => "paused",
        "cancelled" => "cancelled",
        "stopped" => "stopped",
        "failed" => "failed",
        _ => "other",
    }
}

enum MetricKind {
    Gauge,
    Counter,
}

struct MetricWriter {
    out: String,
    series: usize,
    cap: usize,
}

impl MetricWriter {
    fn new(cap: usize) -> Self {
        Self {
            out: String::new(),
            series: 0,
            cap,
        }
    }

    fn family(&mut self, name: &str, help: &str, kind: MetricKind) {
        if self.series >= self.cap {
            return;
        }
        let kind = match kind {
            MetricKind::Gauge => "gauge",
            MetricKind::Counter => "counter",
        };
        // OpenMetrics names the family with the base name and keeps the
        // `_total` suffix on the samples only.
        let base = name.strip_suffix("_total").unwrap_or(name);
        self.out
            .push_str(&format!("# HELP {base} {help}\n# TYPE {base} {kind}\n"));
    }

    fn sample(&mut self, line: String) {
        if self.series >= self.cap {
            return;
        }
        self.out.push_str(&line);
        self.out.push('\n');
        self.series += 1;
    }

    fn finish(mut self) -> String {
        self.out.push_str("# EOF\n");
        self.out
    }
}

fn render_sharing_metrics(status: &SharingStatus) -> String {
    render_sharing_metrics_with_cap(status, SHARING_METRIC_SERIES_CAP)
}

fn render_sharing_metrics_with_cap(status: &SharingStatus, cap: usize) -> String {
    let mut writer = MetricWriter::new(cap);

    writer.family(
        "arca_sharing_enabled",
        "Whether sharing is enabled (0 or 1).",
        MetricKind::Gauge,
    );
    writer.sample(format!("arca_sharing_enabled {}", u8::from(status.enabled)));

    let items_active = status.items.iter().filter(|item| item.active).count() as u64;
    writer.family(
        "arca_sharing_items_active",
        "Opted-in items with an active session.",
        MetricKind::Gauge,
    );
    writer.sample(format!("arca_sharing_items_active {items_active}"));

    let mut sessions_by_state = [0u64; SHARING_SESSION_STATES.len()];
    for session in &status.sessions {
        let label = session_state_label(&session.progress.state);
        if let Some(index) = SHARING_SESSION_STATES
            .iter()
            .position(|state| *state == label)
        {
            sessions_by_state[index] += 1;
        }
    }
    writer.family(
        "arca_sharing_sessions",
        "Live sharing sessions by bounded state.",
        MetricKind::Gauge,
    );
    for (state, count) in SHARING_SESSION_STATES.iter().zip(sessions_by_state) {
        writer.sample(format!(
            "arca_sharing_sessions{{state=\"{state}\"}} {count}"
        ));
    }

    let mut peers_by_state = [0u64; SHARING_PEER_STATES.len()];
    let mut pieces_present = 0u64;
    for session in &status.sessions {
        let progress = &session.progress;
        pieces_present = pieces_present.saturating_add(progress.pieces_present);
        peers_by_state[0] = peers_by_state[0].saturating_add(progress.peers_connecting);
        peers_by_state[1] = peers_by_state[1].saturating_add(progress.peers_connected);
        peers_by_state[2] = peers_by_state[2].saturating_add(progress.peers_choked);
        peers_by_state[3] = peers_by_state[3].saturating_add(progress.peers_interested);
        peers_by_state[4] = peers_by_state[4].saturating_add(progress.peers_requesting);
        peers_by_state[5] = peers_by_state[5].saturating_add(progress.peers_banned);
    }
    writer.family(
        "arca_sharing_peers",
        "Peer records by bounded state, summed across sessions.",
        MetricKind::Gauge,
    );
    for (state, count) in SHARING_PEER_STATES.iter().zip(peers_by_state) {
        writer.sample(format!("arca_sharing_peers{{state=\"{state}\"}} {count}"));
    }

    writer.family(
        "arca_sharing_pieces_present",
        "Verified pieces present, summed across sessions.",
        MetricKind::Gauge,
    );
    writer.sample(format!("arca_sharing_pieces_present {pieces_present}"));

    writer.family(
        "arca_sharing_pieces_verified_total",
        "Pieces verified since runtime start.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_pieces_verified_total {}",
        status.stats.pieces_verified
    ));

    writer.family(
        "arca_sharing_pieces_failed_total",
        "Piece verification failures since runtime start.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_pieces_failed_total {}",
        status.stats.pieces_failed
    ));

    writer.family(
        "arca_sharing_bytes_downloaded_total",
        "Payload bytes downloaded since runtime start.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_bytes_downloaded_total {}",
        status.stats.bytes_downloaded
    ));

    writer.family(
        "arca_sharing_bytes_uploaded_total",
        "Payload bytes uploaded since runtime start.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_bytes_uploaded_total {}",
        status.stats.bytes_uploaded
    ));

    let metadata_counts = [
        status.metadata.fetches_started,
        status.metadata.fetches_succeeded,
        status.metadata.fetches_failed,
    ];
    writer.family(
        "arca_sharing_metadata_fetches_total",
        "Metadata fetches by bounded outcome.",
        MetricKind::Counter,
    );
    for (outcome, count) in METADATA_FETCH_OUTCOMES.iter().zip(metadata_counts) {
        writer.sample(format!(
            "arca_sharing_metadata_fetches_total{{outcome=\"{outcome}\"}} {count}"
        ));
    }

    let reachability = &status.reachability.stats;
    let reachability_counts = [
        reachability.mapped,
        reachability.direct,
        reachability.unreachable,
        reachability.skipped,
        reachability.gateway_missing,
    ];
    writer.family(
        "arca_sharing_reachability_outcomes_total",
        "Reachability outcomes by bounded type.",
        MetricKind::Counter,
    );
    for (outcome, count) in REACHABILITY_OUTCOMES.iter().zip(reachability_counts) {
        writer.sample(format!(
            "arca_sharing_reachability_outcomes_total{{outcome=\"{outcome}\"}} {count}"
        ));
    }

    let mapping = &status.reachability.mapping;
    let mapping_counts = [
        mapping.add_succeeded,
        mapping.add_failed,
        mapping.renew_succeeded,
        mapping.renew_failed,
        mapping.delete_succeeded,
        mapping.delete_failed,
        mapping.conflicts,
    ];
    writer.family(
        "arca_sharing_mapping_outcomes_total",
        "Port-mapping operations by bounded outcome.",
        MetricKind::Counter,
    );
    for (outcome, count) in MAPPING_OUTCOMES.iter().zip(mapping_counts) {
        writer.sample(format!(
            "arca_sharing_mapping_outcomes_total{{outcome=\"{outcome}\"}} {count}"
        ));
    }

    let discovery = &status.discovery;
    writer.family(
        "arca_sharing_discovery_lookups_total",
        "Discovery lookups started since runtime start.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_discovery_lookups_total {}",
        discovery.lookups
    ));

    let endpoint_counts = [
        discovery.seed_endpoints,
        discovery.dht_endpoints,
        discovery.pex_accepted,
    ];
    writer.family(
        "arca_sharing_discovery_endpoints_total",
        "Discovery endpoints accepted by bounded source.",
        MetricKind::Counter,
    );
    for (source, count) in DISCOVERY_ENDPOINT_SOURCES.iter().zip(endpoint_counts) {
        writer.sample(format!(
            "arca_sharing_discovery_endpoints_total{{source=\"{source}\"}} {count}"
        ));
    }

    let failure_counts = [discovery.seed_failures, discovery.dht_failures];
    writer.family(
        "arca_sharing_discovery_failures_total",
        "Discovery stage failures by bounded source.",
        MetricKind::Counter,
    );
    for (source, count) in DISCOVERY_FAILURE_SOURCES.iter().zip(failure_counts) {
        writer.sample(format!(
            "arca_sharing_discovery_failures_total{{source=\"{source}\"}} {count}"
        ));
    }

    writer.family(
        "arca_sharing_discovery_pex_dropped_total",
        "PEX endpoints discarded by validation, dedupe or cap.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_discovery_pex_dropped_total {}",
        discovery.pex_dropped
    ));

    writer.family(
        "arca_sharing_discovery_dht_fallbacks_total",
        "DHT lookups that used configured bootstrap fallback.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_discovery_dht_fallbacks_total {}",
        discovery.dht_fallbacks
    ));

    writer.family(
        "arca_sharing_discovery_stage_timeouts_total",
        "Discovery stage deadlines that expired.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_discovery_stage_timeouts_total {}",
        discovery.stage_timeouts
    ));

    writer.family(
        "arca_sharing_discovery_caps_hit_total",
        "Discovery results that reached an endpoint or PEX cap.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_discovery_caps_hit_total {}",
        discovery.caps_hit
    ));

    let announce_counts = [discovery.announce_allowed, discovery.announce_refused];
    writer.family(
        "arca_sharing_discovery_announces_total",
        "Discovery lookups by bounded announce gate outcome.",
        MetricKind::Counter,
    );
    for (outcome, count) in DISCOVERY_ANNOUNCE_OUTCOMES.iter().zip(announce_counts) {
        writer.sample(format!(
            "arca_sharing_discovery_announces_total{{outcome=\"{outcome}\"}} {count}"
        ));
    }

    let duration_micros = u64::try_from(discovery.total_duration.as_micros()).unwrap_or(u64::MAX);
    writer.family(
        "arca_sharing_discovery_duration_microseconds_total",
        "Accumulated end-to-end discovery lookup duration in microseconds.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_discovery_duration_microseconds_total {duration_micros}"
    ));

    let global = &status.global_limits;
    writer.family(
        "arca_sharing_global_connections",
        "Active sharing connections across all sessions.",
        MetricKind::Gauge,
    );
    writer.sample(format!(
        "arca_sharing_global_connections {}",
        global.active_connections
    ));

    writer.family(
        "arca_sharing_global_connections_max",
        "Configured global concurrent sharing connection cap.",
        MetricKind::Gauge,
    );
    writer.sample(format!(
        "arca_sharing_global_connections_max {}",
        global.max_connections
    ));

    writer.family(
        "arca_sharing_global_connection_rate_limit",
        "Configured global sharing connection attempts/accepts per second.",
        MetricKind::Gauge,
    );
    writer.sample(format!(
        "arca_sharing_global_connection_rate_limit {}",
        global.connection_rate_per_sec
    ));

    writer.family(
        "arca_sharing_global_connection_attempts_total",
        "Global sharing connection attempts and accepted inbound connections.",
        MetricKind::Counter,
    );
    writer.sample(format!(
        "arca_sharing_global_connection_attempts_total {}",
        global.connection_attempts
    ));

    let rejection_counts = [global.rejected_concurrency, global.rejected_rate];
    writer.family(
        "arca_sharing_global_connection_rejections_total",
        "Global sharing connections rejected by bounded reason.",
        MetricKind::Counter,
    );
    for (reason, count) in GLOBAL_CONNECTION_REJECTION_REASONS
        .iter()
        .zip(rejection_counts)
    {
        writer.sample(format!(
            "arca_sharing_global_connection_rejections_total{{reason=\"{reason}\"}} {count}"
        ));
    }

    writer.finish()
}

async fn sharing_metrics(State(state): State<AppState>) -> Response {
    let status = state.jobs.sharing_status();
    (
        [(header::CONTENT_TYPE, SHARING_METRIC_CONTENT_TYPE)],
        render_sharing_metrics(&status),
    )
        .into_response()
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
    let accept_license_risk = body
        .get("accept_license_risk")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    for id in &ids {
        if let Err(err) = state.jobs.sharing_enable(id, mode, accept_license_risk) {
            if let Some(ack) = err.downcast_ref::<crate::sharing::policy::LicenseAckRequired>() {
                return conflict(json!({
                    "error": "license_ack_required",
                    "message": ack.to_string(),
                    "item": {
                        "id": id,
                        "license": &ack.facts.license,
                        "license_source": &ack.facts.license_source,
                        "license_files": &ack.facts.license_files,
                        "gated": ack.facts.gated,
                        "redistributable": ack.facts.redistribution,
                        "fingerprint": &ack.facts.fingerprint,
                        "warnings": &ack.warnings,
                    },
                }));
            }
            if let Some(block) = err.downcast_ref::<crate::sharing::policy::SharingBlocked>() {
                return conflict(json!({
                    "error": "sharing_blocked",
                    "message": block.to_string(),
                    "item": {
                        "id": id,
                        "license": &block.facts.license,
                        "license_source": &block.facts.license_source,
                        "license_files": &block.facts.license_files,
                        "gated": block.facts.gated,
                        "redistributable": block.facts.redistribution,
                        "fingerprint": &block.facts.fingerprint,
                        "warnings": &block.warnings,
                    },
                }));
            }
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

    #[test]
    fn job_actions_report_the_resulting_job() {
        let value = json!({ "ok": true, "job": { "id": "job-new" } });
        assert_eq!(action_result_job_id("job-source", &value), "job-new");
        assert_eq!(
            action_result_job_id("job-source", &json!({ "ok": true })),
            "job-source"
        );
    }

    #[test]
    fn complete_downloads_allow_force_or_update() {
        assert!(!refresh_requested(&json!({})));
        assert!(!refresh_requested(
            &json!({ "force": false, "update": false })
        ));
        assert!(refresh_requested(&json!({ "force": true })));
        assert!(refresh_requested(&json!({ "update": true })));
    }
}

#[cfg(test)]
mod metrics_tests {
    use super::*;
    use crate::discovery::stats::DiscoveryStatsSnapshot;
    use crate::sharing::manager::{
        ReachabilityReport, SessionReachabilityStatus, ShareItemStatus, ShareSessionStatus,
    };
    use crate::sharing::metadata::MetadataStatsSnapshot;
    use crate::sharing::reachability::service::ReachabilityFamilyView;
    use crate::sharing::reachability::{
        MappingMetricsSnapshot, ReachabilityStatsSnapshot, ReachabilityView,
    };
    use crate::sharing::runtime::{
        GlobalLimitStatsSnapshot, RuntimeStatsSnapshot, SessionProgressSnapshot,
    };

    fn progress(state: &str, pieces: u64, peers: [u64; 6]) -> SessionProgressSnapshot {
        SessionProgressSnapshot {
            state: state.to_string(),
            pieces_present: pieces,
            peers_connecting: peers[0],
            peers_connected: peers[1],
            peers_choked: peers[2],
            peers_interested: peers[3],
            peers_requesting: peers[4],
            peers_banned: peers[5],
            ..SessionProgressSnapshot::default()
        }
    }

    fn status_fixture() -> SharingStatus {
        SharingStatus {
            enabled: true,
            master_enabled: true,
            config_enabled: true,
            sessions_active: 1,
            state_path: "/tmp/secret-state/sharing.json".to_string(),
            items: vec![
                ShareItemStatus {
                    id: "secret-item-7f3".to_string(),
                    enabled: true,
                    mode: "auto".to_string(),
                    active: true,
                    paused: false,
                    license: "mit".to_string(),
                    license_source: "manifest".to_string(),
                    license_files: vec!["README.md".to_string()],
                    gated: false,
                    redistributable: "allowed".to_string(),
                    license_ack: true,
                    warnings: Vec::new(),
                },
                ShareItemStatus {
                    id: "idle-item-9c1".to_string(),
                    enabled: false,
                    mode: "auto".to_string(),
                    active: false,
                    paused: false,
                    license: String::new(),
                    license_source: String::new(),
                    license_files: Vec::new(),
                    gated: false,
                    redistributable: "unknown".to_string(),
                    license_ack: false,
                    warnings: Vec::new(),
                },
            ],
            sessions: vec![
                ShareSessionStatus {
                    id: "session-secret-abc".to_string(),
                    mode: "auto".to_string(),
                    finished: false,
                    progress: progress("running", 10, [1, 2, 0, 3, 4, 1]),
                },
                ShareSessionStatus {
                    id: "session-secret-def".to_string(),
                    mode: "auto".to_string(),
                    finished: false,
                    progress: progress("peer@198.51.100.9", 5, [0, 0, 0, 0, 0, 0]),
                },
            ],
            stats: RuntimeStatsSnapshot {
                pieces_verified: 7,
                pieces_failed: 2,
                bytes_downloaded: 1234,
                bytes_uploaded: 5678,
                ..RuntimeStatsSnapshot::default()
            },
            metadata: MetadataStatsSnapshot {
                fetches_started: 5,
                fetches_succeeded: 2,
                fetches_failed: 1,
                ..MetadataStatsSnapshot::default()
            },
            reachability: ReachabilityReport {
                enabled: true,
                wide: true,
                ipv6: "disabled".to_string(),
                reason: None,
                sessions: vec![SessionReachabilityStatus {
                    id: "reach-secret-xyz".to_string(),
                    view: ReachabilityView {
                        ipv4: ReachabilityFamilyView {
                            state: "mapped".to_string(),
                            endpoint: Some("192.0.2.55:6881".to_string()),
                            endpoint_present: true,
                            has_mapping: true,
                        },
                        ..ReachabilityView::default()
                    },
                }],
                stats: ReachabilityStatsSnapshot {
                    mapped: 3,
                    direct: 1,
                    unreachable: 2,
                    skipped: 4,
                    gateway_missing: 5,
                    ..ReachabilityStatsSnapshot::default()
                },
                mapping: MappingMetricsSnapshot {
                    add_succeeded: 6,
                    add_failed: 1,
                    renew_succeeded: 2,
                    renew_failed: 3,
                    delete_succeeded: 4,
                    delete_failed: 5,
                    conflicts: 1,
                    ..MappingMetricsSnapshot::default()
                },
            },
            discovery: DiscoveryStatsSnapshot {
                lookups: 9,
                seed_endpoints: 4,
                seed_failures: 2,
                dht_endpoints: 5,
                dht_failures: 1,
                dht_fallbacks: 3,
                pex_accepted: 7,
                pex_dropped: 2,
                caps_hit: 4,
                announce_allowed: 1,
                announce_refused: 6,
                stage_timeouts: 2,
                total_duration: std::time::Duration::from_micros(123_456),
                ..DiscoveryStatsSnapshot::default()
            },
            global_limits: GlobalLimitStatsSnapshot {
                active_connections: 3,
                max_connections: 128,
                connection_rate_per_sec: 64,
                connection_attempts: 12,
                rejected_concurrency: 2,
                rejected_rate: 4,
            },
            exposure: crate::sharing::manager::ExposureReport {
                listen_loopback: false,
                reverse_proxy_or_firewall_required: true,
                wide: true,
                reachability_enabled: true,
            },
        }
    }

    fn sample_lines(text: &str) -> Vec<&str> {
        text.lines()
            .filter(|line| line.starts_with("arca_sharing_"))
            .collect()
    }

    fn label_value<'a>(line: &'a str, key: &str) -> &'a str {
        let marker = format!("{key}=\"");
        let start = line.find(&marker).expect("label present") + marker.len();
        let rest = &line[start..];
        &rest[..rest.find('"').expect("label closed")]
    }

    #[test]
    fn renderer_emits_bounded_families_with_bounded_labels() {
        let text = render_sharing_metrics(&status_fixture());
        let families: Vec<&str> = text
            .lines()
            .filter_map(|line| line.strip_prefix("# TYPE "))
            .filter_map(|line| line.split_whitespace().next())
            .collect();
        let expected = [
            "arca_sharing_enabled",
            "arca_sharing_items_active",
            "arca_sharing_sessions",
            "arca_sharing_peers",
            "arca_sharing_pieces_present",
            "arca_sharing_pieces_verified",
            "arca_sharing_pieces_failed",
            "arca_sharing_bytes_downloaded",
            "arca_sharing_bytes_uploaded",
            "arca_sharing_metadata_fetches",
            "arca_sharing_reachability_outcomes",
            "arca_sharing_mapping_outcomes",
            "arca_sharing_discovery_lookups",
            "arca_sharing_discovery_endpoints",
            "arca_sharing_discovery_failures",
            "arca_sharing_discovery_pex_dropped",
            "arca_sharing_discovery_dht_fallbacks",
            "arca_sharing_discovery_stage_timeouts",
            "arca_sharing_discovery_caps_hit",
            "arca_sharing_discovery_announces",
            "arca_sharing_discovery_duration_microseconds",
            "arca_sharing_global_connections",
            "arca_sharing_global_connections_max",
            "arca_sharing_global_connection_rate_limit",
            "arca_sharing_global_connection_attempts",
            "arca_sharing_global_connection_rejections",
        ];
        assert_eq!(families.len(), 26, "families: {families:?}");
        for name in expected {
            assert!(families.contains(&name), "missing family {name}");
        }
        assert!(
            text.lines()
                .any(|line| line == "# TYPE arca_sharing_pieces_verified counter"),
            "counter families must use the base name"
        );

        let samples = sample_lines(&text);
        assert!(samples.len() <= SHARING_METRIC_SERIES_CAP);
        assert!(text.starts_with("# HELP arca_sharing_enabled "));
        assert!(text.ends_with("# EOF\n"), "missing trailing EOF");
        for line in &samples {
            let mut parts = line.split_whitespace();
            let name = parts.next().expect("metric name");
            assert!(name.starts_with("arca_sharing_"), "bad name: {line}");
            let value = parts.next().expect("metric value");
            assert!(value.parse::<u64>().is_ok(), "bad value: {line}");
            assert!(parts.next().is_none(), "extra tokens: {line}");
        }

        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_sessions{"))
        {
            assert!(SHARING_SESSION_STATES.contains(&label_value(line, "state")));
        }
        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_peers{"))
        {
            assert!(SHARING_PEER_STATES.contains(&label_value(line, "state")));
        }
        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_metadata_fetches_total{"))
        {
            assert!(METADATA_FETCH_OUTCOMES.contains(&label_value(line, "outcome")));
        }
        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_reachability_outcomes_total{"))
        {
            assert!(REACHABILITY_OUTCOMES.contains(&label_value(line, "outcome")));
        }
        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_mapping_outcomes_total{"))
        {
            assert!(MAPPING_OUTCOMES.contains(&label_value(line, "outcome")));
        }
        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_discovery_endpoints_total{"))
        {
            assert!(DISCOVERY_ENDPOINT_SOURCES.contains(&label_value(line, "source")));
        }
        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_discovery_failures_total{"))
        {
            assert!(DISCOVERY_FAILURE_SOURCES.contains(&label_value(line, "source")));
        }
        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_discovery_announces_total{"))
        {
            assert!(DISCOVERY_ANNOUNCE_OUTCOMES.contains(&label_value(line, "outcome")));
        }
        for line in samples
            .iter()
            .filter(|line| line.starts_with("arca_sharing_global_connection_rejections_total{"))
        {
            assert!(GLOBAL_CONNECTION_REJECTION_REASONS.contains(&label_value(line, "reason")));
        }
    }

    #[test]
    fn renderer_enforces_series_cap() {
        let status = status_fixture();
        let text = render_sharing_metrics(&status);
        assert!(sample_lines(&text).len() <= SHARING_METRIC_SERIES_CAP);

        let capped = render_sharing_metrics_with_cap(&status, 10);
        assert_eq!(sample_lines(&capped).len(), 10);
        assert!(capped.ends_with("# EOF\n"));
    }

    #[test]
    fn renderer_uses_snapshot_values() {
        let text = render_sharing_metrics(&status_fixture());
        for expected in [
            "arca_sharing_enabled 1",
            "arca_sharing_items_active 1",
            "arca_sharing_sessions{state=\"running\"} 1",
            "arca_sharing_sessions{state=\"other\"} 1",
            "arca_sharing_peers{state=\"connecting\"} 1",
            "arca_sharing_peers{state=\"connected\"} 2",
            "arca_sharing_peers{state=\"interested\"} 3",
            "arca_sharing_peers{state=\"requesting\"} 4",
            "arca_sharing_peers{state=\"banned\"} 1",
            "arca_sharing_pieces_present 15",
            "arca_sharing_pieces_verified_total 7",
            "arca_sharing_pieces_failed_total 2",
            "arca_sharing_bytes_downloaded_total 1234",
            "arca_sharing_bytes_uploaded_total 5678",
            "arca_sharing_metadata_fetches_total{outcome=\"started\"} 5",
            "arca_sharing_metadata_fetches_total{outcome=\"succeeded\"} 2",
            "arca_sharing_metadata_fetches_total{outcome=\"failed\"} 1",
            "arca_sharing_reachability_outcomes_total{outcome=\"mapped\"} 3",
            "arca_sharing_reachability_outcomes_total{outcome=\"direct\"} 1",
            "arca_sharing_reachability_outcomes_total{outcome=\"unreachable\"} 2",
            "arca_sharing_reachability_outcomes_total{outcome=\"skipped\"} 4",
            "arca_sharing_reachability_outcomes_total{outcome=\"gateway_missing\"} 5",
            "arca_sharing_mapping_outcomes_total{outcome=\"add_ok\"} 6",
            "arca_sharing_mapping_outcomes_total{outcome=\"add_fail\"} 1",
            "arca_sharing_mapping_outcomes_total{outcome=\"renew_ok\"} 2",
            "arca_sharing_mapping_outcomes_total{outcome=\"renew_fail\"} 3",
            "arca_sharing_mapping_outcomes_total{outcome=\"delete_ok\"} 4",
            "arca_sharing_mapping_outcomes_total{outcome=\"delete_fail\"} 5",
            "arca_sharing_mapping_outcomes_total{outcome=\"conflict\"} 1",
            "arca_sharing_discovery_lookups_total 9",
            "arca_sharing_discovery_endpoints_total{source=\"dns_seed\"} 4",
            "arca_sharing_discovery_endpoints_total{source=\"dht\"} 5",
            "arca_sharing_discovery_endpoints_total{source=\"pex\"} 7",
            "arca_sharing_discovery_failures_total{source=\"dns_seed\"} 2",
            "arca_sharing_discovery_failures_total{source=\"dht\"} 1",
            "arca_sharing_discovery_pex_dropped_total 2",
            "arca_sharing_discovery_dht_fallbacks_total 3",
            "arca_sharing_discovery_stage_timeouts_total 2",
            "arca_sharing_discovery_caps_hit_total 4",
            "arca_sharing_discovery_announces_total{outcome=\"allowed\"} 1",
            "arca_sharing_discovery_announces_total{outcome=\"refused\"} 6",
            "arca_sharing_discovery_duration_microseconds_total 123456",
            "arca_sharing_global_connections 3",
            "arca_sharing_global_connections_max 128",
            "arca_sharing_global_connection_rate_limit 64",
            "arca_sharing_global_connection_attempts_total 12",
            "arca_sharing_global_connection_rejections_total{reason=\"concurrency\"} 2",
            "arca_sharing_global_connection_rejections_total{reason=\"rate\"} 4",
        ] {
            assert!(text.contains(expected), "missing {expected} in:\n{text}");
        }
    }

    #[test]
    fn renderer_does_not_echo_ids_addresses_or_content() {
        let text = render_sharing_metrics(&status_fixture());
        for value in [
            "secret-item-7f3",
            "idle-item-9c1",
            "session-secret",
            "reach-secret",
            "192.0.2.55",
            "198.51.100.9",
            "/tmp/secret-state",
        ] {
            assert!(!text.contains(value), "leaked {value} in:\n{text}");
        }
        assert!(text.contains("arca_sharing_sessions{state=\"other\"} 1"));
    }

    #[test]
    fn renderer_handles_saturated_durations_and_unknown_values_without_growing_labels() {
        let mut status = status_fixture();
        status.discovery.total_duration = std::time::Duration::from_secs(u64::MAX);
        status.discovery.lookups = u64::MAX;
        status.sessions[0].progress.state = "x\"} evil=1".to_string();
        status.sessions[1].progress.state = "UPPER".to_string();
        let text = render_sharing_metrics(&status);
        assert!(text
            .contains("arca_sharing_discovery_duration_microseconds_total 18446744073709551615"));
        assert!(text.contains("arca_sharing_discovery_lookups_total 18446744073709551615"));
        assert!(text.contains("arca_sharing_sessions{state=\"other\"} 2"));
        assert!(!text.contains("evil"));
        assert!(!text.contains("UPPER"));
        assert!(sample_lines(&text).len() <= SHARING_METRIC_SERIES_CAP);
    }
}
