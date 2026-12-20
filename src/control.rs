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
    /// Hugging Face endpoint and credentials managed by the admin console.
    /// The token is never serialized to the browser: `masked` replaces it
    /// with `***` and `merge_secrets` restores it on save.
    #[serde(default)]
    pub hf: HfSettings,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_catalog: Vec<ModelInfo>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub models_fetched_at: String,
    #[serde(default)]
    pub allow_private: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Normalized model metadata discovered from a provider. The catalog is
/// cached in `control.json` so the task picker can populate without hitting
/// the provider on every render.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub family: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parameter_size: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quantization: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_modalities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_modalities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

fn default_provider_kind() -> String {
    "openai".to_string()
}

fn default_true() -> bool {
    true
}

fn normalize_labels(values: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for value in values {
        let value = value.trim().to_lowercase();
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    }
    out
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

/// Hugging Face access configured from the admin console. Empty fields fall
/// back to `arca.toml` and then to the environment, so an operator can keep
/// a token out of `control.json` if they prefer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HfSettings {
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub token_env: String,
}

impl Control {
    /// Effective Hugging Face endpoint: console value, then the TOML value.
    pub fn hf_endpoint(&self, config: &Config) -> String {
        let value = self.hf.endpoint.trim().trim_end_matches('/');
        if value.is_empty() {
            config.engine.hf_endpoint.trim_end_matches('/').to_string()
        } else {
            value.to_string()
        }
    }

    /// Effective Hugging Face token: console value, then the startup
    /// configuration (which already applied `hf_token_env` and
    /// `HUGGING_FACE_HUB_TOKEN`), then a variable named in the console that
    /// was not part of the startup environment.
    pub fn hf_token(&self, config: &Config) -> Option<String> {
        let value = self.hf.token.trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
        if let Some(token) = config.hf_token() {
            return Some(token);
        }
        let env_name = self.hf.token_env.trim();
        if !env_name.is_empty() {
            if let Ok(token) = std::env::var(env_name) {
                let token = token.trim();
                if !token.is_empty() {
                    return Some(token.to_string());
                }
            }
        }
        if let Ok(token) = std::env::var("HUGGING_FACE_HUB_TOKEN") {
            let token = token.trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
        None
    }

    /// Where the effective token comes from, for the read-only status shown
    /// in the console. The token itself is never included. `raw_config_token`
    /// says whether `arca.toml` contains a non-empty `[engine] hf_token`; when
    /// it does not, any token present at startup came from the environment.
    pub fn hf_token_source(&self, config: &Config, raw_config_token: bool) -> &'static str {
        if !self.hf.token.trim().is_empty() {
            return "console";
        }
        if raw_config_token {
            return "configuration";
        }
        if self.hf_token(config).is_some() {
            return "environment";
        }
        "none"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocsSettings {
    #[serde(default)]
    pub auto_generate: bool,
    #[serde(default)]
    pub auto_publish: bool,
    /// Languages generated by the automatic documentation job. Manual jobs
    /// can choose a different set. Unknown values are discarded on load.
    #[serde(default = "default_doc_languages")]
    pub languages: Vec<String>,
    #[serde(default = "default_true")]
    pub include_readme: bool,
    #[serde(default = "default_readme_bytes")]
    pub max_readme_bytes: usize,
}

fn default_doc_languages() -> Vec<String> {
    vec!["en".to_string(), "it".to_string()]
}

fn default_readme_bytes() -> usize {
    24_000
}

impl Default for DocsSettings {
    fn default() -> Self {
        Self {
            auto_generate: false,
            auto_publish: false,
            languages: default_doc_languages(),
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
                model_catalog: Vec::new(),
                models_fetched_at: String::new(),
                allow_private: true,
                enabled: true,
            });
        }
        Self {
            schema: CONTROL_SCHEMA,
            providers,
            tasks: Tasks::default(),
            engine: Engine {
                reserve_gb: config.engine.reserve_gb,
                download_jobs: config.engine.download_jobs,
            },
            hf: HfSettings::default(),
            docs: DocsSettings::default(),
            sources: Vec::new(),
        }
    }

    /// Load `control.json` only when it already exists. The CLI uses this so
    /// it can share the console's engine and Hugging Face settings without
    /// creating a state directory as a side effect.
    pub fn load_optional(config: &Config) -> Result<Option<Self>> {
        let path = Self::path(config.state_dir());
        if !path.exists() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let raw = raw.trim_start_matches('\u{feff}');
        let mut control: Self = serde_json::from_str(raw)
            .with_context(|| format!("invalid control.json: {}", path.display()))?;
        control.normalize_paths(config);
        Ok(Some(control))
    }

    pub fn save(&self, config: &Config) -> Result<()> {
        let state_dir = config.state_dir();
        std::fs::create_dir_all(state_dir)
            .with_context(|| format!("cannot create {}", state_dir.display()))?;
        let data = serde_json::to_vec_pretty(self).context("serializing control.json")?;
        let path = Self::path(state_dir);
        write_atomic(&path, &data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Provider keys and the Hugging Face token live here. Keep the
            // file private even when the process umask is permissive.
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    /// Provider paths and task normalization.
    pub fn normalize_paths(&mut self, _config: &Config) {
        self.hf.endpoint = self.hf.endpoint.trim().trim_end_matches('/').to_string();
        self.hf.token = self.hf.token.trim().to_string();
        self.hf.token_env = self.hf.token_env.trim().to_string();
        for provider in &mut self.providers {
            provider.base_url = provider.base_url.trim().trim_end_matches('/').to_string();
            provider.id = provider.id.trim().to_string();
            if provider.name.trim().is_empty() {
                provider.name = provider.id.clone();
            }
            provider.models = {
                let mut seen = HashSet::new();
                provider
                    .models
                    .iter()
                    .map(|m| m.trim().to_string())
                    .filter(|m| !m.is_empty() && seen.insert(m.clone()))
                    .collect()
            };
            provider.model_catalog = provider
                .model_catalog
                .iter_mut()
                .filter_map(|model| {
                    model.id = model.id.trim().to_string();
                    if model.id.is_empty() {
                        return None;
                    }
                    model.name = model.name.trim().to_string();
                    model.family = model.family.trim().to_string();
                    model.parameter_size = model.parameter_size.trim().to_string();
                    model.quantization = model.quantization.trim().to_string();
                    model.source = model.source.trim().to_string();
                    model.capabilities = normalize_labels(&model.capabilities);
                    model.input_modalities = normalize_labels(&model.input_modalities);
                    model.output_modalities = normalize_labels(&model.output_modalities);
                    Some(model.clone())
                })
                .collect();
            provider
                .model_catalog
                .sort_by_key(|a| a.id.trim().to_lowercase());
            provider.model_catalog.dedup_by(|a, b| a.id == b.id);
            provider.model_catalog.truncate(200);
            if !provider.model_catalog.is_empty() {
                provider.models = provider
                    .model_catalog
                    .iter()
                    .map(|model| model.id.clone())
                    .collect();
            }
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
        self.docs.languages = self
            .docs
            .languages
            .iter()
            .filter_map(|lang| match lang.trim().to_ascii_lowercase().as_str() {
                "en" | "eng" | "english" => Some("en".to_string()),
                "it" | "ita" | "italian" | "italiano" => Some("it".to_string()),
                _ => None,
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        self.docs.languages.retain(|lang| seen.insert(lang.clone()));
        self.docs
            .languages
            .sort_by_key(|lang| if lang == "en" { 0 } else { 1 });
        if self.docs.languages.is_empty() {
            self.docs.languages = default_doc_languages();
        }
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
        if !self.hf.endpoint.is_empty()
            && !(self.hf.endpoint.starts_with("http://")
                || self.hf.endpoint.starts_with("https://"))
        {
            errors.push("Hugging Face endpoint must start with http:// or https://".to_string());
        }
        if !self.hf.token_env.is_empty()
            && !self
                .hf
                .token_env
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            errors
                .push("Hugging Face token variable allows only letters, digits and _".to_string());
        }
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
        if let Some(hf) = value.get_mut("hf") {
            let has_token = !self.hf.token.trim().is_empty();
            hf["token"] = json!(if has_token { "***" } else { "" });
            hf["token_set"] = json!(has_token);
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
        if self.hf.token == "***" {
            self.hf.token = previous.hf.token.clone();
        }
    }

    /// Preserve a discovered catalog when the browser saves the Engines form
    /// without sending the cache fields. A changed base URL invalidates it.
    pub fn merge_discovery(&mut self, previous: &Control) {
        for provider in &mut self.providers {
            if !provider.model_catalog.is_empty() {
                continue;
            }
            let Some(old) = previous.provider(&provider.id) else {
                continue;
            };
            if old.base_url.trim_end_matches('/') != provider.base_url.trim_end_matches('/') {
                continue;
            }
            provider.model_catalog = old.model_catalog.clone();
            provider.models_fetched_at = old.models_fetched_at.clone();
            if provider.models.is_empty() {
                provider.models = old.models.clone();
            }
        }
    }

    /// Replace the cached catalog after a successful provider discovery.
    pub fn set_model_catalog(
        &mut self,
        provider_id: &str,
        catalog: Vec<ModelInfo>,
        fetched_at: String,
    ) {
        let Some(provider) = self
            .providers
            .iter_mut()
            .find(|provider| provider.id == provider_id)
        else {
            return;
        };
        provider.models = catalog.iter().map(|model| model.id.clone()).collect();
        provider.model_catalog = catalog;
        provider.models_fetched_at = fetched_at;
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
    let permissions = std::fs::metadata(path)
        .ok()
        .map(|metadata| metadata.permissions());
    std::fs::write(&tmp, data).with_context(|| format!("cannot write {}", tmp.display()))?;
    if let Some(permissions) = permissions {
        std::fs::set_permissions(&tmp, permissions)
            .with_context(|| format!("cannot preserve permissions for {}", tmp.display()))?;
    }
    if path.exists() {
        std::fs::remove_file(path).with_context(|| format!("cannot replace {}", path.display()))?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("cannot rename {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    use serde_json::json;

    fn control(value: Value) -> Control {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn preserves_discovered_catalog_when_base_is_unchanged() {
        let previous = control(json!({
            "providers": [{
                "id": "ollama",
                "base_url": "http://192.168.1.213:11434/v1",
                "models": ["qwen3:8b"],
                "models_fetched_at": "2026-12-14T08:00:00Z",
                "model_catalog": [{
                    "id": "qwen3:8b",
                    "family": "qwen3",
                    "parameter_size": "8.2B",
                    "capabilities": ["text", "tools"]
                }]
            }]
        }));
        let mut next = control(json!({
            "providers": [{
                "id": "ollama",
                "base_url": "http://192.168.1.213:11434/v1/"
            }]
        }));

        next.merge_discovery(&previous);

        assert_eq!(next.providers[0].models, vec!["qwen3:8b"]);
        assert_eq!(next.providers[0].model_catalog.len(), 1);
        assert_eq!(
            next.providers[0].model_catalog[0].capabilities,
            vec!["text", "tools"]
        );
        assert_eq!(next.providers[0].models_fetched_at, "2026-12-14T08:00:00Z");
    }

    #[test]
    fn drops_stale_catalog_when_base_url_changes() {
        let previous = control(json!({
            "providers": [{
                "id": "ollama",
                "base_url": "http://192.168.1.213:11434/v1",
                "models": ["qwen3:8b"],
                "models_fetched_at": "2026-12-14T08:00:00Z",
                "model_catalog": [{ "id": "qwen3:8b" }]
            }]
        }));
        let mut next = control(json!({
            "providers": [{
                "id": "ollama",
                "base_url": "http://192.168.1.214:11434/v1"
            }]
        }));

        next.merge_discovery(&previous);

        assert!(next.providers[0].models.is_empty());
        assert!(next.providers[0].model_catalog.is_empty());
        assert!(next.providers[0].models_fetched_at.is_empty());
    }

    #[test]
    fn set_model_catalog_updates_models_and_timestamp() {
        let mut control = control(json!({
            "providers": [{ "id": "runner", "base_url": "http://127.0.0.1:11434/v1" }]
        }));
        let catalog = vec![
            ModelInfo {
                id: "b:latest".to_string(),
                capabilities: vec!["text".to_string()],
                ..ModelInfo::default()
            },
            ModelInfo {
                id: "a:latest".to_string(),
                ..ModelInfo::default()
            },
        ];

        control.set_model_catalog("runner", catalog, "2026-12-14T09:00:00Z".to_string());

        assert_eq!(control.providers[0].models, vec!["b:latest", "a:latest"]);
        assert_eq!(control.providers[0].model_catalog.len(), 2);
        assert_eq!(
            control.providers[0].models_fetched_at,
            "2026-12-14T09:00:00Z"
        );
        control.set_model_catalog("missing", Vec::new(), String::new());
        assert_eq!(control.providers[0].model_catalog.len(), 2);
    }

    #[test]
    fn masks_and_restores_the_hugging_face_token() {
        let previous = control(json!({
            "hf": { "endpoint": "https://huggingface.co", "token": "hf_secret" }
        }));
        let masked = previous.masked();
        assert_eq!(masked["hf"]["token"], "***");
        assert_eq!(masked["hf"]["token_set"], true);
        assert!(!masked.to_string().contains("hf_secret"));

        let mut next = control(masked);
        next.merge_secrets(&previous);
        assert_eq!(next.hf.token, "hf_secret");
    }

    #[test]
    fn rejects_an_invalid_hugging_face_endpoint() {
        let invalid = control(json!({
            "hf": { "endpoint": "huggingface.co", "token": "" }
        }));
        assert!(invalid
            .validate()
            .iter()
            .any(|error| error.contains("Hugging Face endpoint")));
        let valid = control(json!({
            "hf": { "endpoint": "https://huggingface.co", "token": "" }
        }));
        assert!(valid.validate().is_empty());
    }
}
