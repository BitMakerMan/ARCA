use crate::control::Provider;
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

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .connect_timeout(Duration::from_secs(12))
        .user_agent(format!("Arca/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("failed to create LLM HTTP client")
}

pub async fn list_models(provider: &Provider, key: Option<&str>) -> Result<Vec<String>> {
    let url = endpoint(&provider.base_url, "/models");
    let mut request = client()?.get(&url);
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
    let mut models = Vec::new();
    if let Some(data) = value.get("data").and_then(|v| v.as_array()) {
        for item in data {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                models.push(id.to_string());
            }
        }
    }
    if let Some(data) = value.get("models").and_then(|v| v.as_array()) {
        for item in data {
            if let Some(id) = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
            {
                models.push(id.to_string());
            }
        }
    }
    models.sort();
    models.dedup();
    Ok(models)
}

pub async fn chat(provider: &Provider, key: Option<&str>, request: &ChatRequest) -> Result<String> {
    let url = endpoint(&provider.base_url, "/chat/completions");
    let body = json!({
        "model": request.model,
        "messages": [
            { "role": "system", "content": request.system },
            { "role": "user", "content": request.user }
        ],
        "temperature": request.temperature,
        "max_tokens": request.max_tokens,
        "stream": false
    });
    let mut http = client()?.post(&url).json(&body);
    if let Some(key) = key {
        http = http.bearer_auth(key);
    }
    let response = http
        .send()
        .await
        .with_context(|| format!("connection to {url} failed"))?;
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
