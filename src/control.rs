use crate::config::Config;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const CONTROL_SCHEMA: u32 = 1;

/// Configuration managed by the admin console. Lives in `state/control.json`
/// so `arca.toml` is never rewritten (comments and volumes stay intact).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Control {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub providers: Vec<Provider>,
    #[serde(default)]
    pub tasks: Tasks,
    #[serde(default)]
    pub engine: Engine,
    #[serde(default)]
    pub docs: DocsSettings,
    #[serde(default)]
    pub sources: Vec<Source>,
}

fn default_schema() -> u32 {
    CONTROL_SCHEMA
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provider {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_provider_kind")]
    pub kind: String,
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub api_key_env: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub allow_private: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_provider_kind() -> String {
    "openai".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tasks {
    #[serde(default = "default_docs_task")]
    pub docs: Task,
    #[serde(default = "default_tags_task")]
    pub tags: Task,
    #[serde(default = "default_curator_task")]
    pub curator: Task,
}

impl Default for Tasks {
    fn default() -> Self {
        Self {
            docs: default_docs_task(),
            tags: default_tags_task(),
            curator: default_curator_task(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub fallback: Vec<String>,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_docs_tokens")]
    pub max_tokens: u32,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
}

fn default_language() -> String {
    "en".to_string()
}

fn default_docs_tokens() -> u32 {
    1400
}

fn default_tags_tokens() -> u32 {
    600
}

fn default_curator_tokens() -> u32 {
    4000
}

fn default_temperature() -> f32 {
    0.25
}

fn default_docs_task() -> Task {
    Task {
        enabled: false,
        provider: "ollama".to_string(),
        model: String::new(),
        fallback: Vec::new(),
        language: default_language(),
        max_tokens: default_docs_tokens(),
        temperature: default_temperature(),
    }
}

fn default_tags_task() -> Task {
    Task {
        enabled: false,
        provider: "ollama".to_string(),
        model: String::new(),
        fallback: Vec::new(),
        language: default_language(),
        max_tokens: default_tags_tokens(),
        temperature: 0.15,
    }
}

fn default_curator_task() -> Task {
    Task {
        enabled: false,
        provider: "ollama".to_string(),
        model: String::new(),
        fallback: Vec::new(),
        language: default_language(),
        max_tokens: default_curator_tokens(),
        temperature: 0.2,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Engine {
    #[serde(default = "default_reserve_gb")]
    pub reserve_gb: f64,
    #[serde(default = "default_download_jobs")]
    pub download_jobs: u32,
}

fn default_reserve_gb() -> f64 {
    50.0
}

fn default_download_jobs() -> u32 {
    8
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            reserve_gb: default_reserve_gb(),
            download_jobs: default_download_jobs(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocsSettings {
    #[serde(default)]
    pub auto_generate: bool,
    #[serde(default)]
    pub auto_publish: bool,
    #[serde(default = "default_true")]
    pub include_readme: bool,
    #[serde(default = "default_readme_bytes")]
    pub max_readme_bytes: usize,
}

fn default_readme_bytes() -> usize {
    24_000
}

impl Default for DocsSettings {
    fn default() -> Self {
        Self {
            auto_generate: false,
            auto_publish: false,
            include_readme: true,
            max_readme_bytes: default_readme_bytes(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    #[serde(default = "default_source_kind")]
    pub kind: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub volume: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_source_kind() -> String {
    "local".to_string()
}

impl Control {
    pub fn path(state_dir: &Path) -> PathBuf {
        state_dir.join("control.json")
    }

    pub fn load(config: &Config) -> Result<Self> {
        let state_dir = config.state_dir();
        std::fs::create_dir_all(state_dir)
            .with_context(|| format!("cannot create {}", state_dir.display()))?;
        let path = Self::path(state_dir);
        let mut control = if path.exists() {
            let raw = std::fs::read_to_string(&path)
                .with_context(|| format!("cannot read {}", path.display()))?;
            let raw = raw.trim_start_matches('\u{feff}');
            serde_json::from_str(raw)
                .with_context(|| format!("invalid control.json: {}", path.display()))?
        } else {
            Self::defaults(config)
        };
        control.normalize_paths(config);
        if !path.exists() {
            control.save(config)?;
        }
        Ok(control)
    }

    pub fn defaults(config: &Config) -> Self {
        let root = config
            .volumes
            .first()
            .map(|v| v.root.clone())
            .unwrap_or_default();
        let mut providers = Vec::new();
        if !root.as_os_str().is_empty() {
            providers.push(Provider {
                id: "ollama".to_string(),
                name: "Local Ollama".to_string(),
                kind: "openai".to_string(),
                base_url: "http://127.0.0.1:11434/v1".to_string(),
                api_key: String::new(),
                api_key_env: String::new(),
                models: Vec::new(),
                allow_private: true,
                enabled: true,
            });
        }
        Self {
            schema: CONTROL_SCHEMA,
            providers,
            tasks: Tasks::default(),
            engine: Engine {
                reserve_gb: default_reserve_gb(),
                download_jobs: default_download_jobs(),
            },
            docs: DocsSettings::default(),
            sources: Vec::new(),
        }
    }

    pub fn save(&self, config: &Config) -> Result<()> {
        let state_dir = config.state_dir();
        std::fs::create_dir_all(state_dir)
            .with_context(|| format!("cannot create {}", state_dir.display()))?;
        let data = serde_json::to_vec_pretty(self).context("serializing control.json")?;
        write_atomic(&Self::path(state_dir), &data)
    }

    /// Provider paths and task normalization.
    pub fn normalize_paths(&mut self, _config: &Config) {
        for provider in &mut self.providers {
            provider.base_url = provider.base_url.trim().trim_end_matches('/').to_string();
            provider.id = provider.id.trim().to_string();
            if provider.name.trim().is_empty() {
                provider.name = provider.id.clone();
            }
            provider.models = provider
                .models
                .iter()
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .collect();
            provider.models.dedup();
        }
        for task in [
            &mut self.tasks.docs,
            &mut self.tasks.tags,
            &mut self.tasks.curator,
        ] {
            task.provider = task.provider.trim().to_string();
            task.model = task.model.trim().to_string();
            task.language = task.language.trim().to_string();
            if task.language.is_empty() {
                task.language = default_language();
            }
            task.fallback = task
                .fallback
                .iter()
                .map(|f| f.trim().to_string())
                .filter(|f| !f.is_empty())
                .collect();
        }
        self.docs.max_readme_bytes = self.docs.max_readme_bytes.clamp(2_000, 200_000);
        for task in [
            &mut self.tasks.docs,
            &mut self.tasks.tags,
            &mut self.tasks.curator,
        ] {
            task.max_tokens = task.max_tokens.clamp(64, 32_000);
            task.temperature = task.temperature.clamp(0.0, 2.0);
        }
    }

    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let mut ids = HashSet::new();
        for provider in &self.providers {
            if provider.id.is_empty() {
                errors.push("provider without id".to_string());
            } else if !provider
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            {
                errors.push(format!(
                    "provider {}: id allows only lowercase letters, digits, - and _",
                    provider.id
                ));
            }
            if !ids.insert(provider.id.clone()) {
                errors.push(format!("duplicate provider: {}", provider.id));
            }
            if !(provider.base_url.starts_with("http://")
                || provider.base_url.starts_with("https://"))
            {
                errors.push(format!(
                    "provider {}: base_url must start with http:// or https://",
                    provider.id
                ));
            }
            if provider.enabled && provider.base_url.is_empty() {
                errors.push(format!("provider {}: missing base_url", provider.id));
            }
        }
        for (name, task) in [
            ("docs", &self.tasks.docs),
            ("tags", &self.tasks.tags),
            ("curator", &self.tasks.curator),
        ] {
            if !task.enabled {
                continue;
            }
            if task.provider.is_empty() {
                errors.push(format!("task {name}: missing provider"));
            } else if !ids.contains(&task.provider) {
                errors.push(format!("task {name}: unknown provider {}", task.provider));
            }
            for fallback in &task.fallback {
                if !ids.contains(fallback) {
                    errors.push(format!("task {name}: unknown fallback {fallback}"));
                }
            }
            if task.model.is_empty() {
                let provider_has_models = self
                    .provider(&task.provider)
                    .map(|p| !p.models.is_empty())
                    .unwrap_or(false);
                if !provider_has_models {
                    errors.push(format!("task {name}: missing model"));
                }
            }
        }
        errors
    }

    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|p| p.id == id)
    }

    pub fn task(&self, name: &str) -> Option<&Task> {
        match name {
            "docs" => Some(&self.tasks.docs),
            "tags" => Some(&self.tasks.tags),
            "curator" => Some(&self.tasks.curator),
            _ => None,
        }
    }

    /// Value for the browser: keys never leave the server.
    pub fn masked(&self) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or_else(|_| json!({}));
        if let Some(providers) = value.get_mut("providers").and_then(|p| p.as_array_mut()) {
            for (index, provider) in providers.iter_mut().enumerate() {
                let has_key = self
                    .providers
                    .get(index)
                    .map(|p| !p.api_key.trim().is_empty())
                    .unwrap_or(false);
                let has_env = self
                    .providers
                    .get(index)
                    .map(|p| !p.api_key_env.trim().is_empty())
                    .unwrap_or(false);
                provider["api_key"] = json!(if has_key { "***" } else { "" });
                provider["api_key_set"] = json!(has_key);
                provider["api_key_env_set"] = json!(has_env);
            }
        }
        value
    }

    /// Restores masked keys by comparing against the previous version.
    pub fn merge_secrets(&mut self, previous: &Control) {
        for provider in &mut self.providers {
            if provider.api_key == "***" {
                provider.api_key = previous
                    .provider(&provider.id)
                    .map(|p| p.api_key.clone())
                    .unwrap_or_default();
            }
        }
    }

    pub fn key_for(&self, provider: &Provider) -> Option<String> {
        if !provider.api_key.trim().is_empty() {
            return Some(provider.api_key.trim().to_string());
        }
        if !provider.api_key_env.trim().is_empty() {
            if let Ok(value) = std::env::var(provider.api_key_env.trim()) {
                if !value.trim().is_empty() {
                    return Some(value);
                }
            }
        }
        None
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data).with_context(|| format!("cannot write {}", tmp.display()))?;
    if path.exists() {
        std::fs::remove_file(path).with_context(|| format!("cannot replace {}", path.display()))?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("cannot rename {}", path.display()))?;
    Ok(())
}
