use crate::control::{ModelInfo, Provider};
use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub user: String,
    pub max_tokens: u32,
    pub temperature: f32,
}

fn normalize_base(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with("/v1") {
        base.to_string()
    } else {
        format!("{base}/v1")
    }
}

pub fn endpoint(base_url: &str, path: &str) -> String {
    format!("{}{}", normalize_base(base_url), path)
}

const DEFAULT_TIMEOUT_SECS: u64 = 180;

fn client_with_timeout(timeout_secs: u64) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .connect_timeout(Duration::from_secs(12))
        .user_agent(format!("Arca/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("failed to create LLM HTTP client")
}

#[derive(Debug, Clone)]
pub struct ModelCatalog {
    pub models: Vec<ModelInfo>,
    pub source: String,
    pub fetched_at: String,
    pub warnings: Vec<String>,
}

fn discovery_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .connect_timeout(Duration::from_secs(8))
        .user_agent(format!("Arca/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("failed to create model discovery client")
}

fn native_base(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    base.strip_suffix("/v1")
        .unwrap_or(base)
        .trim_end_matches('/')
        .to_string()
}

fn should_probe_ollama(provider: &Provider) -> bool {
    let base = provider.base_url.to_lowercase();
    provider.kind.eq_ignore_ascii_case("ollama")
        || provider.id.to_lowercase().contains("ollama")
        || base.contains("localhost")
        || base.contains("127.0.0.1")
        || base.contains("0.0.0.0")
        || base.contains("://192.168.")
        || base.contains("://10.")
        || base.contains("://172.")
}

/// Discover models and normalized capabilities. OpenAI-compatible `/models`
/// works for most providers; on local/Ollama hosts we also read the native
/// `/api/tags` and `/api/show` endpoints, which expose capabilities and model
/// details that `/v1/models` usually omits.
pub async fn discover_models(provider: &Provider, key: Option<&str>) -> Result<ModelCatalog> {
    let openai = fetch_openai_models(provider, key);
    let ollama = async {
        if should_probe_ollama(provider) {
            Some(fetch_ollama_catalog(provider, key).await)
        } else {
            None
        }
    };
    let (openai, ollama) = tokio::join!(openai, ollama);

    let mut models: Vec<ModelInfo> = Vec::new();
    let mut sources: Vec<&str> = Vec::new();
    let mut warnings = Vec::new();

    if let Some(Ok((native, native_warnings))) = &ollama {
        if !native.is_empty() {
            models = native.clone();
            sources.push("ollama");
        }
        warnings.extend(native_warnings.iter().cloned());
    }
    if let Ok(open_models) = &openai {
        if !open_models.is_empty() {
            if models.is_empty() {
                models = open_models.clone();
            } else {
                for model in open_models {
                    if !models.iter().any(|known| known.id == model.id) {
                        models.push(model.clone());
                    }
                }
            }
            sources.push("openai");
        }
    }

    if models.is_empty() {
        let mut errors = Vec::new();
        if let Err(err) = &openai {
            errors.push(format!("OpenAI /models: {err:#}"));
        }
        match &ollama {
            Some(Err(err)) => errors.push(format!("Ollama /api/tags: {err:#}")),
            Some(Ok((native, _))) if native.is_empty() => {
                errors.push("Ollama /api/tags returned no models".to_string());
            }
            _ => {}
        }
        if errors.is_empty() {
            errors.push("the provider returned an empty model list".to_string());
        }
        return Err(anyhow!(errors.join("; ")));
    }

    models.sort_by_key(|a| a.id.to_lowercase());
    models.dedup_by(|a, b| a.id == b.id);
    let source = if sources.is_empty() {
        "unknown".to_string()
    } else {
        sources.join("+")
    };
    Ok(ModelCatalog {
        models,
        source,
        fetched_at: chrono::Utc::now().to_rfc3339(),
        warnings,
    })
}

async fn fetch_openai_models(provider: &Provider, key: Option<&str>) -> Result<Vec<ModelInfo>> {
    let url = endpoint(&provider.base_url, "/models");
    let mut request = discovery_client()?.get(&url);
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request
        .send()
        .await
        .with_context(|| format!("connection to {url} failed"))?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(anyhow!(
            "provider {}: HTTP {} - {}",
            provider.id,
            status.as_u16(),
            truncate(&body, 500)
        ));
    }
    let value: Value = serde_json::from_str(&body)
        .with_context(|| format!("invalid /models response: {}", truncate(&body, 300)))?;
    Ok(parse_openai_models(&value))
}

fn parse_openai_models(value: &Value) -> Vec<ModelInfo> {
    let items = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| value.get("models").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();
    let mut models = Vec::new();
    for item in items {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let mut model = ModelInfo {
            id: id.to_string(),
            name: item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or(id)
                .to_string(),
            source: "openai".to_string(),
            ..ModelInfo::default()
        };
        model.context_length = first_u64(
            &item,
            &[
                "context_length",
                "context_window",
                "max_context_length",
                "max_input_tokens",
                "max_context_tokens",
            ],
        )
        .or_else(|| {
            item.pointer("/top_provider/context_length")
                .and_then(value_u64)
        })
        .or_else(|| item.pointer("/meta/n_ctx_train").and_then(value_u64));
        model.max_output = first_u64(
            &item,
            &[
                "max_output_tokens",
                "max_completion_tokens",
                "max_output",
                "max_tokens",
            ],
        )
        .or_else(|| {
            item.pointer("/top_provider/max_completion_tokens")
                .and_then(value_u64)
        });
        if let Some(architecture) = item.get("architecture") {
            model.input_modalities =
                normalize_modalities(string_list_at(architecture, "input_modalities"));
            model.output_modalities =
                normalize_modalities(string_list_at(architecture, "output_modalities"));
            if let Some(modality) = architecture.get("modality").and_then(Value::as_str) {
                apply_modality(&mut model, modality);
            }
        }
        for capability in string_list_at(&item, "capabilities") {
            add_capability(&mut model.capabilities, &capability);
        }
        for parameter in string_list_at(&item, "supported_parameters") {
            add_capability(&mut model.capabilities, &parameter);
        }
        finish_model(&mut model);
        models.push(model);
    }
    models.sort_by_key(|a| a.id.to_lowercase());
    models.dedup_by(|a, b| a.id == b.id);
    models
}

async fn fetch_ollama_catalog(
    provider: &Provider,
    key: Option<&str>,
) -> Result<(Vec<ModelInfo>, Vec<String>)> {
    let base = native_base(&provider.base_url);
    let url = format!("{base}/api/tags");
    let mut request = discovery_client()?.get(&url);
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request
        .send()
        .await
        .with_context(|| format!("connection to {url} failed"))?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(anyhow!(
            "provider {}: HTTP {} - {}",
            provider.id,
            status.as_u16(),
            truncate(&body, 500)
        ));
    }
    let value: Value = serde_json::from_str(&body).with_context(|| {
        format!(
            "invalid Ollama /api/tags response: {}",
            truncate(&body, 300)
        )
    })?;
    let mut models = parse_ollama_tags(&value);
    let mut warnings = Vec::new();
    if models.len() > 40 {
        warnings.push(format!(
            "{} models found; capabilities loaded for the first 40",
            models.len()
        ));
    }
    let detail_count = models.len().min(40);
    let mut failures = 0;
    for model in models.iter_mut().take(detail_count) {
        match fetch_ollama_show(&base, &model.id, key).await {
            Ok(Some(detail)) => apply_ollama_show(model, &detail),
            Ok(None) => {}
            Err(err) => {
                failures += 1;
                warnings.push(format!("{}: {err:#}", model.id));
                if failures >= 3 {
                    warnings.push("stopped loading capabilities after 3 errors".to_string());
                    break;
                }
            }
        }
    }
    for model in &mut models {
        finish_model(model);
    }
    models.sort_by_key(|a| a.id.to_lowercase());
    models.dedup_by(|a, b| a.id == b.id);
    Ok((models, warnings))
}

fn ollama_show_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .connect_timeout(Duration::from_secs(4))
        .user_agent(format!("Arca/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("failed to create Ollama detail client")
}

async fn fetch_ollama_show(base: &str, model: &str, key: Option<&str>) -> Result<Option<Value>> {
    let url = format!("{base}/api/show");
    let mut request = ollama_show_client()?
        .post(&url)
        .json(&json!({ "model": model }));
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request
        .send()
        .await
        .with_context(|| format!("connection to {url} failed"))?;
    let status = response.status();
    if !status.is_success() {
        return Ok(None);
    }
    let body = response.text().await.unwrap_or_default();
    match serde_json::from_str(&body) {
        Ok(value) => Ok(Some(value)),
        Err(_) => Ok(None),
    }
}

fn parse_ollama_tags(value: &Value) -> Vec<ModelInfo> {
    let items = value
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut models = Vec::new();
    for item in items {
        let Some(id) = item
            .get("name")
            .or_else(|| item.get("model"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let mut model = ModelInfo {
            id: id.to_string(),
            name: id.to_string(),
            source: "ollama".to_string(),
            size_bytes: item.get("size").and_then(value_u64),
            ..ModelInfo::default()
        };
        if let Some(details) = item.get("details") {
            apply_ollama_details(&mut model, details);
        }
        models.push(model);
    }
    models
}

fn apply_ollama_details(model: &mut ModelInfo, details: &Value) {
    if let Some(family) = details.get("family").and_then(Value::as_str) {
        if model.family.is_empty() {
            model.family = family.trim().to_string();
        }
    }
    if let Some(parameter_size) = details.get("parameter_size").and_then(Value::as_str) {
        if model.parameter_size.is_empty() {
            model.parameter_size = parameter_size.trim().to_string();
        }
    }
    if let Some(quantization) = details.get("quantization_level").and_then(Value::as_str) {
        if model.quantization.is_empty() {
            model.quantization = quantization.trim().to_string();
        }
    }
}

fn apply_ollama_show(model: &mut ModelInfo, value: &Value) {
    // Ollama reports the model's maximum in `model_info`, but the server may
    // serve it with a smaller context. Prefer the effective window so the
    // console shows what a request can actually use.
    if let Some(serving) = value
        .get("serving_context_length")
        .and_then(value_u64)
        .filter(|tokens| *tokens > 0)
    {
        model.context_length = Some(serving);
    }
    if let Some(capabilities) = value.get("capabilities").and_then(Value::as_array) {
        for capability in capabilities.iter().filter_map(Value::as_str) {
            add_capability(&mut model.capabilities, capability);
        }
    }
    if let Some(details) = value.get("details") {
        apply_ollama_details(model, details);
    }
    if let Some(info) = value.get("model_info").and_then(Value::as_object) {
        if model.context_length.is_none() {
            model.context_length = info
                .iter()
                .filter(|(key, _)| {
                    key.as_str() == "context_length" || key.ends_with(".context_length")
                })
                .find_map(|(_, value)| value_u64(value));
        }
        if model.max_output.is_none() {
            model.max_output = info
                .iter()
                .filter(|(key, _)| {
                    key.as_str() == "max_output_tokens"
                        || key.ends_with(".max_output_tokens")
                        || key.ends_with(".max_completion_tokens")
                })
                .find_map(|(_, value)| value_u64(value));
        }
    }
}

fn apply_modality_capabilities(model: &mut ModelInfo) {
    let inputs: Vec<String> = model
        .input_modalities
        .iter()
        .map(|value| value.to_lowercase())
        .collect();
    if inputs
        .iter()
        .any(|value| value == "image" || value == "images")
    {
        add_capability(&mut model.capabilities, "vision");
    }
    if inputs.iter().any(|value| value == "audio") {
        add_capability(&mut model.capabilities, "audio");
    }
    if model
        .output_modalities
        .iter()
        .any(|value| value == "embeddings" || value == "embedding")
    {
        add_capability(&mut model.capabilities, "embedding");
    }
    if model.input_modalities.is_empty() {
        if model.capabilities.iter().any(|value| value == "vision") {
            model.input_modalities = vec!["text".to_string(), "image".to_string()];
        } else if model.capabilities.iter().any(|value| value == "audio") {
            model.input_modalities = vec!["text".to_string(), "audio".to_string()];
        } else if model
            .capabilities
            .iter()
            .any(|value| value == "text" || value == "tools")
        {
            model.input_modalities = vec!["text".to_string()];
        }
    }
    if model.output_modalities.is_empty() {
        if model.capabilities.iter().any(|value| value == "embedding") {
            model.output_modalities = vec!["embeddings".to_string()];
        } else if model
            .capabilities
            .iter()
            .any(|value| value == "text" || value == "tools" || value == "reasoning")
        {
            model.output_modalities = vec!["text".to_string()];
        }
    }
    if model.output_modalities.iter().any(|value| value == "text") {
        add_capability(&mut model.capabilities, "text");
    }
}

fn apply_modality(model: &mut ModelInfo, modality: &str) {
    let Some((inputs, outputs)) = modality.split_once("->") else {
        return;
    };
    for input in inputs.split('+') {
        let input = input.trim().to_lowercase();
        if !input.is_empty() && !model.input_modalities.contains(&input) {
            model.input_modalities.push(input);
        }
    }
    for output in outputs.split('+') {
        let output = output.trim().to_lowercase();
        if !output.is_empty() && !model.output_modalities.contains(&output) {
            model.output_modalities.push(output);
        }
    }
}

fn finish_model(model: &mut ModelInfo) {
    apply_modality_capabilities(model);
    sort_capabilities(&mut model.capabilities);
    model.input_modalities = normalize_modalities(std::mem::take(&mut model.input_modalities));
    model.output_modalities = normalize_modalities(std::mem::take(&mut model.output_modalities));
}

fn normalize_modalities(values: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for value in values {
        let value = value.trim().to_lowercase();
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

fn add_capability(capabilities: &mut Vec<String>, raw: &str) {
    if let Some(capability) = normalize_capability(raw) {
        if !capabilities.iter().any(|known| known == capability) {
            capabilities.push(capability.to_string());
        }
    }
}

fn normalize_capability(raw: &str) -> Option<&'static str> {
    match raw.trim().to_lowercase().as_str() {
        "completion" | "chat" | "text" | "generate" | "generation" => Some("text"),
        "tools" | "tool" | "tool_calls" | "tool_call" | "function_calling" | "functions" => {
            Some("tools")
        }
        "vision" | "image" | "images" | "image_input" => Some("vision"),
        "reasoning" | "thinking" | "reason" => Some("reasoning"),
        "embedding" | "embeddings" | "embed" => Some("embedding"),
        "json" | "json_mode" | "structured_outputs" | "response_format" | "structured_output" => {
            Some("json")
        }
        "audio" | "audio_input" => Some("audio"),
        _ => None,
    }
}

fn sort_capabilities(capabilities: &mut Vec<String>) {
    capabilities.sort_by_key(|capability| match capability.as_str() {
        "text" => 0,
        "vision" => 1,
        "audio" => 2,
        "tools" => 3,
        "reasoning" => 4,
        "json" => 5,
        "embedding" => 6,
        _ => 7,
    });
    capabilities.dedup();
}

fn string_list_at(value: &Value, key: &str) -> Vec<String> {
    value.get(key).map(string_list).unwrap_or_default()
}

fn string_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn first_u64(value: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(value_u64))
}

fn value_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
        .or_else(|| {
            value
                .as_f64()
                .filter(|number| number.is_finite() && *number >= 0.0)
                .map(|number| number as u64)
        })
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

fn model_advertises_reasoning(provider: &Provider, model: &str) -> bool {
    provider.model_catalog.iter().any(|entry| {
        entry.id == model
            && entry
                .capabilities
                .iter()
                .any(|capability| capability.eq_ignore_ascii_case("reasoning"))
    })
}

/// Arca only asks providers for structured JSON, so visible reasoning is never
/// useful and can consume the whole `max_tokens` budget before any content is
/// emitted. Ollama ignores `think: false` on its OpenAI-compatible endpoint but
/// honours `reasoning_effort: "none"`; other compatible providers accept the
/// same field as a no-op or a reduced-effort hint.
fn chat_body(provider: &Provider, request: &ChatRequest) -> Value {
    let mut body = json!({
        "model": request.model,
        "messages": [
            { "role": "system", "content": request.system },
            { "role": "user", "content": request.user }
        ],
        "temperature": request.temperature,
        "max_tokens": request.max_tokens,
        "stream": false
    });
    if model_advertises_reasoning(provider, &request.model) {
        body["reasoning_effort"] = json!("none");
    }
    body
}

pub async fn chat(provider: &Provider, key: Option<&str>, request: &ChatRequest) -> Result<String> {
    chat_with_timeout(provider, key, request, DEFAULT_TIMEOUT_SECS).await
}

pub async fn chat_with_timeout(
    provider: &Provider,
    key: Option<&str>,
    request: &ChatRequest,
    timeout_secs: u64,
) -> Result<String> {
    let url = endpoint(&provider.base_url, "/chat/completions");
    let body = chat_body(provider, request);
    let mut http = client_with_timeout(timeout_secs)?.post(&url).json(&body);
    if let Some(key) = key {
        http = http.bearer_auth(key);
    }
    let response = http
        .send()
        .await
        .with_context(|| {
            format!(
                "connection to {url} failed or timed out after {timeout_secs}s; a cold model load can take minutes"
            )
        })?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(anyhow!(
            "provider {}: HTTP {} - {}",
            provider.id,
            status.as_u16(),
            truncate(&text, 600)
        ));
    }
    let value: Value = serde_json::from_str(&text)
        .with_context(|| format!("invalid chat response: {}", truncate(&text, 400)))?;
    if let Some(message) = value
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
    {
        return Err(anyhow!("provider {}: {}", provider.id, message));
    }
    let content = value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"));
    match content {
        Some(Value::String(text)) => Ok(text.trim().to_string()),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for part in parts {
                if let Some(text) = part.get("text").and_then(|t| t.as_str()) {
                    out.push_str(text);
                }
            }
            if out.trim().is_empty() {
                Err(anyhow!("provider {}: empty response", provider.id))
            } else {
                Ok(out.trim().to_string())
            }
        }
        _ => Err(anyhow!(
            "provider {}: response has no content: {}",
            provider.id,
            truncate(&text, 400)
        )),
    }
}

/// Extracts the first JSON object from a response that may be wrapped
/// in a Markdown block or preceded by text.
pub fn extract_json(text: &str) -> Result<Value> {
    let trimmed = text.trim();
    let cleaned = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|v| v.strip_suffix("```"))
        .unwrap_or(trimmed)
        .trim();
    if let Ok(value) = serde_json::from_str::<Value>(cleaned) {
        return Ok(value);
    }
    let start = cleaned.find('{');
    let end = cleaned.rfind('}');
    if let (Some(start), Some(end)) = (start, end) {
        if end > start {
            let candidate = &cleaned[start..=end];
            return serde_json::from_str(candidate)
                .with_context(|| format!("invalid JSON: {}", truncate(candidate, 300)));
        }
    }
    Err(anyhow!(
        "the model did not return JSON: {}",
        truncate(cleaned, 300)
    ))
}

pub fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod discovery_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_openai_capabilities_and_limits() {
        let value = json!({
            "data": [
                {
                    "id": "anthropic/claude-sonnet-4",
                    "name": "Claude Sonnet 4",
                    "context_length": 200000,
                    "top_provider": { "max_completion_tokens": 64000 },
                    "architecture": {
                        "modality": "text+image->text",
                        "input_modalities": ["text", "image"],
                        "output_modalities": ["text"]
                    },
                    "supported_parameters": ["tools", "response_format", "temperature"]
                },
                {
                    "id": "openai/text-embedding-3-small",
                    "architecture": { "output_modalities": ["embeddings"] }
                },
                { "id": "duplicate/model" },
                { "id": "duplicate/model" }
            ]
        });

        let models = parse_openai_models(&value);
        let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "anthropic/claude-sonnet-4",
                "duplicate/model",
                "openai/text-embedding-3-small"
            ]
        );

        let claude = models
            .iter()
            .find(|model| model.id == "anthropic/claude-sonnet-4")
            .unwrap();
        assert_eq!(claude.name, "Claude Sonnet 4");
        assert_eq!(claude.context_length, Some(200_000));
        assert_eq!(claude.max_output, Some(64_000));
        assert_eq!(claude.input_modalities, vec!["text", "image"]);
        assert_eq!(claude.output_modalities, vec!["text"]);
        assert_eq!(claude.capabilities, vec!["text", "vision", "tools", "json"]);
        assert_eq!(claude.source, "openai");

        let embedding = models
            .iter()
            .find(|model| model.id == "openai/text-embedding-3-small")
            .unwrap();
        assert_eq!(embedding.output_modalities, vec!["embeddings"]);
        assert_eq!(embedding.capabilities, vec!["embedding"]);
    }

    #[test]
    fn parses_ollama_tags_and_show_details() {
        let tags = json!({
            "models": [
                {
                    "name": "qwen3:8b",
                    "model": "qwen3:8b",
                    "size": 5_000_000_000u64,
                    "details": {
                        "family": "qwen3",
                        "parameter_size": "8.2B",
                        "quantization_level": "Q4_K_M"
                    }
                },
                { "name": "  " },
                { "size": 123 }
            ]
        });
        let mut models = parse_ollama_tags(&tags);
        assert_eq!(models.len(), 1);
        let model = &mut models[0];
        assert_eq!(model.id, "qwen3:8b");
        assert_eq!(model.size_bytes, Some(5_000_000_000));
        assert_eq!(model.family, "qwen3");

        let show = json!({
            "capabilities": ["completion", "tools", "thinking"],
            "details": {
                "family": "qwen3",
                "parameter_size": "8.2B",
                "quantization_level": "Q4_K_M"
            },
            "model_info": {
                "qwen3.context_length": 40960,
                "qwen3.max_output_tokens": 8192
            }
        });
        apply_ollama_show(model, &show);
        finish_model(model);
        assert_eq!(model.context_length, Some(40_960));
        assert_eq!(model.max_output, Some(8_192));
        assert_eq!(model.parameter_size, "8.2B");
        assert_eq!(model.quantization, "Q4_K_M");
        assert_eq!(model.capabilities, vec!["text", "tools", "reasoning"]);
        assert_eq!(model.input_modalities, vec!["text"]);
        assert_eq!(model.output_modalities, vec!["text"]);
    }

    #[test]
    fn ollama_show_prefers_the_serving_context() {
        let mut model = ModelInfo {
            id: "gemma4:12b".to_string(),
            ..ModelInfo::default()
        };
        let show = json!({
            "serving_context_length": 16384,
            "model_info": {
                "gemma4.context_length": 262144
            }
        });
        apply_ollama_show(&mut model, &show);
        assert_eq!(model.context_length, Some(16_384));
    }

    #[test]
    fn rejects_empty_or_malformed_lists() {
        assert!(parse_openai_models(&json!({})).is_empty());
        assert!(parse_openai_models(&json!({ "data": "nope" })).is_empty());
        assert!(parse_ollama_tags(&json!({ "models": {} })).is_empty());
        assert!(parse_ollama_tags(&json!({})).is_empty());
    }

    #[test]
    fn detects_ollama_hosts_and_native_base() {
        let lan: Provider = serde_json::from_value(json!({
            "id": "lan-runner",
            "base_url": "http://192.168.1.213:11434/v1"
        }))
        .unwrap();
        assert!(should_probe_ollama(&lan));
        assert_eq!(native_base(&lan.base_url), "http://192.168.1.213:11434");

        let remote: Provider = serde_json::from_value(json!({
            "id": "openrouter",
            "base_url": "https://openrouter.ai/api/v1"
        }))
        .unwrap();
        assert!(!should_probe_ollama(&remote));
    }

    fn chat_request(model: &str) -> ChatRequest {
        ChatRequest {
            model: model.to_string(),
            system: "system".to_string(),
            user: "user".to_string(),
            max_tokens: 1024,
            temperature: 0.2,
        }
    }

    fn provider_with_capabilities(model: &str, capabilities: &[&str]) -> Provider {
        serde_json::from_value(json!({
            "id": "runner",
            "base_url": "http://192.168.1.213:11434/v1",
            "model_catalog": [{
                "id": model,
                "capabilities": capabilities
            }]
        }))
        .unwrap()
    }

    #[test]
    fn suppresses_reasoning_for_models_that_advertise_it() {
        let provider = provider_with_capabilities("qwen3.5:9b", &["text", "Reasoning"]);
        let body = chat_body(&provider, &chat_request("qwen3.5:9b"));
        assert_eq!(body["reasoning_effort"], json!("none"));
        assert_eq!(body["stream"], json!(false));
        assert_eq!(body["messages"][0]["role"], json!("system"));
    }

    #[test]
    fn leaves_plain_models_and_unknown_models_untouched() {
        let provider = provider_with_capabilities("llama3.2:3b", &["text"]);
        let plain = chat_body(&provider, &chat_request("llama3.2:3b"));
        assert!(plain.get("reasoning_effort").is_none());

        let unknown = chat_body(&provider, &chat_request("not-installed:1b"));
        assert!(unknown.get("reasoning_effort").is_none());
    }
}
