//! Admin-editable `[sharing]` configuration block.
//!
//! The admin UI edits the raw TOML block instead of a generated form so that
//! comments and the order of the operator's file survive. Only the `sharing`
//! table is replaced; every other section is written back untouched by
//! `toml_edit`. Before replacing the file the complete candidate is validated
//! through `Config::load` on a temporary file in the same directory, so
//! relative paths resolve exactly as they will at startup.

use crate::config::Config;
use crate::control::write_atomic;
use anyhow::{bail, Context, Result};
use chrono::Local;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

const DEFAULT_BLOCK: &str = r#"# Sharing is opt-in: nothing is announced or transferred until an item is
# enabled and a session is started.
[sharing]
enabled = false
mode = "lan"
protocol = "tcp+utp"
encryption = "prefer"
listen = "0.0.0.0:6881"
peers = []
max_sessions = 4
max_connections = 64
upload_slots = 8

# Discovery and reachability keep their defaults when omitted. See
# docs/SHARING.md before enabling the DNS seed or port mapping.
"#;

#[derive(Debug, Clone, Serialize)]
pub struct SharingSettings {
    /// Absolute path of the configuration file.
    pub path: String,
    /// SHA-256 of the complete file at the time it was read.
    pub sha256: String,
    /// Raw `[sharing]` block, including its sub-tables and comments.
    pub toml: String,
    /// Configuration changes are applied by restarting the process.
    pub restart_required: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SharingSettingsSaved {
    pub path: String,
    pub sha256: String,
    pub toml: String,
    pub backup: String,
}

/// Raised when the configuration on disk no longer matches the base hash the
/// UI edited. The caller turns this into HTTP 409 and asks for a reload.
#[derive(Debug)]
pub struct SettingsConflict;

impl fmt::Display for SettingsConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the configuration changed on disk: reload the sharing settings and retry")
    }
}

impl std::error::Error for SettingsConflict {}

pub fn load(path: &Path) -> Result<SharingSettings> {
    let raw = read(path)?;
    Ok(SharingSettings {
        path: path.display().to_string(),
        sha256: sha256(raw.as_bytes()),
        toml: extract(&raw)?,
        restart_required: true,
    })
}

pub fn save(path: &Path, block: &str, base_sha256: &str) -> Result<SharingSettingsSaved> {
    let raw = read(path)?;
    let actual = sha256(raw.as_bytes());
    if base_sha256.trim() != actual {
        return Err(SettingsConflict.into());
    }
    let candidate = replace(&raw, block)?;
    validate(path, &candidate)?;

    let backup = backup_path(path);
    let permissions = std::fs::metadata(path)
        .ok()
        .map(|metadata| metadata.permissions());
    std::fs::write(&backup, raw.as_bytes())
        .with_context(|| format!("cannot write configuration backup {}", backup.display()))?;
    if let Some(permissions) = permissions {
        std::fs::set_permissions(&backup, permissions).with_context(|| {
            format!(
                "cannot preserve permissions for configuration backup {}",
                backup.display()
            )
        })?;
    }
    write_atomic(path, candidate.as_bytes())?;

    // Confirm the bytes on disk before reporting success. If the replace was
    // interrupted, put the previous file back and fail loudly.
    let written = read(path)?;
    if written != candidate {
        let _ = std::fs::copy(&backup, path);
        bail!(
            "configuration write did not round-trip: previous file restored from {}",
            backup.display()
        );
    }

    Ok(SharingSettingsSaved {
        path: path.display().to_string(),
        sha256: sha256(written.as_bytes()),
        toml: extract(&written)?,
        backup: backup.display().to_string(),
    })
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path)
        .with_context(|| format!("cannot read configuration {}", path.display()))
}

fn extract(raw: &str) -> Result<String> {
    let doc: DocumentMut = raw.parse().with_context(|| "invalid TOML configuration")?;
    let Some(item) = doc.get("sharing") else {
        return Ok(DEFAULT_BLOCK.to_string());
    };
    let mut block = DocumentMut::new();
    block.as_table_mut().insert("sharing", item.clone());
    let mut text = block.to_string();
    let trimmed = text.trim_start_matches(['\n', '\r']);
    if trimmed.len() != text.len() {
        text = trimmed.to_string();
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn replace(raw: &str, block: &str) -> Result<String> {
    let mut doc: DocumentMut = raw.parse().with_context(|| "invalid TOML configuration")?;
    let block_doc: DocumentMut = block.parse().with_context(|| "invalid [sharing] TOML")?;
    let root = block_doc.as_table();
    if root.is_empty() {
        doc.as_table_mut().remove("sharing");
        return Ok(doc.to_string());
    }
    if root.len() != 1 || !root.contains_key("sharing") {
        bail!("the editor must contain only the [sharing] table and its sub-tables");
    }
    let item = root
        .get("sharing")
        .expect("sharing key was checked")
        .clone();
    doc.as_table_mut().insert("sharing", item);
    Ok(doc.to_string())
}

fn validate(path: &Path, candidate: &str) -> Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("arca.toml");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{name}.validate-{}-{stamp}", std::process::id()));
    std::fs::write(&tmp, candidate)
        .with_context(|| format!("cannot write validation file {}", tmp.display()))?;
    let result = Config::load(&tmp);
    let _ = std::fs::remove_file(&tmp);
    result
        .map(|_| ())
        .with_context(|| "the edited [sharing] block is not valid")?;
    Ok(())
}

fn backup_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("arca.toml");
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f");
    let mut candidate = path.with_file_name(format!("{name}.bak-{stamp}"));
    let mut counter = 1;
    while candidate.exists() {
        candidate = path.with_file_name(format!("{name}.bak-{stamp}-{counter}"));
        counter += 1;
    }
    candidate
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
token = "keep-me"

[[volumes]]
id = "main"
root = "data"
"#;

    fn temp_config(name: &str, body: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "arca-sharing-settings-{}-{name}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("arca.toml");
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn extract_returns_only_the_sharing_block_with_comments() {
        let path = temp_config(
            "extract",
            &format!(
                "{BASE}\n# keep this\n[sharing]\nenabled = false\nmode = \"lan\"\n\n[sharing.discovery.pex]\nenabled = false\n"
            ),
        );
        let settings = load(&path).unwrap();
        assert!(settings.toml.starts_with("# keep this\n[sharing]"));
        assert!(!settings.toml.contains("[server]"));
        assert!(settings.toml.contains("[sharing.discovery.pex]"));
        assert_eq!(settings.toml.matches("[sharing]").count(), 1);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn missing_block_returns_a_usable_default() {
        let path = temp_config("missing", BASE);
        let settings = load(&path).unwrap();
        assert!(settings.toml.contains("[sharing]"));
        assert!(settings.toml.contains("enabled = false"));
        let saved = save(&path, &settings.toml, &settings.sha256).unwrap();
        let reloaded = load(&path).unwrap();
        assert_eq!(saved.sha256, reloaded.sha256);
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("token = \"keep-me\""));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn replacing_sharing_keeps_other_sections_and_comments() {
        let path = temp_config(
            "replace",
            &format!(
                "{BASE}\n# old sharing\n[sharing]\nenabled = false\n\n[sharing.discovery.dns_seed]\nenabled = false\n"
            ),
        );
        let settings = load(&path).unwrap();
        let block = "# new sharing\n[sharing]\nenabled = false\nmode = \"wide\"\n";
        let saved = save(&path, block, &settings.sha256).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("# Arca test configuration"));
        assert!(raw.contains("token = \"keep-me\""));
        assert!(raw.contains("# new sharing"));
        assert!(!raw.contains("# old sharing"));
        assert!(!saved.backup.is_empty());
        assert!(Path::new(&saved.backup).exists());
        let reloaded = load(&path).unwrap();
        assert!(reloaded.toml.contains("mode = \"wide\""));
        assert!(!reloaded.toml.contains("dns_seed"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn rejects_foreign_tables_and_invalid_values_without_writing() {
        let path = temp_config("invalid", &format!("{BASE}\n[sharing]\nenabled = false\n"));
        let settings = load(&path).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();

        assert!(save(
            &path,
            &format!("{BASE}\n[sharing]\nenabled = true\n"),
            &settings.sha256
        )
        .is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        assert!(save(
            &path,
            "[sharing]\nenabled = true\nmode = \"bogus\"\n",
            &settings.sha256
        )
        .is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn save_preserves_config_and_backup_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let path = temp_config(
            "permissions",
            &format!("{BASE}\n[sharing]\nenabled = false\n"),
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let settings = load(&path).unwrap();
        let saved = save(
            &path,
            "[sharing]\nenabled = false\nmode = \"lan\"\n",
            &settings.sha256,
        )
        .unwrap();
        let mode =
            |candidate: &Path| std::fs::metadata(candidate).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o640);
        assert_eq!(mode(Path::new(&saved.backup)), 0o640);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn stale_base_hash_is_a_conflict() {
        let path = temp_config("conflict", &format!("{BASE}\n[sharing]\nenabled = false\n"));
        let err = save(&path, "[sharing]\nenabled = true\n", "deadbeef").unwrap_err();
        assert!(err.downcast_ref::<SettingsConflict>().is_some());
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("enabled = false"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn empty_block_removes_the_table_and_falls_back_to_defaults() {
        let path = temp_config(
            "remove",
            &format!("{BASE}\n[sharing]\nenabled = false\nmode = \"wide\"\n"),
        );
        let settings = load(&path).unwrap();
        save(&path, "", &settings.sha256).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("[sharing]"));
        let cfg = Config::load(&path).unwrap();
        assert!(!cfg.sharing.enabled);
        assert_eq!(cfg.sharing.mode, "lan");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn enabled_sharing_still_requires_a_seed_host() {
        let path = temp_config("seed", &format!("{BASE}\n[sharing]\nenabled = false\n"));
        let settings = load(&path).unwrap();
        let err = save(
            &path,
            "[sharing]\nenabled = true\nmode = \"lan\"\n",
            &settings.sha256,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("dns_seed.host"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
