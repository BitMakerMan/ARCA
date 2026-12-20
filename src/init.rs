use crate::archive::Manifest;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct InitOptions {
    pub config_path: PathBuf,
    pub data_dir: Option<PathBuf>,
    pub name: String,
    pub force: bool,
}

#[derive(Debug, Clone)]
pub struct InitResult {
    pub config_path: PathBuf,
    pub data_dir: PathBuf,
    pub manifest_path: PathBuf,
    pub created_config: bool,
    pub created_manifest: bool,
}

/// Create an empty Arca instance: configuration, volume and manifest without items.
/// Never overwrites an existing manifest; `force` only applies to the TOML.
pub fn init(options: &InitOptions) -> Result<InitResult> {
    let config_path = absolute(&options.config_path);
    let base = config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let data_dir = options
        .data_dir
        .as_ref()
        .map(|path| absolute(path))
        .unwrap_or_else(|| default_data_dir(&base));
    if data_dir.exists() && !data_dir.is_dir() {
        bail!("{} exists but is not a directory", data_dir.display());
    }
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("cannot create {}", data_dir.display()))?;
    let created_manifest = ensure_archive_layout(&data_dir, &options.name)?;

    let created_config = if config_path.exists() && !options.force {
        false
    } else {
        if config_path.exists() {
            let backup = config_path.with_extension("toml.bak");
            std::fs::copy(&config_path, &backup)
                .with_context(|| format!("backup of {}", config_path.display()))?;
        }
        if let Some(parent) = config_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        std::fs::write(&config_path, config_toml(&data_dir))
            .with_context(|| format!("cannot write {}", config_path.display()))?;
        true
    };

    let manifest_path = Manifest::path(&data_dir);

    Ok(InitResult {
        config_path,
        data_dir,
        manifest_path,
        created_config,
        created_manifest,
    })
}

/// Create the directory layout every volume needs. Returns true when the
/// manifest was created; an existing manifest is never overwritten.
pub fn ensure_archive_layout(root: &Path, name: &str) -> Result<bool> {
    std::fs::create_dir_all(root).with_context(|| format!("cannot create {}", root.display()))?;
    for dir in [
        "00_meta/locks",
        "00_meta/checksums",
        "00_meta/selections",
        "00_meta/logs",
    ] {
        std::fs::create_dir_all(root.join(dir))
            .with_context(|| format!("cannot create {}", root.join(dir).display()))?;
    }
    let manifest_path = Manifest::path(root);
    if manifest_path.exists() {
        return Ok(false);
    }
    let mut manifest = Manifest::empty(root, name);
    manifest.save(root)?;
    Ok(true)
}

fn config_toml(data_dir: &Path) -> String {
    let root = toml::Value::String(data_dir.display().to_string()).to_string();
    format!(
        r#"# Arca - configuration generated on first start.
# This file describes the server and volumes; the configuration managed
# by the admin console lives in state/control.json.

[server]
bind = "127.0.0.1:8080"
token = ""
refresh_secs = 30
cache = "arca-index.json"

[admin]
# Empty = admin console accessible only from localhost.
token = ""
state_dir = "state"

[engine]
# Native engine: Hugging Face endpoint and optional token.
hf_endpoint = "https://huggingface.co"
hf_token = ""
hf_token_env = "HF_TOKEN"
download_jobs = 8
reserve_gb = 50.0

[[volumes]]
id = "archivio"
root = {root}
"#
    )
}

/// Portable layout: `arca.exe`, `config\arca.toml`, `archivio\`. If the
/// configuration is in a `config` subfolder, the archive sits next to it;
/// otherwise next to the configuration file.
fn default_data_dir(config_parent: &Path) -> PathBuf {
    let parent = config_parent
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| name.eq_ignore_ascii_case("config"))
        .and_then(|_| config_parent.parent())
        .unwrap_or(config_parent);
    parent.join("archivio")
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_layout_puts_archive_beside_config_folder() {
        let base = std::env::temp_dir().join(format!("arca-layout-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let result = init(&InitOptions {
            config_path: base.join("config").join("arca.toml"),
            data_dir: None,
            name: "Portable".to_string(),
            force: false,
        })
        .unwrap();
        assert_eq!(result.data_dir, base.join("archivio"));
        assert!(result.manifest_path.exists());
    }

    #[test]
    fn creates_empty_instance_and_does_not_overwrite_manifest() {
        let base = std::env::temp_dir().join(format!("arca-init-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let config = base.join("arca.toml");
        let result = init(&InitOptions {
            config_path: config.clone(),
            data_dir: Some(base.join("dati")),
            name: "Test".to_string(),
            force: false,
        })
        .unwrap();
        assert!(result.created_config);
        assert!(result.created_manifest);
        assert!(config.exists());
        let manifest = Manifest::load(&result.data_dir).unwrap();
        assert_eq!(manifest.items.len(), 0);
        let again = init(&InitOptions {
            config_path: config,
            data_dir: Some(base.join("dati")),
            name: "Other".to_string(),
            force: false,
        })
        .unwrap();
        assert!(!again.created_config);
        assert!(!again.created_manifest);
        let manifest = Manifest::load(&again.data_dir).unwrap();
        assert_eq!(manifest.archive.name, "Test");
    }
}
