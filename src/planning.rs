use crate::archive::{Lock, Manifest, ManifestItem};
use crate::config::{Config, VolumeConfig};
use crate::engine;
use crate::hf::HfClient;
use crate::index::human_bytes;
use crate::server::AppState;
use anyhow::{bail, Context, Result};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use fs2::available_space;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_PREVIEW_ITEMS: usize = 8;
const SAMPLE_FILES: usize = 12;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/manifest", get(manifest_get))
        .route("/manifest/inspect", post(manifest_inspect))
        .route("/manifest/preview", post(manifest_preview))
        .route("/manifest/apply", post(manifest_apply))
}

#[derive(Deserialize, Default)]
struct VolumeQuery {
    #[serde(default)]
    volume: String,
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

fn bad_details(message: &str, details: &[String]) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message, "details": details })),
    )
        .into_response()
}

fn conflict(message: impl std::fmt::Display) -> Response {
    (
        StatusCode::CONFLICT,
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

fn volume_for<'a>(config: &'a Config, requested: &str) -> Result<&'a VolumeConfig> {
    if requested.trim().is_empty() {
        config.volumes.first().context("no volume configured")
    } else {
        config
            .volume(requested.trim())
            .with_context(|| format!("volume {requested} not configured"))
    }
}

/// A configured root that is not a directory is an unavailable mount, not an
/// empty archive. Refuse to read or write through it instead of falling back to
/// an empty manifest.
fn require_available(volume: &VolumeConfig) -> Result<()> {
    if !volume.root.is_dir() {
        bail!(
            "volume {} is not available: {} is not a directory; check the mount and retry",
            volume.id,
            volume.root.display()
        );
    }
    Ok(())
}

fn manifest_sha(manifest: &Manifest) -> String {
    let bytes = serde_json::to_vec(manifest).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn summary(manifest: &Manifest, root: &Path, reserve_gb: f64) -> Value {
    let declared: f64 = manifest
        .items
        .iter()
        .map(|item| item.size_gb.max(0.0))
        .sum();
    let core: f64 = manifest
        .items
        .iter()
        .filter(|item| item.tier == "core")
        .map(|item| item.size_gb.max(0.0))
        .sum();
    let extended: f64 = manifest
        .items
        .iter()
        .filter(|item| item.tier == "extended")
        .map(|item| item.size_gb.max(0.0))
        .sum();
    let optional: f64 = manifest
        .items
        .iter()
        .filter(|item| item.tier == "optional")
        .map(|item| item.size_gb.max(0.0))
        .sum();
    let budget_basis = budget_basis_gb(manifest);
    let free = available_space(root).unwrap_or(0);
    json!({
        "items": manifest.items.len(),
        "declared_gb": round4(declared),
        "core_gb": round4(core),
        "extended_gb": round4(extended),
        "optional_gb": round4(optional),
        "budget_gb": manifest.archive.budget_gb,
        "budget_tier": manifest.archive.default_tier,
        "budget_basis_gb": round4(budget_basis),
        "budget_left_gb": round4(manifest.archive.budget_gb - budget_basis),
        "free_bytes": free,
        "free_human": human_bytes(free),
        "reserve_gb": reserve_gb,
    })
}

/// The budget applies to the default tier, as in `plan` selection:
/// `optional` items do not consume budget until chosen by hand.
fn budget_basis_gb(manifest: &Manifest) -> f64 {
    let default_tier = manifest.archive.default_tier.trim();
    let rank = match default_tier {
        "extended" => 1,
        "optional" | "all" => 2,
        _ => 0,
    };
    manifest
        .items
        .iter()
        .filter(|item| match item.tier.as_str() {
            "core" | "" => true,
            "extended" => rank >= 1,
            "optional" => rank >= 2,
            _ => false,
        })
        .map(|item| item.size_gb.max(0.0))
        .sum()
}

async fn manifest_get(State(state): State<AppState>, Query(query): Query<VolumeQuery>) -> Response {
    let volume = match volume_for(&state.config, &query.volume) {
        Ok(volume) => volume,
        Err(err) => return bad(format!("{err:#}")),
    };
    if let Err(err) = require_available(volume) {
        return bad(format!("{err:#}"));
    }
    let manifest = match Manifest::load(&volume.root) {
        Ok(manifest) => manifest,
        Err(err) => return internal(format!("manifest read failed: {err:#}")),
    };
    let archive = state.index.read().await.clone();
    let annotations: BTreeMap<String, Value> = archive
        .items
        .iter()
        .filter(|item| item.volume == volume.id)
        .map(|item| {
            (
                item.id.clone(),
                json!({
                    "complete": item.complete,
                    "size_bytes": item.size_bytes,
                    "file_count": item.file_count,
                    "downloaded_at": item.downloaded_at,
                }),
            )
        })
        .collect();
    let reserve_gb = state.control.read().await.engine.reserve_gb;
    ok(json!({
        "ok": true,
        "volume": {
            "id": volume.id,
            "root": volume.root.display().to_string(),
            "budget_gb": manifest.archive.budget_gb,
            "read_only": volume.read_only,
        },
        "volumes": state.config.volumes.iter().map(|volume| json!({
            "id": volume.id,
            "root": volume.root.display().to_string(),
            "read_only": volume.read_only,
        })).collect::<Vec<_>>(),
        "manifest": manifest,
        "sha256": manifest_sha(&manifest),
        "summary": summary(&manifest, &volume.root, reserve_gb),
        "annotations": annotations,
    }))
}

fn draft_item(body: &Value) -> Result<ManifestItem> {
    let mut value = body.get("item").cloned().unwrap_or_else(|| body.clone());
    let object = value
        .as_object_mut()
        .context("invalid item: expected a JSON object")?;
    let fill = |object: &mut serde_json::Map<String, Value>, key: &str, default: &str| {
        let empty = object
            .get(key)
            .and_then(Value::as_str)
            .map(|value| value.trim().is_empty())
            .unwrap_or(true);
        if empty {
            object.insert(key.to_string(), json!(default));
        }
    };
    fill(object, "id", "preview");
    fill(object, "kind", "model");
    fill(object, "target", "preview");
    serde_json::from_value(Value::Object(object.clone())).context("invalid item")
}

async fn manifest_inspect(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let item = match draft_item(&body) {
        Ok(item) => item,
        Err(err) => return bad(format!("{err:#}")),
    };
    let volume = match volume_for(
        &state.config,
        body.get("volume").and_then(Value::as_str).unwrap_or(""),
    ) {
        Ok(volume) => volume,
        Err(err) => return bad(format!("{err:#}")),
    };
    if let Err(err) = require_available(volume) {
        return bad(format!("{err:#}"));
    }
    let manifest = match Manifest::load(&volume.root) {
        Ok(manifest) => manifest,
        Err(err) => return internal(format!("manifest read failed: {err:#}")),
    };
    if let Err(err) = engine::validate_patterns(&item, &manifest.defaults) {
        return bad(format!("{err:#}"));
    }
    let (hf_endpoint, hf_token) = {
        let control = state.control.read().await;
        (
            control.hf_endpoint(&state.config),
            control.hf_token(&state.config),
        )
    };
    match inspect_item(&manifest, &item, &hf_endpoint, hf_token, &state.config).await {
        Ok(mut info) => {
            info["ok"] = json!(true);
            ok(info)
        }
        Err(err) => bad(format!("{err:#}")),
    }
}

async fn inspect_item(
    manifest: &Manifest,
    item: &ManifestItem,
    hf_endpoint: &str,
    hf_token: Option<String>,
    config: &Config,
) -> Result<Value> {
    if item.kind == "git" || item.kind == "manual" || item.repo.trim().is_empty() {
        return Ok(json!({
            "network": false,
            "kind": item.kind,
            "repo": item.repo,
            "message": "size and files cannot be estimated without a Hugging Face source",
        }));
    }
    if item.is_ollama() {
        return ollama_inspect(config, item).await;
    }
    let client = HfClient::new(hf_endpoint, hf_token.clone())?;
    let meta = client
        .repo_meta(item.repo_type(), &item.repo, item.revision())
        .await?;
    let files = client.tree(item.repo_type(), &item.repo, &meta.sha).await?;
    let total_files = files.len();
    let total_bytes: u64 = files.iter().map(|file| file.size).sum();
    let selected = engine::resolve_files(item, &manifest.defaults, files)?;
    let selected_bytes: u64 = selected.iter().map(|file| file.size).sum();
    let sample: Vec<Value> = selected
        .iter()
        .take(SAMPLE_FILES)
        .map(|file| json!({ "path": file.path, "size": file.size }))
        .collect();
    Ok(json!({
        "network": true,
        "id": item.id,
        "kind": item.kind,
        "repo": item.repo,
        "revision_requested": item.revision(),
        "commit": meta.sha,
        "license": meta.license,
        "gated": meta.gated,
        "last_modified": meta.last_modified,
        "used_storage": meta.used_storage,
        "total_files": total_files,
        "total_bytes": total_bytes,
        "total_human": human_bytes(total_bytes),
        "selected_files": selected.len(),
        "selected_bytes": selected_bytes,
        "selected_human": human_bytes(selected_bytes),
        "suggested_size_gb": round6(selected_bytes as f64 / 1_000_000_000.0),
        "sample": sample,
        "truncated": selected.len() > SAMPLE_FILES,
    }))
}

/// Ollama inspection resolves the tag through the OCI registry, lists the
/// available platforms and reports the bundle facts the review needs. Nothing
/// is written: the download job repeats the resolution and verifies digests.
async fn ollama_inspect(config: &Config, item: &ManifestItem) -> Result<Value> {
    let report = crate::ollama::inspect_item(&config.registry, item).await?;
    let total_files = report.layers.len();
    let sample: Vec<Value> = report
        .layers
        .iter()
        .take(SAMPLE_FILES)
        .map(|layer| json!({ "path": layer.path, "size": layer.size, "role": layer.role }))
        .collect();
    let mut value = serde_json::to_value(&report)?;
    let object = value.as_object_mut().context("inspect report object")?;
    object.insert("network".to_string(), json!(true));
    object.insert("source".to_string(), json!("ollama"));
    object.insert("id".to_string(), json!(item.id));
    object.insert("kind".to_string(), json!(item.kind));
    object.insert("repo".to_string(), json!(item.repo));
    object.insert("revision_requested".to_string(), json!(item.revision()));
    object.insert("commit".to_string(), json!(report.manifest_digest));
    object.insert("gated".to_string(), json!(false));
    object.insert("total_files".to_string(), json!(total_files));
    object.insert(
        "total_human".to_string(),
        json!(human_bytes(report.total_bytes)),
    );
    object.insert("selected_files".to_string(), json!(total_files));
    object.insert("selected_bytes".to_string(), json!(report.total_bytes));
    object.insert(
        "selected_human".to_string(),
        json!(human_bytes(report.total_bytes)),
    );
    object.insert(
        "suggested_size_gb".to_string(),
        json!(round6(report.total_bytes as f64 / 1_000_000_000.0)),
    );
    object.insert("sample".to_string(), json!(sample));
    object.insert("truncated".to_string(), json!(total_files > SAMPLE_FILES));
    Ok(value)
}

fn decode_item(value: &Value) -> Result<ManifestItem> {
    let item: ManifestItem = serde_json::from_value(value.clone()).context("invalid item")?;
    if item.id.trim().is_empty() {
        bail!("item without id");
    }
    if item.target.trim().is_empty() {
        bail!("item {}: missing target", item.id);
    }
    Ok(item)
}

fn prepare(manifest: &Manifest, body: &Value) -> Result<(Manifest, String, Vec<String>)> {
    let mut candidate = manifest.clone();
    let action = body
        .get("action")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            if body.get("items").is_some() {
                "import".to_string()
            } else if body.get("id").is_some() && body.get("item").is_none() {
                "remove".to_string()
            } else {
                "upsert".to_string()
            }
        });
    let mut ids = Vec::new();
    match action.as_str() {
        "upsert" => {
            let value = body.get("item").context("missing item")?;
            let item = decode_item(value)?;
            ids.push(item.id.clone());
            match candidate
                .items
                .iter()
                .position(|existing| existing.id == item.id)
            {
                Some(position) => candidate.items[position] = item,
                None => candidate.items.push(item),
            }
        }
        "remove" => {
            let id = body
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .context("missing item id")?;
            let position = candidate
                .items
                .iter()
                .position(|item| item.id == id)
                .with_context(|| format!("item {id} not present in the manifest"))?;
            ids.push(candidate.items.remove(position).id);
        }
        "import" => {
            let values = body
                .get("items")
                .and_then(Value::as_array)
                .context("missing items list")?;
            if body
                .get("replace")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                candidate.items.clear();
            }
            for value in values {
                let item = decode_item(value)?;
                if ids.contains(&item.id) {
                    bail!("duplicate item in import: {}", item.id);
                }
                ids.push(item.id.clone());
                match candidate
                    .items
                    .iter()
                    .position(|existing| existing.id == item.id)
                {
                    Some(position) => candidate.items[position] = item,
                    None => candidate.items.push(item),
                }
            }
        }
        other => bail!("unknown manifest action: {other}"),
    }
    Ok((candidate, action, ids))
}

fn changed_ids(current: &Manifest, candidate: &Manifest) -> Vec<String> {
    let before: HashMap<&str, &ManifestItem> = current
        .items
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    let mut ids = Vec::new();
    for item in &candidate.items {
        match before.get(item.id.as_str()) {
            Some(old) if serde_json::to_value(old).ok() == serde_json::to_value(item).ok() => {}
            _ => ids.push(item.id.clone()),
        }
    }
    ids
}

fn manifest_diff(current: &Manifest, candidate: &Manifest) -> Value {
    let before: BTreeMap<&str, &ManifestItem> = current
        .items
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    let after: BTreeMap<&str, &ManifestItem> = candidate
        .items
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    let added: Vec<String> = after
        .keys()
        .filter(|id| !before.contains_key(*id))
        .map(|id| id.to_string())
        .collect();
    let removed: Vec<String> = before
        .keys()
        .filter(|id| !after.contains_key(*id))
        .map(|id| id.to_string())
        .collect();
    let mut changed = Vec::new();
    for (id, item) in &after {
        let Some(old) = before.get(id) else {
            continue;
        };
        let old_value = serde_json::to_value(old).unwrap_or(Value::Null);
        let new_value = serde_json::to_value(item).unwrap_or(Value::Null);
        if old_value == new_value {
            continue;
        }
        let mut fields = Vec::new();
        if let (Some(old_map), Some(new_map)) = (old_value.as_object(), new_value.as_object()) {
            let keys: std::collections::BTreeSet<&String> =
                old_map.keys().chain(new_map.keys()).collect();
            for key in keys {
                let old_field = old_map.get(key).cloned().unwrap_or(Value::Null);
                let new_field = new_map.get(key).cloned().unwrap_or(Value::Null);
                if old_field != new_field {
                    fields.push(json!({ "field": key, "from": old_field, "to": new_field }));
                }
            }
        }
        changed.push(json!({ "id": id, "fields": fields }));
    }
    json!({ "added": added, "removed": removed, "changed": changed })
}

fn check_candidate(
    manifest: &Manifest,
    current: &Manifest,
    root: &Path,
    reserve_gb: f64,
) -> (Vec<String>, Vec<String>) {
    let mut errors = manifest.validate();
    let mut warnings = Vec::new();
    let declared = budget_basis_gb(manifest);
    if manifest.archive.budget_gb > 0.0 && declared > manifest.archive.budget_gb + 1e-9 {
        let before = budget_basis_gb(current);
        if declared > before + 1e-9 {
            errors.push(format!(
                "{} budget exceeded: {:.1} GB declared out of {:.1} GB",
                manifest.archive.default_tier, declared, manifest.archive.budget_gb
            ));
        } else {
            warnings.push(format!(
                "{} budget already exceeded: {:.1} GB declared out of {:.1} GB; this change does not increase it",
                manifest.archive.default_tier, declared, manifest.archive.budget_gb
            ));
        }
    }
    let mut targets: HashMap<&str, &str> = HashMap::new();
    for item in &manifest.items {
        let target = item.target.trim().trim_end_matches('/');
        if target.is_empty() {
            continue;
        }
        if let Some(previous) = targets.insert(target, item.id.as_str()) {
            errors.push(format!(
                "duplicate target {target}: used by {previous} and {}",
                item.id
            ));
        }
    }
    let mut target_list: Vec<&str> = targets.keys().copied().collect();
    target_list.sort();
    for (index, left) in target_list.iter().enumerate() {
        for right in target_list.iter().skip(index + 1) {
            if right.starts_with(&format!("{left}/")) {
                warnings.push(format!(
                    "nested targets: {left} contains {right}; files may overlap"
                ));
            }
        }
    }
    let free = available_space(root).unwrap_or(0) as f64;
    let reserve = reserve_gb.max(0.0) * 1_000_000_000.0;
    if declared * 1_000_000_000.0 > free - reserve {
        warnings.push(format!(
            "space: {:.1} GB declared, {} free with {} reserved",
            declared,
            human_bytes(free.max(0.0) as u64),
            human_bytes(reserve.max(0.0) as u64)
        ));
    }
    if let Ok(locks) = Lock::load_all(root) {
        for item in &manifest.items {
            if let Some(lock) = locks.get(&item.id) {
                if lock.target != item.target {
                    warnings.push(format!(
                        "{}: existing lock for target {}, the new target {} requires --force or a new verification",
                        item.id, lock.target, item.target
                    ));
                }
            }
        }
    }
    (errors, warnings)
}

async fn manifest_preview(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let volume = match volume_for(
        &state.config,
        body.get("volume").and_then(Value::as_str).unwrap_or(""),
    ) {
        Ok(volume) => volume,
        Err(err) => return bad(format!("{err:#}")),
    };
    if let Err(err) = require_available(volume) {
        return bad(format!("{err:#}"));
    }
    let current = match Manifest::load(&volume.root) {
        Ok(manifest) => manifest,
        Err(err) => return internal(format!("manifest read failed: {err:#}")),
    };
    let (candidate, action, ids) = match prepare(&current, &body) {
        Ok(prepared) => prepared,
        Err(err) => return bad(format!("{err:#}")),
    };
    let (reserve_gb, hf_endpoint, hf_token) = {
        let control = state.control.read().await;
        (
            control.engine.reserve_gb,
            control.hf_endpoint(&state.config),
            control.hf_token(&state.config),
        )
    };
    let (mut errors, mut warnings) =
        check_candidate(&candidate, &current, &volume.root, reserve_gb);
    let changed = changed_ids(&current, &candidate);
    let diff = manifest_diff(&current, &candidate);
    if let Ok(locks) = Lock::load_all(&volume.root) {
        if let Some(removed) = diff.get("removed").and_then(Value::as_array) {
            for id in removed.iter().filter_map(Value::as_str) {
                if locks.contains_key(id) {
                    warnings.push(format!(
                        "{id}: lock present; the item will remain visible in the catalog until the lock and files are removed by hand"
                    ));
                }
            }
        }
    }

    if changed.len() > MAX_PREVIEW_ITEMS {
        warnings.push(format!(
            "file preview limited to the first {MAX_PREVIEW_ITEMS} changed items"
        ));
    }
    let existing = if action == "upsert" {
        ids.first()
            .and_then(|id| current.items.iter().find(|item| &item.id == id))
            .cloned()
    } else {
        None
    };
    let will_replace = existing.is_some();
    let mut selections = Vec::new();
    for id in changed.iter().take(MAX_PREVIEW_ITEMS) {
        let Some(item) = candidate.items.iter().find(|item| &item.id == id) else {
            continue;
        };
        if let Err(err) = engine::validate_patterns(item, &candidate.defaults) {
            errors.push(format!("{id}: {err:#}"));
            continue;
        }
        if item.kind != "git" && item.kind != "manual" && !item.is_ollama() {
            let gated = item.gated.as_bool().unwrap_or(false)
                || item.gated.as_str().is_some_and(|value| !value.is_empty());
            if gated && hf_token.is_none() {
                warnings.push(format!(
                    "{id}: gated repo without HF token; set one in Settings or arca.toml before downloading"
                ));
            }
        }
        if item.kind != "git" && item.kind != "manual" && item.size_gb <= 0.0 {
            warnings.push(format!(
                "{id}: size_gb not set, the budget may be underestimated"
            ));
        }
        match inspect_item(
            &candidate,
            item,
            &hf_endpoint,
            hf_token.clone(),
            &state.config,
        )
        .await
        {
            Ok(info) => {
                if let Some(actual) = info.get("selected_bytes").and_then(Value::as_u64) {
                    if item.size_gb > 0.0 && actual > 0 {
                        let declared = item.expected_bytes() as f64;
                        let delta = (declared - actual as f64).abs() / actual as f64;
                        if delta > 0.25 {
                            warnings.push(format!(
                                "{id}: declared size_gb {:.4} GB, actual selection {:.4} GB",
                                item.size_gb,
                                actual as f64 / 1_000_000_000.0
                            ));
                        }
                    }
                }
                selections.push(info);
            }
            Err(err) => warnings.push(format!("{id}: file preview unavailable: {err:#}")),
        }
    }

    ok(json!({
        "ok": errors.is_empty(),
        "action": action,
        "ids": ids,
        "volume": volume.id,
        "read_only": volume.read_only,
        "base_sha256": manifest_sha(&current),
        "will_replace": will_replace,
        "existing": existing,
        "diff": diff,
        "errors": errors,
        "warnings": warnings,
        "selections": selections,
        "summary": summary(&candidate, &volume.root, reserve_gb),
    }))
}

/// Replacement is allowed only when the operator explicitly confirms it.
fn replacement_confirmed(body: &Value, existing: Option<&ManifestItem>) -> bool {
    existing.is_none()
        || body
            .get("confirm_replace")
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

async fn manifest_apply(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let _guard = state.manifest_lock.lock().await;
    let volume = match volume_for(
        &state.config,
        body.get("volume").and_then(Value::as_str).unwrap_or(""),
    ) {
        Ok(volume) => volume,
        Err(err) => return bad(format!("{err:#}")),
    };
    if let Err(err) = require_available(volume) {
        return bad(format!("{err:#}"));
    }
    if volume.read_only {
        return bad(format!(
            "volume {} is read-only: enable writing in the configuration",
            volume.id
        ));
    }
    let current = match Manifest::load(&volume.root) {
        Ok(manifest) => manifest,
        Err(err) => return internal(format!("manifest read failed: {err:#}")),
    };
    let base_sha = manifest_sha(&current);
    let Some(expected) = body
        .get("base_sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return bad("missing base_sha256: redo the preview before applying");
    };
    if expected != base_sha {
        return conflict("manifest changed after the preview: reload and retry");
    }
    let (mut candidate, action, ids) = match prepare(&current, &body) {
        Ok(prepared) => prepared,
        Err(err) => return bad(format!("{err:#}")),
    };
    if action == "upsert" {
        let existing = ids
            .first()
            .and_then(|id| current.items.iter().find(|item| &item.id == id));
        if !replacement_confirmed(&body, existing) {
            let existing = existing.expect("an unconfirmed replacement has an existing item");
            return conflict(json!({
                "error": "replace_required",
                "message": format!(
                    "item {} already exists: confirm that the manifest entry may be replaced",
                    existing.id
                ),
                "id": existing.id,
                "existing": existing,
            }));
        }
    }
    let reserve_gb = state.control.read().await.engine.reserve_gb;
    let (mut errors, mut warnings) =
        check_candidate(&candidate, &current, &volume.root, reserve_gb);
    for id in changed_ids(&current, &candidate) {
        if let Some(item) = candidate.items.iter().find(|item| item.id == id) {
            if let Err(err) = engine::validate_patterns(item, &candidate.defaults) {
                errors.push(format!("{id}: {err:#}"));
            }
        }
    }
    if !errors.is_empty() {
        return bad_details("manifest not applied", &errors);
    }

    let backup = match backup_manifest(&volume.root) {
        Ok(path) => path,
        Err(err) => return internal(format!("manifest backup failed: {err:#}")),
    };
    if let Err(err) = candidate.save(&volume.root) {
        return internal(format!("manifest save failed: {err:#}"));
    }
    let new_sha = manifest_sha(&candidate);
    let diff = manifest_diff(&current, &candidate);
    if let Err(err) = append_audit(
        &volume.root,
        json!({
            "at": chrono::Local::now().to_rfc3339(),
            "action": action,
            "volume": volume.id,
            "ids": ids,
            "diff": diff.clone(),
            "base_sha256": base_sha,
            "new_sha256": new_sha,
            "backup": backup.as_ref().map(|path| path.display().to_string()),
            "actor": "admin",
        }),
    ) {
        warnings.push(format!("audit not written: {err:#}"));
    }
    let index = match state.jobs.rebuild_index().await {
        Ok(index) => json!({
            "items": index.items.len(),
            "complete": index.complete_count(),
            "bytes": index.total_bytes_complete(),
            "human": human_bytes(index.total_bytes_complete()),
        }),
        Err(err) => {
            warnings.push(format!("index not rebuilt immediately: {err:#}"));
            Value::Null
        }
    };

    ok(json!({
        "ok": true,
        "volume": volume.id,
        "action": action,
        "sha256": new_sha,
        "diff": diff,
        "backup": backup.map(|path| path.display().to_string()),
        "warnings": warnings,
        "summary": summary(&candidate, &volume.root, reserve_gb),
        "index": index,
    }))
}

fn backup_manifest(root: &Path) -> Result<Option<PathBuf>> {
    let source = Manifest::path(root);
    if !source.exists() {
        return Ok(None);
    }
    let dir = root.join("00_meta").join("backups");
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let mut target = dir.join(format!("manifest-{stamp}.json"));
    let mut counter = 1;
    while target.exists() {
        target = dir.join(format!("manifest-{stamp}-{counter}.json"));
        counter += 1;
    }
    std::fs::copy(&source, &target)
        .with_context(|| format!("copy of {} to {}", source.display(), target.display()))?;
    Ok(Some(target))
}

fn append_audit(root: &Path, entry: Value) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, target: &str, size_gb: f64) -> ManifestItem {
        serde_json::from_value(json!({
            "id": id,
            "kind": "model",
            "repo": "demo/model",
            "target": target,
            "size_gb": size_gb,
        }))
        .unwrap()
    }

    #[test]
    fn diff_reports_added_changed_and_removed() {
        let mut current = Manifest::empty(Path::new("D:/tmp/arca"), "Test");
        current.items.push(item("a", "a", 1.0));
        current.items.push(item("b", "b", 2.0));
        let mut candidate = current.clone();
        candidate.items.retain(|entry| entry.id != "b");
        candidate.items.push(item("c", "c", 3.0));
        candidate.items[0].size_gb = 4.0;
        let diff = manifest_diff(&current, &candidate);
        assert_eq!(diff["added"], json!(["c"]));
        assert_eq!(diff["removed"], json!(["b"]));
        assert_eq!(diff["changed"][0]["id"], json!("a"));
    }

    #[test]
    fn prepare_rejects_duplicate_targets() {
        let mut current = Manifest::empty(Path::new("D:/tmp/arca"), "Test");
        current.items.push(item("a", "same", 1.0));
        let body = json!({
            "action": "upsert",
            "item": {
                "id": "b",
                "kind": "model",
                "repo": "demo/model",
                "target": "same",
                "size_gb": 1.0
            }
        });
        let (candidate, _, _) = prepare(&current, &body).unwrap();
        let (errors, _) = check_candidate(&candidate, &current, Path::new("D:/tmp"), 0.0);
        assert!(errors
            .iter()
            .any(|error| error.contains("duplicate target")));
    }

    #[test]
    fn replacing_an_existing_item_needs_confirmation() {
        let mut current = Manifest::empty(Path::new("D:/tmp/arca"), "Test");
        current.items.push(item("a", "a", 1.0));
        let body = json!({
            "action": "upsert",
            "item": {
                "id": "a",
                "kind": "model",
                "repo": "demo/model",
                "target": "a",
                "size_gb": 2.0
            }
        });
        let (candidate, action, ids) = prepare(&current, &body).unwrap();
        assert_eq!(action, "upsert");
        let existing = ids
            .first()
            .and_then(|id| current.items.iter().find(|entry| &entry.id == id));
        assert!(existing.is_some());
        assert!(!replacement_confirmed(&json!({}), existing));
        assert!(!replacement_confirmed(
            &json!({ "confirm_replace": false }),
            existing
        ));
        assert!(replacement_confirmed(
            &json!({ "confirm_replace": true }),
            existing
        ));
        assert!(replacement_confirmed(&json!({}), None));
        assert_eq!(candidate.items.len(), 1);
    }

    #[test]
    fn prepare_import_merges_by_id() {
        let current = Manifest::empty(Path::new("D:/tmp/arca"), "Test");
        let body = json!({
            "action": "import",
            "items": [
                { "id": "a", "kind": "model", "repo": "demo/model", "target": "a", "size_gb": 1.0 },
                { "id": "b", "kind": "dataset", "repo": "demo/data", "target": "b", "size_gb": 2.0 }
            ]
        });
        let (candidate, action, ids) = prepare(&current, &body).unwrap();
        assert_eq!(action, "import");
        assert_eq!(ids, vec!["a", "b"]);
        assert_eq!(candidate.items.len(), 2);
    }

    #[test]
    fn budget_counts_only_default_tier() {
        let mut current = Manifest::empty(Path::new("D:/tmp/arca"), "Test");
        current.archive.budget_gb = 10.0;
        let mut core = item("core", "core", 8.0);
        core.tier = "core".to_string();
        current.items.push(core);

        let mut candidate = current.clone();
        let mut optional = item("optional", "optional", 100.0);
        optional.tier = "optional".to_string();
        candidate.items.push(optional);
        let (errors, _) = check_candidate(&candidate, &current, Path::new("D:/tmp"), 0.0);
        assert!(errors.is_empty(), "{errors:?}");

        let mut bigger = candidate.clone();
        let mut extra = item("extra", "extra", 5.0);
        extra.tier = "core".to_string();
        bigger.items.push(extra);
        let (errors, _) = check_candidate(&bigger, &candidate, Path::new("D:/tmp"), 0.0);
        assert!(
            errors
                .iter()
                .any(|error| error.contains("core budget exceeded")),
            "{errors:?}"
        );
    }

    #[test]
    fn space_warning_uses_the_live_reserve() {
        let current = Manifest::empty(Path::new("D:/tmp/arca"), "Test");
        let mut candidate = current.clone();
        candidate.items.push(item("big", "big", 1.0));
        let (errors, warnings) =
            check_candidate(&candidate, &current, Path::new("D:/tmp"), 1_000_000.0);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(
            warnings.iter().any(|warning| warning.contains("reserved")),
            "{warnings:?}"
        );
    }

    #[test]
    fn summary_reports_the_live_reserve() {
        let manifest = Manifest::empty(Path::new("D:/tmp/arca"), "Test");
        let value = summary(&manifest, Path::new("D:/tmp"), 1800.0);
        assert_eq!(value["reserve_gb"], json!(1800.0));
    }
}
