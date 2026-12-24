//! Manual update check against the published GitHub release.
//!
//! Arca never downloads, replaces or runs an update. The admin console asks for
//! the latest published release, caches the answer for a day, and links to the
//! release page and to the asset for the current platform. The install stays a
//! deliberate operator action.

use crate::config::Config;
use crate::control::write_atomic;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration as StdDuration;

const RELEASES_API: &str = "https://api.github.com/repos/arca-localhub/ARCA/releases/latest";
const RELEASES_LATEST: &str = "https://github.com/arca-localhub/ARCA/releases/latest";
const RELEASE_PAGE_PREFIX: &str = "https://github.com/arca-localhub/ARCA/releases/";
const RELEASE_DOWNLOAD_PREFIX: &str = "https://github.com/arca-localhub/ARCA/releases/download/";
const CACHE_SCHEMA: u32 = 1;
const CACHE_TTL_HOURS: i64 = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedRelease {
    schema: u32,
    checked_at: DateTime<Utc>,
    #[serde(default)]
    etag: Option<String>,
    version: String,
    #[serde(default)]
    name: String,
    html_url: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<CachedAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedAsset {
    name: String,
    url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    html_url: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

enum Fetch {
    Release(CachedRelease),
    NotModified,
}

/// Return the cached release, refreshing it when it is older than a day or when
/// the admin explicitly asks. A failure returns the last good cache with an
/// `error` and `stale` flag instead of hiding the known release.
pub async fn status(config: &Config, force: bool) -> Value {
    let path = cache_path(config);
    let cached = read_cache(&path);
    if !force {
        if let Some(cached) = cached.as_ref().filter(|cached| cache_is_fresh(cached)) {
            return view(Some(cached), None, false);
        }
    }

    // One check at a time: concurrent admin tabs reuse the same result.
    let _guard = update_lock().lock().await;
    let cached = read_cache(&path);
    if !force {
        if let Some(cached) = cached.as_ref().filter(|cached| cache_is_fresh(cached)) {
            return view(Some(cached), None, false);
        }
    }

    let etag = cached.as_ref().and_then(|cached| cached.etag.clone());
    match fetch_release(etag.as_deref()).await {
        Ok(Fetch::Release(release)) => {
            if let Err(err) = save_cache(&path, &release) {
                tracing::warn!(error = %err, "cannot save the update cache");
            }
            view(Some(&release), None, false)
        }
        Ok(Fetch::NotModified) => {
            let Some(mut release) = cached else {
                return view(
                    None,
                    Some("GitHub returned not-modified without a cached release".to_string()),
                    false,
                );
            };
            release.checked_at = Utc::now();
            if let Err(err) = save_cache(&path, &release) {
                tracing::warn!(error = %err, "cannot save the update cache");
            }
            view(Some(&release), None, false)
        }
        Err(err) => {
            let message = format!("{err:#}");
            tracing::warn!(error = %message, "update check failed");
            match cached {
                Some(cached) => view(Some(&cached), Some(message), true),
                None => view(None, Some(message), false),
            }
        }
    }
}

fn cache_path(config: &Config) -> PathBuf {
    config.state_dir().join("update.json")
}

fn read_cache(path: &Path) -> Option<CachedRelease> {
    let raw = std::fs::read(path).ok()?;
    let cached: CachedRelease = serde_json::from_slice(&raw).ok()?;
    if cached.schema != CACHE_SCHEMA
        || Version::parse(&cached.version).is_err()
        || !cache_urls_are_trusted(&cached)
    {
        return None;
    }
    Some(cached)
}

fn cache_urls_are_trusted(cached: &CachedRelease) -> bool {
    cached.html_url.starts_with(RELEASE_PAGE_PREFIX)
        && cached
            .assets
            .iter()
            .all(|asset| asset.url.starts_with(RELEASE_DOWNLOAD_PREFIX))
}

fn save_cache(path: &Path, release: &CachedRelease) -> Result<()> {
    let data = serde_json::to_vec_pretty(release).context("serialize the update cache")?;
    write_atomic(path, &data)
}

fn cache_is_fresh(cached: &CachedRelease) -> bool {
    let age = Utc::now().signed_duration_since(cached.checked_at);
    age >= Duration::zero() && age < Duration::hours(CACHE_TTL_HOURS)
}

async fn fetch_release(etag: Option<&str>) -> Result<Fetch> {
    let mut request = http_client()?
        .get(RELEASES_API)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(etag) = etag {
        request = request.header(reqwest::header::IF_NONE_MATCH, etag);
    }
    let response = request.send().await.context("request the GitHub release")?;
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(Fetch::NotModified);
    }
    if !response.status().is_success() {
        bail!("GitHub releases returned HTTP {}", response.status());
    }
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let release: GithubRelease = response.json().await.context("decode the GitHub release")?;
    Ok(Fetch::Release(normalize_release(release, etag)?))
}

fn http_client() -> Result<&'static reqwest::Client> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::Client::builder()
        .connect_timeout(StdDuration::from_secs(4))
        .timeout(StdDuration::from_secs(8))
        .user_agent(format!("arcad/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("build the update HTTP client")?;
    let _ = CLIENT.set(client);
    CLIENT.get().context("update HTTP client")
}

fn update_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn normalize_release(release: GithubRelease, etag: Option<String>) -> Result<CachedRelease> {
    let version = normalize_version(&release.tag_name)?;
    if !release.html_url.starts_with(RELEASE_PAGE_PREFIX) {
        bail!("GitHub returned an unexpected release URL");
    }
    let assets = release
        .assets
        .into_iter()
        .filter(|asset| {
            !asset.name.trim().is_empty()
                && asset
                    .browser_download_url
                    .starts_with(RELEASE_DOWNLOAD_PREFIX)
        })
        .map(|asset| CachedAsset {
            name: asset.name,
            url: asset.browser_download_url,
            size: asset.size,
        })
        .collect();
    Ok(CachedRelease {
        schema: CACHE_SCHEMA,
        checked_at: Utc::now(),
        etag,
        version,
        name: release.name.unwrap_or_default(),
        html_url: release.html_url,
        published_at: release.published_at,
        assets,
    })
}

fn normalize_version(tag: &str) -> Result<String> {
    let raw = tag.trim();
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    let version = Version::parse(raw).with_context(|| format!("invalid release tag {tag}"))?;
    Ok(version.to_string())
}

fn view(cached: Option<&CachedRelease>, error: Option<String>, stale: bool) -> Value {
    let current = env!("CARGO_PKG_VERSION");
    let current_version = Version::parse(current).ok();
    let latest = cached.map(|cached| cached.version.clone());
    let latest_version = latest
        .as_deref()
        .and_then(|value| Version::parse(value).ok());
    let available = matches!(
        (current_version, latest_version),
        (Some(current), Some(latest)) if latest > current
    );
    let release_url = cached
        .map(|cached| cached.html_url.clone())
        .unwrap_or_else(|| RELEASES_LATEST.to_string());
    json!({
        "current": current,
        "latest": latest,
        "available": available,
        "release_url": release_url,
        "release_name": cached.map(|cached| cached.name.clone()).filter(|name| !name.trim().is_empty()),
        "published_at": cached.and_then(|cached| cached.published_at.clone()),
        "checked_at": cached.map(|cached| cached.checked_at.to_rfc3339()),
        "stale": stale,
        "error": error,
        "platform": platform_label(),
        "asset": cached.and_then(selected_asset),
        "installer": cached.and_then(installer_asset),
        "sums_url": cached.and_then(sums_asset),
    })
}

fn platform_label() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn expected_asset_name(version: &str, os: &str, arch: &str) -> Option<String> {
    match (os, arch) {
        ("windows", "x86_64") => Some(format!("arcad-{version}-x86_64-pc-windows-msvc.zip")),
        ("linux", "x86_64") => Some(format!("arcad-{version}-x86_64-unknown-linux-gnu.tar.gz")),
        ("linux", "aarch64") => Some(format!("arcad-{version}-aarch64-unknown-linux-gnu.tar.gz")),
        _ => None,
    }
}

fn selected_asset(cached: &CachedRelease) -> Option<Value> {
    selected_asset_for(cached, std::env::consts::OS, std::env::consts::ARCH)
}

fn selected_asset_for(cached: &CachedRelease, os: &str, arch: &str) -> Option<Value> {
    let name = expected_asset_name(&cached.version, os, arch)?;
    asset_view(cached, &name)
}

fn installer_asset(cached: &CachedRelease) -> Option<Value> {
    installer_asset_for(cached, std::env::consts::OS)
}

fn installer_asset_for(cached: &CachedRelease, os: &str) -> Option<Value> {
    if os != "linux" {
        return None;
    }
    asset_view(cached, &format!("arca-install-{}.tar.gz", cached.version))
}

fn asset_view(cached: &CachedRelease, name: &str) -> Option<Value> {
    let asset = cached.assets.iter().find(|asset| asset.name == name)?;
    let sidecar = format!("{name}.sha256");
    let sha256_url = cached
        .assets
        .iter()
        .find(|asset| asset.name == sidecar)
        .map(|asset| asset.url.clone());
    Some(json!({
        "name": asset.name,
        "url": asset.url,
        "size": asset.size,
        "sha256_url": sha256_url,
    }))
}

fn sums_asset(cached: &CachedRelease) -> Option<String> {
    cached
        .assets
        .iter()
        .find(|asset| asset.name == "SHA256SUMS")
        .map(|asset| asset.url.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "arca-update-test-{}-{id}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn asset(name: &str, size: u64) -> CachedAsset {
        CachedAsset {
            name: name.to_string(),
            url: format!("{RELEASE_DOWNLOAD_PREFIX}v0.7.0/{name}"),
            size,
        }
    }

    fn release(version: &str, assets: Vec<CachedAsset>) -> CachedRelease {
        CachedRelease {
            schema: CACHE_SCHEMA,
            checked_at: Utc::now(),
            etag: Some("\"abc\"".to_string()),
            version: version.to_string(),
            name: format!("Arca v{version}"),
            html_url: format!("https://github.com/arca-localhub/ARCA/releases/tag/v{version}"),
            published_at: Some("2026-12-24T00:00:00Z".to_string()),
            assets,
        }
    }

    #[test]
    fn normalizes_tags_and_rejects_invalid_versions() {
        assert_eq!(normalize_version("v0.7.0").unwrap(), "0.7.0");
        assert_eq!(normalize_version("0.7.0").unwrap(), "0.7.0");
        assert!(normalize_version("release-0.7").is_err());
        assert!(normalize_version("").is_err());
    }

    #[test]
    fn maps_supported_platform_assets() {
        assert_eq!(
            expected_asset_name("0.7.0", "windows", "x86_64").unwrap(),
            "arcad-0.7.0-x86_64-pc-windows-msvc.zip"
        );
        assert_eq!(
            expected_asset_name("0.7.0", "linux", "x86_64").unwrap(),
            "arcad-0.7.0-x86_64-unknown-linux-gnu.tar.gz"
        );
        assert_eq!(
            expected_asset_name("0.7.0", "linux", "aarch64").unwrap(),
            "arcad-0.7.0-aarch64-unknown-linux-gnu.tar.gz"
        );
        assert!(expected_asset_name("0.7.0", "macos", "aarch64").is_none());
    }

    #[test]
    fn selects_the_asset_sidecar_and_checksum_manifest() {
        let cached = release(
            "0.7.0",
            vec![
                asset("arcad-0.7.0-x86_64-pc-windows-msvc.zip", 42),
                asset("arcad-0.7.0-x86_64-pc-windows-msvc.zip.sha256", 64),
                asset("SHA256SUMS", 100),
            ],
        );
        let selected = selected_asset_for(&cached, "windows", "x86_64").expect("windows asset");
        assert_eq!(selected["name"], "arcad-0.7.0-x86_64-pc-windows-msvc.zip");
        assert_eq!(selected["size"], 42);
        assert!(selected["sha256_url"]
            .as_str()
            .unwrap()
            .ends_with(".zip.sha256"));
        assert!(sums_asset(&cached).unwrap().ends_with("/SHA256SUMS"));
        assert!(installer_asset_for(&cached, "windows").is_none());
        assert!(installer_asset_for(&cached, "linux").is_none());
    }

    #[test]
    fn selects_the_linux_installer_but_not_on_windows() {
        let cached = release("0.7.0", vec![asset("arca-install-0.7.0.tar.gz", 5)]);
        let installer = installer_asset_for(&cached, "linux").expect("linux installer");
        assert_eq!(installer["name"], "arca-install-0.7.0.tar.gz");
        assert!(installer_asset_for(&cached, "windows").is_none());
    }

    #[test]
    fn cache_round_trips_and_expires_after_a_day() {
        let dir = temp_dir("cache");
        let path = dir.join("update.json");
        let cached = release("0.7.0", vec![]);
        save_cache(&path, &cached).unwrap();
        let loaded = read_cache(&path).expect("cache");
        assert_eq!(loaded.version, "0.7.0");
        assert!(cache_is_fresh(&loaded));

        let mut old = cached;
        old.checked_at = Utc::now() - Duration::hours(25);
        save_cache(&path, &old).unwrap();
        assert!(!cache_is_fresh(&read_cache(&path).unwrap()));

        let mut tampered = release(
            "0.7.0",
            vec![asset("arcad-0.7.0-x86_64-pc-windows-msvc.zip", 42)],
        );
        tampered.assets[0].url = "https://example.invalid/payload.zip".to_string();
        save_cache(&path, &tampered).unwrap();
        assert!(read_cache(&path).is_none());

        let mut tampered = release("0.7.0", vec![]);
        tampered.html_url = "https://example.invalid/releases/tag/v0.7.0".to_string();
        save_cache(&path, &tampered).unwrap();
        assert!(read_cache(&path).is_none());

        let mut previous_owner = release("0.7.0", vec![]);
        previous_owner.html_url =
            "https://github.com/BitMakerMan/ARCA/releases/tag/v0.7.0".to_string();
        save_cache(&path, &previous_owner).unwrap();
        assert!(read_cache(&path).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_untrusted_release_and_asset_urls() {
        let release = GithubRelease {
            tag_name: "v0.7.0".to_string(),
            name: None,
            html_url: "https://example.invalid/releases/tag/v0.7.0".to_string(),
            published_at: None,
            assets: vec![],
        };
        assert!(normalize_release(release, None).is_err());

        let release = GithubRelease {
            tag_name: "v0.7.0".to_string(),
            name: Some("Arca".to_string()),
            html_url: "https://github.com/arca-localhub/ARCA/releases/tag/v0.7.0".to_string(),
            published_at: None,
            assets: vec![GithubAsset {
                name: "arcad-0.7.0-x86_64-pc-windows-msvc.zip".to_string(),
                browser_download_url: "https://example.invalid/payload.zip".to_string(),
                size: 1,
            }],
        };
        let normalized = normalize_release(release, None).unwrap();
        assert!(normalized.assets.is_empty());
    }

    #[test]
    fn accepts_the_project_release_and_assets() {
        assert_eq!(
            RELEASES_API,
            "https://api.github.com/repos/arca-localhub/ARCA/releases/latest"
        );
        assert_eq!(
            RELEASES_LATEST,
            "https://github.com/arca-localhub/ARCA/releases/latest"
        );

        let release = GithubRelease {
            tag_name: "v0.7.1".to_string(),
            name: Some("Arca v0.7.1".to_string()),
            html_url: "https://github.com/arca-localhub/ARCA/releases/tag/v0.7.1".to_string(),
            published_at: None,
            assets: vec![GithubAsset {
                name: "arcad-0.7.1-x86_64-pc-windows-msvc.zip".to_string(),
                browser_download_url: "https://github.com/arca-localhub/ARCA/releases/download/v0.7.1/arcad-0.7.1-x86_64-pc-windows-msvc.zip".to_string(),
                size: 42,
            }],
        };
        let normalized = normalize_release(release, None).expect("project release");
        assert_eq!(normalized.version, "0.7.1");
        assert_eq!(
            normalized.html_url,
            "https://github.com/arca-localhub/ARCA/releases/tag/v0.7.1"
        );
        assert_eq!(normalized.assets.len(), 1);
        assert_eq!(
            normalized.assets[0].url,
            "https://github.com/arca-localhub/ARCA/releases/download/v0.7.1/arcad-0.7.1-x86_64-pc-windows-msvc.zip"
        );
        assert!(cache_urls_are_trusted(&normalized));
    }

    #[test]
    fn rejects_releases_and_assets_from_other_owners() {
        for owner in ["BitMakerMan", "someone-else", "arca-localhub-fake"] {
            let release = GithubRelease {
                tag_name: "v0.7.1".to_string(),
                name: None,
                html_url: format!("https://github.com/{owner}/ARCA/releases/tag/v0.7.1"),
                published_at: None,
                assets: vec![],
            };
            assert!(
                normalize_release(release, None).is_err(),
                "release from {owner} must be rejected"
            );
        }

        let lookalike = GithubRelease {
            tag_name: "v0.7.1".to_string(),
            name: None,
            html_url: "https://github.com/arca-localhub/ARCA-fork/releases/tag/v0.7.1".to_string(),
            published_at: None,
            assets: vec![],
        };
        assert!(normalize_release(lookalike, None).is_err());

        let mixed_assets = GithubRelease {
            tag_name: "v0.7.1".to_string(),
            name: None,
            html_url: "https://github.com/arca-localhub/ARCA/releases/tag/v0.7.1".to_string(),
            published_at: None,
            assets: vec![
                GithubAsset {
                    name: "old-owner.zip".to_string(),
                    browser_download_url: "https://github.com/BitMakerMan/ARCA/releases/download/v0.7.1/old-owner.zip".to_string(),
                    size: 1,
                },
                GithubAsset {
                    name: "other-owner.zip".to_string(),
                    browser_download_url: "https://github.com/someone-else/ARCA/releases/download/v0.7.1/other-owner.zip".to_string(),
                    size: 1,
                },
            ],
        };
        let normalized = normalize_release(mixed_assets, None).unwrap();
        assert!(normalized.assets.is_empty());

        let mut cached = release("0.7.1", vec![asset("payload.zip", 1)]);
        assert!(cache_urls_are_trusted(&cached));
        cached.html_url = "https://github.com/BitMakerMan/ARCA/releases/tag/v0.7.1".to_string();
        assert!(!cache_urls_are_trusted(&cached));
        cached.html_url = "https://github.com/arca-localhub/ARCA/releases/tag/v0.7.1".to_string();
        cached.assets[0].url =
            "https://github.com/someone-else/ARCA/releases/download/v0.7.1/payload.zip".to_string();
        assert!(!cache_urls_are_trusted(&cached));
    }

    #[test]
    fn reports_a_newer_release_but_not_the_same_one() {
        let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let newer_version = format!("{}.{}.{}", current.major, current.minor, current.patch + 1);
        let newer = release(&newer_version, vec![]);
        let value = view(Some(&newer), None, false);
        assert_eq!(value["current"], env!("CARGO_PKG_VERSION"));
        assert_eq!(value["latest"], newer_version);
        assert_eq!(value["available"], true);
        assert_eq!(value["stale"], false);
        assert!(value["checked_at"].as_str().is_some());

        let same = release(env!("CARGO_PKG_VERSION"), vec![]);
        assert_eq!(view(Some(&same), None, false)["available"], false);
    }

    #[test]
    fn keeps_the_release_url_when_no_cache_exists() {
        let value = view(None, Some("offline".to_string()), false);
        assert_eq!(value["available"], false);
        assert_eq!(value["release_url"], RELEASES_LATEST);
        assert_eq!(value["error"], "offline");
        assert!(value["latest"].is_null());
    }
}
