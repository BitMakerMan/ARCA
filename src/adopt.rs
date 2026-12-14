use crate::archive::{safe_id, Lock, Manifest};
use crate::config::Config;
use crate::control::write_atomic;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AdoptOptions {
    pub config_path: PathBuf,
    pub id: String,
    pub root: PathBuf,
    pub writable: bool,
}

#[derive(Debug, Clone)]
pub struct AdoptResult {
    pub config_path: PathBuf,
    pub id: String,
    pub root: PathBuf,
    pub items: usize,
    pub locks: usize,
    pub lock_bytes: u64,
    pub read_only: bool,
    pub created_config: bool,
    pub backup: Option<PathBuf>,
}

/// Adopts an existing Arca archive without copying, moving or rewriting
/// anything inside it. If the configuration does not exist, it creates a new
/// one with only the adopted volume; otherwise it adds a `[[volumes]]` block.
pub fn adopt(options: &AdoptOptions) -> Result<AdoptResult> {
    let id = options.id.trim();
    if id.is_empty() {
        bail!("missing volume id");
    }
    if !safe_id(id) {
        bail!("invalid volume id: use only letters, numbers, dot, hyphen and underscore");
    }
    let root = absolute(&options.root);
    if !root.is_dir() {
        bail!("folder not accessible: {}", root.display());
    }
    let manifest_path = Manifest::path(&root);
    if !manifest_path.is_file() {
        bail!(
            "{} does not contain manifest.json: not an adoptable Arca archive (use scan to propose an import)",
            root.display()
        );
    }
    let manifest = Manifest::load(&root)?;
    let errors = manifest.validate();
    if !errors.is_empty() {
        bail!("invalid manifest: {}", errors.join("; "));
    }
    let locks = Lock::load_all(&root)?;
    let lock_bytes = locks.values().map(Lock::source_bytes).sum();
    let read_only = !options.writable;
    let config_path = absolute(&options.config_path);
    let created_config = !config_path.exists();

    let (new_text, backup, config_path) = if created_config {
        (fresh_config(id, &root, read_only), None, config_path)
    } else {
        let text = std::fs::read_to_string(&config_path)
            .with_context(|| format!("cannot read {}", config_path.display()))?;
        let existing = Config::load(&config_path)?;
        for volume in &existing.volumes {
            if volume.id == id {
                bail!("volume {id} already configured");
            }
            if same_path(&volume.root, &root) {
                bail!(
                    "folder {} is already used by volume {}",
                    root.display(),
                    volume.id
                );
            }
        }
        let mut new_text = text;
        if !new_text.ends_with('\n') {
            new_text.push('\n');
        }
        new_text.push_str(&volume_block(id, &root, read_only));
        let _: Config = toml::from_str(&new_text).with_context(|| {
            format!(
                "the new configuration is not valid TOML: {}",
                config_path.display()
            )
        })?;
        let backup = backup_config(&config_path)?;
        (new_text, Some(backup), config_path)
    };

    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    write_atomic(&config_path, new_text.as_bytes())?;

    Ok(AdoptResult {
        config_path,
        id: id.to_string(),
        root,
        items: manifest.items.len(),
        locks: locks.len(),
        lock_bytes,
        read_only,
        created_config,
        backup,
    })
}

fn fresh_config(id: &str, root: &Path, read_only: bool) -> String {
    format!(
        r#"# Arca - configuration created by adopting an existing archive.
# The adopted volume is not modified: Arca indexes and serves it.

[server]
bind = "127.0.0.1:8080"
token = ""
refresh_secs = 30
cache = "arca-index.json"

[admin]
token = ""
state_dir = "state"

[engine]
hf_endpoint = "https://huggingface.co"
hf_token = ""
hf_token_env = "HF_TOKEN"
download_jobs = 8
reserve_gb = 50.0

{}
"#,
        volume_block(id, root, read_only).trim_start()
    )
}

fn volume_block(id: &str, root: &Path, read_only: bool) -> String {
    format!(
        "\n# Volume adopted on {} ({}).\n[[volumes]]\nid = {}\nroot = {}\nread_only = {}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M"),
        if read_only { "read-only" } else { "writable" },
        toml_string(id),
        toml_string(&root.display().to_string()),
        read_only
    )
}

fn toml_string(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

fn backup_config(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("arca.toml");
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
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

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = std::fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = std::fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("arca-adopt-{name}-{}-{stamp}", std::process::id()))
    }

    fn demo_archive(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let mut manifest = Manifest::empty(dir, "Legacy");
        manifest.save(dir).unwrap();
    }

    #[test]
    fn creates_read_only_instance_for_existing_archive() {
        let base = unique_dir("new");
        let source = base.join("legacy");
        demo_archive(&source);
        let config = base.join("config").join("arca.toml");
        let result = adopt(&AdoptOptions {
            config_path: config.clone(),
            id: "legacy".to_string(),
            root: source.clone(),
            writable: false,
        })
        .unwrap();
        assert!(result.created_config);
        assert!(result.read_only);
        assert_eq!(result.items, 0);
        let loaded = Config::load(&config).unwrap();
        assert_eq!(loaded.volumes.len(), 1);
        assert_eq!(loaded.volumes[0].id, "legacy");
        assert!(loaded.volumes[0].read_only);
        assert_eq!(
            std::fs::canonicalize(&loaded.volumes[0].root).unwrap(),
            std::fs::canonicalize(&source).unwrap()
        );
        let manifest = Manifest::load(&source).unwrap();
        assert_eq!(manifest.archive.name, "Legacy");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn appends_volume_and_rejects_duplicates() {
        let base = unique_dir("append");
        let source = base.join("legacy");
        demo_archive(&source);
        let config = base.join("arca.toml");
        crate::init::init(&crate::init::InitOptions {
            config_path: config.clone(),
            data_dir: Some(base.join("archivio")),
            name: "Nuova".to_string(),
            force: false,
        })
        .unwrap();
        let result = adopt(&AdoptOptions {
            config_path: config.clone(),
            id: "legacy".to_string(),
            root: source.clone(),
            writable: false,
        })
        .unwrap();
        assert!(!result.created_config);
        assert!(result.backup.is_some());
        let loaded = Config::load(&config).unwrap();
        assert_eq!(loaded.volumes.len(), 2);
        assert!(loaded.volume("legacy").unwrap().read_only);
        assert!(adopt(&AdoptOptions {
            config_path: config.clone(),
            id: "legacy".to_string(),
            root: source.clone(),
            writable: true,
        })
        .is_err());
        assert!(adopt(&AdoptOptions {
            config_path: config,
            id: "other".to_string(),
            root: source,
            writable: false,
        })
        .is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rejects_folder_without_manifest() {
        let base = unique_dir("missing");
        std::fs::create_dir_all(&base).unwrap();
        let source = base.join("not-arca");
        std::fs::create_dir_all(&source).unwrap();
        let result = adopt(&AdoptOptions {
            config_path: base.join("arca.toml"),
            id: "bad".to_string(),
            root: source,
            writable: false,
        });
        assert!(result.is_err());
        assert!(!base.join("arca.toml").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
