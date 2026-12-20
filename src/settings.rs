//! Admin-editable startup settings.
//!
//! The admin console owns the operator-facing settings, but the listener
//! address, the access tokens and the cache paths are read by `arcad` before
//! the console exists. This module edits those keys in `arca.toml` with the
//! same guarantees as the volume editor: a base-hash guard, a timestamped
//! backup, full validation through `Config::load`, and an atomic replace.
//!
//! Secrets are write-only. The views expose only `*_set` and `*_source`
//! fields; the raw configuration shown in Advanced is redacted.

use crate::config::Config;
use crate::control::{write_atomic, Control};
use anyhow::{bail, Context, Result};
use chrono::Local;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table};

/// Raised when the caller saved from a stale copy of `arca.toml`.
#[derive(Debug)]
pub struct SettingsConflict;

impl std::fmt::Display for SettingsConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the configuration changed on disk: reload the settings and retry"
        )
    }
}

impl std::error::Error for SettingsConflict {}

#[derive(Debug, Clone)]
pub struct Saved {
    pub sha256: String,
    pub backup: String,
}

pub fn access(config_path: &Path, config: &Config) -> Result<Value> {
    let raw = read(config_path)?;
    let doc = parse(&raw)?;
    let raw_bind = string_value(&doc, "server", "bind");
    let raw_runner = string_value(&doc, "server", "token");
    let raw_admin = string_value(&doc, "admin", "token");
    let runner = configured_or_env(raw_runner.as_deref(), "ARCA_TOKEN");
    let admin = configured_or_env(raw_admin.as_deref(), "ARCA_ADMIN_TOKEN");
    Ok(json!({
        "bind": config.server.bind,
        "bind_source": if raw_bind.is_some() { "configuration" } else { "default" },
        "runner_token_set": !runner.is_empty(),
        "runner_token_source": token_source(raw_runner.as_deref(), "ARCA_TOKEN", &runner),
        "admin_token_set": !admin.is_empty(),
        "admin_token_source": admin_source(raw_admin.as_deref(), config),
        "admin_local_only": config.admin.token.trim().is_empty() && config.server.bind_is_loopback(),
        "admin_enabled": config.admin_enabled(),
        "config_path": config_path.display().to_string(),
        "sha256": sha256(raw.as_bytes()),
    }))
}

pub fn save_access(config_path: &Path, body: &Value) -> Result<Saved> {
    let raw = read(config_path)?;
    check_base(&raw, body)?;
    let mut doc = parse(&raw)?;
    let mut changed = false;

    let bind = body
        .get("bind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let runner_token = body
        .get("runner_token")
        .and_then(Value::as_str)
        .map(str::trim);
    let admin_token = body
        .get("admin_token")
        .and_then(Value::as_str)
        .map(str::trim);
    let clear_runner = body
        .get("clear_runner_token")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let clear_admin = body
        .get("clear_admin_token")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if clear_runner
        && runner_token
            .map(|value| !value.is_empty() && value != "***")
            .unwrap_or(false)
    {
        bail!("remove the saved runner token or enter a new one, not both");
    }
    if clear_admin
        && admin_token
            .map(|value| !value.is_empty() && value != "***")
            .unwrap_or(false)
    {
        bail!("remove the saved admin token or enter a new one, not both");
    }

    if let Some(bind) = bind {
        let parsed: SocketAddr = bind
            .parse()
            .with_context(|| format!("bind must be an IP:port address (got {bind:?})"))?;
        let next_admin = if clear_admin {
            String::new()
        } else {
            admin_token
                .filter(|value| !value.is_empty() && *value != "***")
                .map(str::to_string)
                .unwrap_or_else(|| string_value(&doc, "admin", "token").unwrap_or_default())
        };
        if !parsed.ip().is_loopback() && next_admin.trim().is_empty() && !env_admin_token() {
            bail!(
                "set an admin token before binding to {}: a non-loopback admin console must be protected",
                parsed
            );
        }
        let table = table_mut(&mut doc, "server");
        if table.get("bind").and_then(Item::as_str) != Some(bind) {
            table["bind"] = toml_edit::value(bind);
            changed = true;
        }
    }

    if clear_runner {
        set_string(&mut doc, "server", "token", "");
        changed = true;
    } else if let Some(value) = runner_token.filter(|value| !value.is_empty() && *value != "***") {
        set_string(&mut doc, "server", "token", value);
        changed = true;
    }

    if clear_admin {
        if !config_bind_is_loopback(&doc) && !env_admin_token() {
            bail!(
                "cannot remove the admin token while the console listens on a non-loopback address"
            );
        }
        set_string(&mut doc, "admin", "token", "");
        changed = true;
    } else if let Some(value) = admin_token.filter(|value| !value.is_empty() && *value != "***") {
        set_string(&mut doc, "admin", "token", value);
        changed = true;
    }

    if !changed {
        return Ok(Saved {
            sha256: sha256(raw.as_bytes()),
            backup: String::new(),
        });
    }

    let candidate = doc.to_string();
    validate_candidate(config_path, &candidate)?;
    let backup = backup_config(config_path)?;
    write_atomic(config_path, candidate.as_bytes())?;
    Ok(Saved {
        sha256: sha256(candidate.as_bytes()),
        backup: backup.display().to_string(),
    })
}

/// Read-only Hugging Face state for the Settings page. The token is reduced
/// to `token_set` and `token_source`; it is never part of this value.
pub fn hf_view(control: &Control, config: &Config, raw_config_token: bool) -> Value {
    json!({
        "endpoint": control.hf_endpoint(config),
        "endpoint_configured": !control.hf.endpoint.trim().is_empty(),
        "token_set": control.hf_token(config).is_some(),
        "token_source": control.hf_token_source(config, raw_config_token),
        "token_env": if control.hf.token_env.trim().is_empty() {
            config.engine.hf_token_env.clone()
        } else {
            control.hf.token_env.clone()
        },
        "token_env_configured": !control.hf.token_env.trim().is_empty(),
    })
}

pub fn hf_token_in_config(config_path: &Path) -> Result<bool> {
    let raw = read(config_path)?;
    let value: toml::Value = toml::from_str(&raw).context("invalid TOML configuration")?;
    Ok(value
        .get("engine")
        .and_then(toml::Value::as_table)
        .and_then(|table| table.get("hf_token"))
        .and_then(toml::Value::as_str)
        .map(|token| !token.trim().is_empty())
        .unwrap_or(false))
}

/// Check an endpoint/token pair without saving it: the token is validated
/// when the endpoint supports `whoami`, then a small public repo is read to
/// prove that downloads work.
pub async fn test_hf(endpoint: &str, token: Option<String>) -> Result<Value> {
    let client = crate::hf::HfClient::new(endpoint, token.clone())?;
    let account = if token.is_some() {
        client.whoami().await?
    } else {
        None
    };
    let repo = client.repo_meta("models", "gpt2", "main").await?;
    Ok(json!({
        "ok": true,
        "endpoint": endpoint.trim_end_matches('/'),
        "authenticated": token.is_some(),
        "token_verified": account.is_some(),
        "account": account,
        "sample_repo": "gpt2",
        "sample_revision": repo.sha,
        "gated_sample": !repo.gated.is_null() && repo.gated != Value::Bool(false),
    }))
}

pub fn advanced(config_path: &Path, config: &Config) -> Result<Value> {
    let raw = read(config_path)?;
    let doc = parse(&raw)?;
    let raw_refresh = doc
        .get("server")
        .and_then(Item::as_table)
        .and_then(|table| table.get("refresh_secs"))
        .and_then(Item::as_integer);
    let raw_cache = string_value(&doc, "server", "cache");
    Ok(json!({
        "config_path": config_path.display().to_string(),
        "config_sha256": sha256(raw.as_bytes()),
        "state_dir": config.state_dir().display().to_string(),
        "cache": config.server.cache.display().to_string(),
        "cache_source": if raw_cache.is_some() { "configuration" } else { "default" },
        "refresh_secs": config.server.refresh_secs,
        "refresh_source": if raw_refresh.is_some() { "configuration" } else { "default" },
        "raw_toml": redact(&doc),
        "backups": backups(config_path),
    }))
}

pub fn save_advanced(config_path: &Path, body: &Value) -> Result<Saved> {
    let raw = read(config_path)?;
    check_base(&raw, body)?;
    let mut doc = parse(&raw)?;
    let mut changed = false;

    if let Some(value) = body.get("refresh_secs") {
        let value = value
            .as_u64()
            .filter(|value| *value <= 86_400)
            .context("refresh_secs must be between 0 and 86400")?;
        let table = table_mut(&mut doc, "server");
        if table.get("refresh_secs").and_then(Item::as_integer) != Some(value as i64) {
            table["refresh_secs"] = toml_edit::value(value as i64);
            changed = true;
        }
    }

    if let Some(value) = body.get("cache").and_then(Value::as_str).map(str::trim) {
        if value.is_empty() {
            bail!("cache must not be empty");
        }
        let table = table_mut(&mut doc, "server");
        if table.get("cache").and_then(Item::as_str) != Some(value) {
            table["cache"] = toml_edit::value(value);
            changed = true;
        }
    }

    if !changed {
        return Ok(Saved {
            sha256: sha256(raw.as_bytes()),
            backup: String::new(),
        });
    }

    let candidate = doc.to_string();
    validate_candidate(config_path, &candidate)?;
    let backup = backup_config(config_path)?;
    write_atomic(config_path, candidate.as_bytes())?;
    Ok(Saved {
        sha256: sha256(candidate.as_bytes()),
        backup: backup.display().to_string(),
    })
}

/// Remove secret values from a configuration document for the Advanced view.
pub fn redact(doc: &DocumentMut) -> String {
    let mut doc = doc.clone();
    for (table, key) in [
        ("server", "token"),
        ("admin", "token"),
        ("engine", "hf_token"),
    ] {
        if let Some(table) = doc.get_mut(table).and_then(Item::as_table_mut) {
            if table
                .get(key)
                .and_then(Item::as_str)
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
            {
                table[key] = toml_edit::value("***");
            }
        }
    }
    doc.to_string()
}

fn configured_or_env(raw: Option<&str>, env_name: &str) -> String {
    if let Some(value) = raw.filter(|value| !value.trim().is_empty()) {
        return value.trim().to_string();
    }
    std::env::var(env_name)
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

fn token_source(raw: Option<&str>, env_name: &str, effective: &str) -> &'static str {
    if raw.map(|value| !value.trim().is_empty()).unwrap_or(false) {
        return "configuration";
    }
    if env_set(env_name) {
        return "environment";
    }
    if !effective.is_empty() {
        "configuration"
    } else {
        "none"
    }
}

fn admin_source(raw: Option<&str>, config: &Config) -> &'static str {
    if raw.map(|value| !value.trim().is_empty()).unwrap_or(false) {
        return "configuration";
    }
    if env_set("ARCA_ADMIN_TOKEN") {
        return "environment";
    }
    if config.server.bind_is_loopback() {
        "loopback"
    } else {
        "none"
    }
}

fn env_set(name: &str) -> bool {
    std::env::var(name)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

fn env_admin_token() -> bool {
    env_set("ARCA_ADMIN_TOKEN")
}

fn string_value(doc: &DocumentMut, table: &str, key: &str) -> Option<String> {
    doc.get(table)
        .and_then(Item::as_table)
        .and_then(|table| table.get(key))
        .and_then(Item::as_str)
        .map(str::to_string)
}

fn set_string(doc: &mut DocumentMut, table: &str, key: &str, value: &str) {
    table_mut(doc, table)[key] = toml_edit::value(value);
}

fn table_mut<'a>(doc: &'a mut DocumentMut, key: &str) -> &'a mut Table {
    if !doc.contains_key(key) {
        doc[key] = Item::Table(Table::new());
    }
    doc[key]
        .as_table_mut()
        .expect("configuration section must be a table")
}

fn config_bind_is_loopback(doc: &DocumentMut) -> bool {
    string_value(doc, "server", "bind")
        .and_then(|value| value.parse::<SocketAddr>().ok())
        .map(|addr| addr.ip().is_loopback())
        .unwrap_or(true)
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path)
        .with_context(|| format!("cannot read configuration {}", path.display()))
}

fn parse(raw: &str) -> Result<DocumentMut> {
    raw.parse().with_context(|| "invalid TOML configuration")
}

fn check_base(raw: &str, body: &Value) -> Result<()> {
    let Some(base) = body
        .get("base_sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        bail!("missing base_sha256: reload the settings before saving");
    };
    if base != sha256(raw.as_bytes()) {
        return Err(SettingsConflict.into());
    }
    Ok(())
}

fn validate_candidate(config_path: &Path, candidate: &str) -> Result<()> {
    let parent = config_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = config_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("arca.toml");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{name}.settings-{}-{stamp}", std::process::id()));
    std::fs::write(&tmp, candidate)
        .with_context(|| format!("cannot write validation file {}", tmp.display()))?;
    let result = Config::load(&tmp);
    let _ = std::fs::remove_file(&tmp);
    result
        .map(|_| ())
        .with_context(|| "the new settings are not valid")
}

fn backup_config(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("arca.toml");
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f");
    let mut target = path.with_file_name(format!("{name}.bak-{stamp}"));
    let mut counter = 1;
    while target.exists() {
        target = path.with_file_name(format!("{name}.bak-{stamp}-{counter}"));
        counter += 1;
    }
    std::fs::copy(path, &target)
        .with_context(|| format!("copy of {} to {}", path.display(), target.display()))?;
    Ok(target)
}

fn backups(path: &Path) -> Vec<String> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    let prefix = format!("{name}.bak-");
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) {
                Some(entry.path().display().to_string())
            } else {
                None
            }
        })
        .collect();
    found.sort();
    found.reverse();
    found.truncate(20);
    found
}

fn sha256(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    const BASE: &str = r#"# Arca test configuration
[server]
bind = "127.0.0.1:8080"
token = "runner-secret"
refresh_secs = 30
cache = "arca-index.json"

[admin]
state_dir = "state"

[engine]
hf_endpoint = "https://huggingface.co"
hf_token = "hf_secret"

[[volumes]]
id = "main"
root = "data"
"#;

    fn temp_config(name: &str, body: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("arca-settings-{}-{name}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("arca.toml");
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn access_view_reports_sources_without_values() {
        let path = temp_config("access", BASE);
        let config = Config::load(&path).unwrap();
        let view = access(&path, &config).unwrap();
        assert_eq!(view["runner_token_set"], true);
        assert_eq!(view["runner_token_source"], "configuration");
        assert_eq!(view["admin_token_set"], false);
        assert_eq!(view["admin_token_source"], "loopback");
        assert!(!view.to_string().contains("runner-secret"));
        assert!(!view.to_string().contains("hf_secret"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn save_access_preserves_comments_and_makes_a_backup() {
        let path = temp_config("save", BASE);
        let config = Config::load(&path).unwrap();
        let view = access(&path, &config).unwrap();
        let saved = save_access(
            &path,
            &json!({
                "base_sha256": view["sha256"],
                "bind": "127.0.0.1:9090",
                "runner_token": "new-runner",
            }),
        )
        .unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("# Arca test configuration"));
        assert!(raw.contains("bind = \"127.0.0.1:9090\""));
        assert!(raw.contains("token = \"new-runner\""));
        assert!(raw.contains("hf_secret"));
        assert!(Path::new(&saved.backup).exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn non_loopback_bind_requires_an_admin_token() {
        let path = temp_config("guard", BASE);
        let config = Config::load(&path).unwrap();
        let view = access(&path, &config).unwrap();
        let err = save_access(
            &path,
            &json!({
                "base_sha256": view["sha256"],
                "bind": "0.0.0.0:8080",
            }),
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("admin token"));
        let ok = save_access(
            &path,
            &json!({
                "base_sha256": view["sha256"],
                "bind": "0.0.0.0:8080",
                "admin_token": "a-long-admin-token",
            }),
        );
        assert!(ok.is_ok());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn saving_a_token_and_clearing_it_is_rejected() {
        let path = temp_config("conflict", BASE);
        let config = Config::load(&path).unwrap();
        let view = access(&path, &config).unwrap();
        let err = save_access(
            &path,
            &json!({
                "base_sha256": view["sha256"],
                "runner_token": "new-runner",
                "clear_runner_token": true,
            }),
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("not both"));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("runner-secret"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn access_view_reads_the_saved_file_not_the_startup_snapshot() {
        let path = temp_config("stale", BASE);
        let stale = Config::load(&path).unwrap();
        let view = access(&path, &stale).unwrap();
        save_access(
            &path,
            &json!({
                "base_sha256": view["sha256"],
                "clear_runner_token": true,
            }),
        )
        .unwrap();
        let after = access(&path, &stale).unwrap();
        assert_eq!(after["runner_token_set"], false);
        assert_eq!(after["runner_token_source"], "none");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn redacts_every_secret_in_the_advanced_view() {
        let path = temp_config("redact", BASE);
        let config = Config::load(&path).unwrap();
        let view = advanced(&path, &config).unwrap();
        let raw = view["raw_toml"].as_str().unwrap();
        assert!(raw.contains("token = \"***\""));
        assert!(raw.contains("hf_token = \"***\""));
        assert!(!raw.contains("runner-secret"));
        assert!(!raw.contains("hf_secret"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn save_advanced_updates_refresh_and_cache() {
        let path = temp_config("advanced", BASE);
        let config = Config::load(&path).unwrap();
        let view = advanced(&path, &config).unwrap();
        save_advanced(
            &path,
            &json!({
                "base_sha256": view["config_sha256"],
                "refresh_secs": 60,
                "cache": "cache/index.json",
            }),
        )
        .unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.server.refresh_secs, 60);
        assert!(config.server.cache.ends_with("cache/index.json"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
