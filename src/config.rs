use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub admin: AdminConfig,
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub volumes: Vec<VolumeConfig>,
}

/// Built-in engine settings: endpoint, token and parallelism.
/// The admin console configuration lives in `state/control.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct EngineConfig {
    #[serde(default = "default_hf_endpoint")]
    pub hf_endpoint: String,
    #[serde(default)]
    pub hf_token: String,
    #[serde(default = "default_hf_token_env")]
    pub hf_token_env: String,
    #[serde(default = "default_download_jobs")]
    pub download_jobs: u32,
    #[serde(default = "default_reserve_gb")]
    pub reserve_gb: f64,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            hf_endpoint: default_hf_endpoint(),
            hf_token: String::new(),
            hf_token_env: default_hf_token_env(),
            download_jobs: default_download_jobs(),
            reserve_gb: default_reserve_gb(),
        }
    }
}

fn default_hf_endpoint() -> String {
    "https://huggingface.co".to_string()
}

fn default_hf_token_env() -> String {
    "HF_TOKEN".to_string()
}

fn default_download_jobs() -> u32 {
    8
}

fn default_reserve_gb() -> f64 {
    50.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default)]
    pub token: String,
    #[serde(default = "default_refresh_secs")]
    pub refresh_secs: u64,
    #[serde(default = "default_cache")]
    pub cache: PathBuf,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: default_bind(),
            token: String::new(),
            refresh_secs: default_refresh_secs(),
            cache: default_cache(),
        }
    }
}

/// Admin console. Separate from the runner token: clients that download must
/// not be able to change configuration, start jobs or approve proposals.
#[derive(Debug, Clone, Deserialize)]
pub struct AdminConfig {
    #[serde(default)]
    pub token: String,
    #[serde(default = "default_state_dir")]
    pub state_dir: PathBuf,
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self {
            token: String::new(),
            state_dir: default_state_dir(),
        }
    }
}

fn default_bind() -> String {
    "127.0.0.1:8080".to_string()
}

fn default_refresh_secs() -> u64 {
    30
}

fn default_cache() -> PathBuf {
    PathBuf::from("arca-index.json")
}

fn default_state_dir() -> PathBuf {
    PathBuf::from("state")
}

#[derive(Debug, Clone, Deserialize)]
pub struct VolumeConfig {
    pub id: String,
    pub root: PathBuf,
    /// An adopted volume starts read-only: Arca indexes and serves it,
    /// but does not download, apply manifests or write locks until it is
    /// explicitly enabled in the configuration.
    #[serde(default)]
    pub read_only: bool,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read configuration {}", path.display()))?;
        let mut cfg: Config = toml::from_str(&raw)
            .with_context(|| format!("invalid TOML configuration: {}", path.display()))?;

        let base = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.to_path_buf())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        for volume in &mut cfg.volumes {
            if volume.root.is_relative() {
                volume.root = base.join(&volume.root);
            }
        }
        if cfg.server.cache.is_relative() {
            cfg.server.cache = base.join(&cfg.server.cache);
        }
        if cfg.admin.state_dir.is_relative() {
            cfg.admin.state_dir = base.join(&cfg.admin.state_dir);
        }

        if cfg.server.token.trim().is_empty() {
            if let Ok(token) = std::env::var("ARCA_TOKEN") {
                if !token.trim().is_empty() {
                    cfg.server.token = token;
                }
            }
        }
        if cfg.admin.token.trim().is_empty() {
            if let Ok(token) = std::env::var("ARCA_ADMIN_TOKEN") {
                if !token.trim().is_empty() {
                    cfg.admin.token = token;
                }
            }
        }

        cfg.engine.hf_endpoint = cfg
            .engine
            .hf_endpoint
            .trim()
            .trim_end_matches('/')
            .to_string();
        if cfg.engine.hf_endpoint.is_empty()
            || !(cfg.engine.hf_endpoint.starts_with("http://")
                || cfg.engine.hf_endpoint.starts_with("https://"))
        {
            anyhow::bail!("engine.hf_endpoint must start with http:// or https://");
        }
        cfg.engine.download_jobs = cfg.engine.download_jobs.clamp(1, 32);
        if cfg.engine.reserve_gb < 0.0 {
            anyhow::bail!("engine.reserve_gb cannot be negative");
        }
        if cfg.engine.hf_token.trim().is_empty() {
            if let Ok(token) = std::env::var(&cfg.engine.hf_token_env) {
                if !token.trim().is_empty() {
                    cfg.engine.hf_token = token;
                }
            }
        }
        if cfg.engine.hf_token.trim().is_empty() {
            if let Ok(token) = std::env::var("HUGGING_FACE_HUB_TOKEN") {
                if !token.trim().is_empty() {
                    cfg.engine.hf_token = token;
                }
            }
        }

        if cfg.volumes.is_empty() {
            anyhow::bail!("no volumes configured: add at least one [[volumes]] block");
        }

        let mut ids = HashSet::new();
        for volume in &cfg.volumes {
            if volume.id.trim().is_empty() {
                anyhow::bail!("volume without id: every [[volumes]] entry must have an id");
            }
            if volume.root.as_os_str().is_empty() {
                anyhow::bail!("volume {} has no root", volume.id);
            }
            if !ids.insert(volume.id.clone()) {
                anyhow::bail!("duplicate volume id: {}", volume.id);
            }
        }

        Ok(cfg)
    }

    pub fn volume(&self, id: &str) -> Option<&VolumeConfig> {
        self.volumes.iter().find(|v| v.id == id)
    }

    pub fn state_dir(&self) -> &Path {
        &self.admin.state_dir
    }

    pub fn hf_token(&self) -> Option<String> {
        let value = self.engine.hf_token.trim();
        if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        }
    }

    /// True if admin can work: dedicated token or local listen address.
    pub fn admin_enabled(&self) -> bool {
        !self.admin.token.trim().is_empty() || self.server.bind_is_loopback()
    }

    pub fn admin_token(&self) -> &str {
        self.admin.token.trim()
    }
}

impl ServerConfig {
    pub fn bind_is_loopback(&self) -> bool {
        let bind = self.bind.trim().to_ascii_lowercase();
        bind.starts_with("127.")
            || bind.starts_with("localhost")
            || bind.starts_with("[::1]")
            || bind.starts_with("::1")
    }
}
