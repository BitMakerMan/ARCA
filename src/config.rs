use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub admin: AdminConfig,
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub sharing: SharingConfig,
    #[serde(default)]
    pub registry: RegistryConfig,
    #[serde(default)]
    pub trust: TrustConfig,
    #[serde(default)]
    pub volumes: Vec<VolumeConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TrustConfig {
    #[serde(default = "default_trust_mode")]
    pub mode: String,
    /// Relative paths resolve from the configuration directory like volumes and
    /// `state_dir`. In the default portable layout this is
    /// `<config>/trust-keys.toml`, i.e. `config/trust-keys.toml`.
    #[serde(default = "default_trust_keys_file")]
    pub keys_file: PathBuf,
    #[serde(default = "default_true")]
    pub quarantine: bool,
    #[serde(default)]
    pub require_for_sharing: bool,
    #[serde(default)]
    pub require_for_runner: bool,
    #[serde(default)]
    pub max_signature_age_secs: Option<u64>,
    #[serde(default)]
    pub require_current_revision: bool,
}

impl Default for TrustConfig {
    fn default() -> Self {
        Self {
            mode: default_trust_mode(),
            keys_file: default_trust_keys_file(),
            quarantine: true,
            require_for_sharing: false,
            require_for_runner: false,
            max_signature_age_secs: None,
            require_current_revision: false,
        }
    }
}

fn default_trust_mode() -> String {
    "local_only".to_string()
}

fn default_trust_keys_file() -> PathBuf {
    PathBuf::from("trust-keys.toml")
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct SharingConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_sharing_mode")]
    pub mode: String,
    #[serde(default = "default_sharing_protocol")]
    pub protocol: String,
    #[serde(default = "default_sharing_encryption")]
    pub encryption: String,
    #[serde(default = "default_sharing_listen")]
    pub listen: String,
    /// Extra peer endpoints for manual interoperability testing or a known
    /// peer. They are added to every opted-in swarm session.
    #[serde(default)]
    pub peers: Vec<String>,
    #[serde(default = "default_sharing_max_sessions")]
    pub max_sessions: usize,
    #[serde(default = "default_sharing_max_connections")]
    pub max_connections: usize,
    #[serde(default = "default_sharing_upload_slots")]
    pub upload_slots: usize,
    /// Global cap on concurrent peer connections across all sharing sessions
    /// and metadata fetches in this process.
    #[serde(default = "default_sharing_global_max_connections")]
    pub global_max_connections: usize,
    /// Global cap on new sharing connection attempts/accepts per second across
    /// all sessions in this process.
    #[serde(default = "default_sharing_global_connection_rate_per_sec")]
    pub global_connection_rate_per_sec: u64,
    #[serde(default)]
    pub download_rate_bytes: Option<u64>,
    #[serde(default)]
    pub upload_rate_bytes: Option<u64>,
    #[serde(default)]
    pub discovery: DiscoveryConfig,
    #[serde(default)]
    pub reachability: ReachabilityConfig,
}

impl Default for SharingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: default_sharing_mode(),
            protocol: default_sharing_protocol(),
            encryption: default_sharing_encryption(),
            listen: default_sharing_listen(),
            peers: Vec::new(),
            max_sessions: default_sharing_max_sessions(),
            max_connections: default_sharing_max_connections(),
            upload_slots: default_sharing_upload_slots(),
            global_max_connections: default_sharing_global_max_connections(),
            global_connection_rate_per_sec: default_sharing_global_connection_rate_per_sec(),
            download_rate_bytes: None,
            upload_rate_bytes: None,
            discovery: DiscoveryConfig::default(),
            reachability: ReachabilityConfig::default(),
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RegistryConfig {
    /// Content-addressed objects under `00_meta/objects`. Off by default: the
    /// release layer works without moving or linking a single file.
    #[serde(default)]
    pub blob_store: bool,
    /// Non-current releases to snapshot before an update. Zero keeps only the
    /// current release and marks an older descriptor metadata-only when its
    /// target is reused.
    #[serde(default)]
    pub keep_releases: usize,
    /// Per-artifact overrides; the global value is the fallback.
    #[serde(default)]
    pub retention: Vec<ArtifactRetentionConfig>,
    /// OCI registry used for bare Ollama references. Empty selects
    /// `https://registry.ollama.ai`; an explicit `http://` base is accepted
    /// only for a private registry or a local test instance.
    #[serde(default)]
    pub ollama_registry: String,
    /// Bearer token for private Ollama/OCI repositories.
    #[serde(default)]
    pub ollama_token: String,
    /// Environment variable read when `ollama_token` is empty.
    #[serde(default)]
    pub ollama_token_env: String,
    /// Permit loopback, link-local and private registry hosts. Off by default.
    #[serde(default)]
    pub allow_private_registry: bool,
    /// Extra registry hosts accepted for redirects and token realms.
    #[serde(default)]
    pub registry_hosts: Vec<String>,
}

impl RegistryConfig {
    pub fn ollama_registry_base(&self) -> String {
        let value = self.ollama_registry.trim();
        if value.is_empty() {
            "https://registry.ollama.ai".to_string()
        } else {
            value.trim_end_matches('/').to_string()
        }
    }

    pub fn ollama_token(&self) -> Option<String> {
        let value = self.ollama_token.trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
        let env_name = if self.ollama_token_env.trim().is_empty() {
            "OLLAMA_REGISTRY_TOKEN"
        } else {
            self.ollama_token_env.trim()
        };
        std::env::var(env_name)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }
}

impl RegistryConfig {
    pub fn keep_for(&self, artifact: &str) -> usize {
        self.retention
            .iter()
            .find(|entry| entry.artifact == artifact)
            .map(|entry| entry.keep.unwrap_or(self.keep_releases))
            .unwrap_or(self.keep_releases)
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct ArtifactRetentionConfig {
    pub artifact: String,
    #[serde(default)]
    pub keep: Option<usize>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct ReachabilityConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_reachability_protocols")]
    pub protocols: Vec<String>,
    #[serde(default = "default_reachability_ipv6")]
    pub ipv6: String,
    #[serde(default)]
    pub hole_punching: bool,
    #[serde(default = "default_reachability_lease_secs")]
    pub lease_secs: u64,
    #[serde(default = "default_reachability_renew_secs")]
    pub renew_secs: u64,
    #[serde(default = "default_reachability_refresh_secs")]
    pub refresh_secs: u64,
}

impl Default for ReachabilityConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            protocols: default_reachability_protocols(),
            ipv6: default_reachability_ipv6(),
            hole_punching: false,
            lease_secs: default_reachability_lease_secs(),
            renew_secs: default_reachability_renew_secs(),
            refresh_secs: default_reachability_refresh_secs(),
        }
    }
}

fn default_reachability_protocols() -> Vec<String> {
    vec!["upnp".to_string(), "natpmp".to_string(), "pcp".to_string()]
}

fn default_reachability_ipv6() -> String {
    "prefer".to_string()
}

fn default_reachability_lease_secs() -> u64 {
    3600
}

fn default_reachability_renew_secs() -> u64 {
    1800
}

fn default_reachability_refresh_secs() -> u64 {
    600
}

fn default_sharing_protocol() -> String {
    "tcp+utp".to_string()
}

fn default_sharing_encryption() -> String {
    "prefer".to_string()
}

fn default_sharing_listen() -> String {
    "0.0.0.0:6881".to_string()
}

fn default_sharing_max_sessions() -> usize {
    4
}

fn default_sharing_max_connections() -> usize {
    64
}

fn default_sharing_upload_slots() -> usize {
    8
}

fn default_sharing_global_max_connections() -> usize {
    128
}

fn default_sharing_global_connection_rate_per_sec() -> u64 {
    64
}

impl SharingConfig {
    /// Whether the configured sharing listener binds only a loopback address.
    /// An empty listener (disabled) is not considered loopback.
    pub fn listen_is_loopback(&self) -> bool {
        self.listen
            .trim()
            .parse::<SocketAddr>()
            .map(|addr| addr.ip().is_loopback())
            .unwrap_or(false)
    }

    /// Arca is trusted-LAN/plain-HTTP by default. Any non-loopback listener,
    /// wide sharing mode or reachability mapping requires the documented
    /// reverse-proxy/firewall exposure contract.
    pub fn requires_reverse_proxy_or_firewall(&self) -> bool {
        let non_loopback_listener = !self.listen.trim().is_empty() && !self.listen_is_loopback();
        non_loopback_listener || self.mode.eq_ignore_ascii_case("wide") || self.reachability.enabled
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiscoveryConfig {
    #[serde(default)]
    pub dns_seed: DnsSeedConfig,
    #[serde(default)]
    pub dht: DhtConfig,
    #[serde(default)]
    pub pex: PexConfig,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct DnsSeedConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_seed_record")]
    pub record: String,
    #[serde(default = "default_seed_refresh_secs")]
    pub refresh_secs: u64,
    #[serde(default = "default_max_endpoints")]
    pub max_endpoints: usize,
    #[serde(default = "default_seed_port")]
    pub default_port: u16,
}

impl Default for DnsSeedConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            server: String::new(),
            host: String::new(),
            record: default_seed_record(),
            refresh_secs: default_seed_refresh_secs(),
            max_endpoints: default_max_endpoints(),
            default_port: default_seed_port(),
        }
    }
}

pub const DHT_ANNOUNCE_INTERVAL_MIN_SECS: u64 = 60;
pub const DHT_ANNOUNCE_INTERVAL_MAX_SECS: u64 = 86_400;
pub const DHT_ANNOUNCE_INTERVAL_DEFAULT_SECS: u64 = 900;

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct DhtConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_dht_bootstrap")]
    pub bootstrap: Vec<String>,
    /// Minimum interval between DHT announces for one seed session. The
    /// discovery refresh (default 60 s) does not re-announce on every pass.
    #[serde(default = "default_dht_announce_interval_secs")]
    pub announce_interval_secs: u64,
}

impl Default for DhtConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            bootstrap: default_dht_bootstrap(),
            announce_interval_secs: default_dht_announce_interval_secs(),
        }
    }
}

impl DhtConfig {
    pub fn announce_interval(&self) -> Duration {
        Duration::from_secs(self.announce_interval_secs.clamp(
            DHT_ANNOUNCE_INTERVAL_MIN_SECS,
            DHT_ANNOUNCE_INTERVAL_MAX_SECS,
        ))
    }
}

fn default_dht_announce_interval_secs() -> u64 {
    DHT_ANNOUNCE_INTERVAL_DEFAULT_SECS
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct PexConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_max_peers")]
    pub max_peers: usize,
}

impl Default for PexConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_peers: default_max_peers(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedRecord {
    Auto,
    A,
    Aaaa,
    Txt,
}

impl SeedRecord {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "a" => Ok(Self::A),
            "aaaa" => Ok(Self::Aaaa),
            "txt" => Ok(Self::Txt),
            other => anyhow::bail!(
                "sharing.discovery.dns_seed.record must be auto, a, aaaa or txt (got {other:?})"
            ),
        }
    }
}

impl DnsSeedConfig {
    pub fn record_kind(&self) -> Result<SeedRecord> {
        SeedRecord::parse(&self.record)
    }

    pub fn resolver_addr(&self) -> Result<Option<SocketAddr>> {
        parse_resolver_addr(&self.server)
    }
}

fn parse_resolver_addr(value: &str) -> Result<Option<SocketAddr>> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if let Ok(addr) = value.parse::<SocketAddr>() {
        if addr.port() == 0 {
            anyhow::bail!("sharing.discovery.dns_seed.server port must be non-zero");
        }
        return Ok(Some(addr));
    }
    if let Ok(ip) = value.parse::<IpAddr>() {
        return Ok(Some(SocketAddr::new(ip, 53)));
    }
    if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        if let Ok(ip) = inner.parse::<IpAddr>() {
            return Ok(Some(SocketAddr::new(ip, 53)));
        }
    }
    anyhow::bail!(
        "sharing.discovery.dns_seed.server must be an IP literal with optional port \
         (e.g. 192.0.2.1, 192.0.2.1:53, [2001:db8::1], [2001:db8::1]:53); got {value:?}"
    )
}

fn default_sharing_mode() -> String {
    "lan".to_string()
}

fn default_true() -> bool {
    true
}

fn default_seed_record() -> String {
    "auto".to_string()
}

fn default_seed_refresh_secs() -> u64 {
    300
}

fn default_max_endpoints() -> usize {
    64
}

fn default_seed_port() -> u16 {
    6881
}

fn default_dht_bootstrap() -> Vec<String> {
    vec![
        "router.bittorrent.com:6881".to_string(),
        "dht.transmissionbt.com:6881".to_string(),
        "router.utorrent.com:6881".to_string(),
    ]
}

fn default_max_peers() -> usize {
    256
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
        if cfg.trust.keys_file.is_relative() {
            cfg.trust.keys_file = base.join(&cfg.trust.keys_file);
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

        cfg.validate_trust()?;
        cfg.validate_sharing()?;
        cfg.validate_launch_gate()?;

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

    fn validate_trust(&mut self) -> Result<()> {
        self.trust.mode = self.trust.mode.trim().to_ascii_lowercase();
        crate::trust::policy::TrustMode::parse(&self.trust.mode)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        if self.trust.max_signature_age_secs == Some(0) {
            self.trust.max_signature_age_secs = None;
        }
        crate::trust::policy::TrustPolicy::from_config(self)
            .map_err(|error| anyhow::anyhow!("invalid [trust] configuration: {error}"))?;
        Ok(())
    }

    /// Enforce the launch gate in both configuration validation and runtime
    /// start paths (D13/D37). The gate stays closed under the default
    /// `trust.mode = local_only`: wide mode and public DNS-seed/DHT discovery
    /// require an explicit trust-mode opt-in, while static/private peers remain
    /// available as the pilot path.
    pub fn enforce_launch_gate(&self) -> Result<()> {
        self.validate_launch_gate()
    }

    /// Runtime start-path guard. A sharing action in `wide` mode never starts
    /// without explicit `trust.mode = strict`, even if the configuration flag
    /// was constructed outside `Config::load`; public discovery remains
    /// blocked by the normal gate whenever sharing is enabled.
    pub fn enforce_runtime_launch_gate(&self) -> Result<()> {
        let trust_mode = crate::trust::policy::TrustMode::parse(self.trust.mode.trim())
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        if self.sharing.mode.trim().eq_ignore_ascii_case("wide")
            && trust_mode != crate::trust::policy::TrustMode::Strict
        {
            anyhow::bail!(
                "launch gate: sharing.mode = wide requires explicit trust.mode = strict while untrusted-peer sharing is gated"
            );
        }
        self.enforce_launch_gate()
    }

    fn validate_launch_gate(&self) -> Result<()> {
        let trust_mode = crate::trust::policy::TrustMode::parse(self.trust.mode.trim())
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let sharing_mode = self.sharing.mode.trim().to_ascii_lowercase();
        if self.sharing.enabled
            && sharing_mode == "wide"
            && trust_mode != crate::trust::policy::TrustMode::Strict
        {
            anyhow::bail!(
                "launch gate: sharing.mode = wide requires explicit trust.mode = strict while untrusted-peer sharing is gated"
            );
        }
        if self.sharing.enabled && trust_mode == crate::trust::policy::TrustMode::LocalOnly {
            if self.sharing.discovery.dns_seed.enabled {
                anyhow::bail!(
                    "launch gate: public DNS seed discovery is blocked while trust.mode = local_only; use explicit static peers or configure trust.mode = lan_trusted/strict"
                );
            }
            if self.sharing.discovery.dht.enabled {
                anyhow::bail!(
                    "launch gate: public DHT discovery is blocked while trust.mode = local_only; disable sharing.discovery.dht or configure trust.mode = lan_trusted/strict"
                );
            }
        }
        Ok(())
    }

    fn validate_sharing(&mut self) -> Result<()> {
        let sharing = &mut self.sharing;
        sharing.mode = sharing.mode.trim().to_ascii_lowercase();
        match sharing.mode.as_str() {
            "lan" | "wide" => {}
            other => anyhow::bail!("sharing.mode must be lan or wide (got {other:?})"),
        }

        let reachability = &mut sharing.reachability;
        reachability.ipv6 = reachability.ipv6.trim().to_ascii_lowercase();
        crate::sharing::reachability::Ipv6Mode::parse(&reachability.ipv6)
            .map_err(|error| anyhow::anyhow!("sharing.reachability.ipv6: {error}"))?;
        let mut protocols = Vec::new();
        let mut seen = HashSet::new();
        for value in &reachability.protocols {
            let value = value.trim().to_ascii_lowercase();
            if value.is_empty() {
                continue;
            }
            match value.as_str() {
                "upnp" | "natpmp" | "pcp" => {}
                other => anyhow::bail!(
                    "sharing.reachability.protocols must be upnp, natpmp or pcp (got {other:?})"
                ),
            }
            if seen.insert(value.clone()) {
                protocols.push(value);
            }
        }
        if protocols.is_empty() {
            anyhow::bail!("sharing.reachability.protocols must not be empty");
        }
        reachability.protocols = protocols;
        if reachability.lease_secs == 0 || reachability.lease_secs > u32::MAX as u64 {
            anyhow::bail!(
                "sharing.reachability.lease_secs must be between 1 and {}",
                u32::MAX
            );
        }
        if reachability.renew_secs == 0 || reachability.renew_secs > reachability.lease_secs {
            anyhow::bail!(
                "sharing.reachability.renew_secs must be between 1 and lease_secs ({}), got {}",
                reachability.lease_secs,
                reachability.renew_secs
            );
        }
        if reachability.refresh_secs == 0 {
            anyhow::bail!("sharing.reachability.refresh_secs must be non-zero");
        }
        if reachability.hole_punching {
            tracing::warn!(
                "sharing.reachability.hole_punching is reserved and deferred; the setting is ignored"
            );
        }

        let seed = &mut sharing.discovery.dns_seed;
        seed.server = seed.server.trim().to_string();
        seed.host = seed.host.trim().to_string();
        seed.record = seed.record.trim().to_ascii_lowercase();
        SeedRecord::parse(&seed.record)?;
        seed.resolver_addr()?;
        if seed.default_port == 0 {
            anyhow::bail!("sharing.discovery.dns_seed.default_port must be non-zero");
        }
        seed.max_endpoints = seed.max_endpoints.clamp(1, 4096);
        sharing.discovery.dht.announce_interval_secs =
            sharing.discovery.dht.announce_interval_secs.clamp(
                DHT_ANNOUNCE_INTERVAL_MIN_SECS,
                DHT_ANNOUNCE_INTERVAL_MAX_SECS,
            );
        sharing.discovery.pex.max_peers = sharing.discovery.pex.max_peers.clamp(1, 4096);

        crate::sharing::transport::Protocol::parse(sharing.protocol.trim())?;
        crate::sharing::transport::EncryptionMode::parse(sharing.encryption.trim())?;
        sharing.listen = sharing.listen.trim().to_string();
        if !sharing.listen.is_empty() {
            sharing.listen.parse::<SocketAddr>().with_context(|| {
                format!(
                    "sharing.listen must be an IP:port address (got {:?})",
                    sharing.listen
                )
            })?;
        }
        sharing.max_sessions = sharing.max_sessions.clamp(1, 64);
        sharing.max_connections = sharing.max_connections.clamp(1, 1024);
        sharing.upload_slots = sharing.upload_slots.clamp(1, 64);
        sharing.global_max_connections = sharing.global_max_connections.clamp(1, 4096);
        sharing.global_connection_rate_per_sec =
            sharing.global_connection_rate_per_sec.clamp(1, 65_536);
        let mut peers = Vec::new();
        let mut seen = HashSet::new();
        for peer in &sharing.peers {
            let peer = peer.trim();
            if peer.is_empty() {
                continue;
            }
            let addr = peer.parse::<SocketAddr>().with_context(|| {
                format!("sharing.peers entries must be IP:port addresses (got {peer:?})")
            })?;
            if seen.insert(addr) {
                peers.push(addr.to_string());
            }
        }
        sharing.peers = peers;

        if sharing.enabled && seed.enabled && seed.host.is_empty() {
            anyhow::bail!(
                "sharing.discovery.dns_seed.host is required when the DNS seed is enabled"
            );
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn load(extra: &str) -> Result<Config> {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("arca-config-test-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("arca.toml");
        let body = format!("[[volumes]]\nid = \"main\"\nroot = \"data\"\n{extra}\n");
        std::fs::write(&path, body).unwrap();
        std::fs::write(dir.join("trust-keys.toml"), "schema = 1\n").unwrap();
        let result = Config::load(&path);
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn sharing_defaults_to_disabled_and_keeps_loading() {
        let cfg = load("").unwrap();
        assert!(!cfg.sharing.enabled);
        assert_eq!(cfg.sharing.mode, "lan");

        let seed = &cfg.sharing.discovery.dns_seed;
        assert!(seed.enabled);
        assert_eq!(seed.server, "");
        assert_eq!(seed.host, "");
        assert_eq!(seed.record, "auto");
        assert_eq!(seed.refresh_secs, 300);
        assert_eq!(seed.max_endpoints, 64);
        assert_eq!(seed.default_port, 6881);
        assert_eq!(cfg.sharing.global_max_connections, 128);
        assert_eq!(cfg.sharing.global_connection_rate_per_sec, 64);
        assert_eq!(cfg.trust.mode, "local_only");

        assert!(cfg.sharing.discovery.dht.enabled);
        assert_eq!(
            cfg.sharing.discovery.dht.bootstrap[0],
            "router.bittorrent.com:6881"
        );
        assert_eq!(cfg.sharing.discovery.dht.announce_interval_secs, 900);
        assert_eq!(
            cfg.sharing.discovery.dht.announce_interval(),
            Duration::from_secs(900)
        );
        assert!(cfg.sharing.discovery.pex.enabled);
        assert_eq!(cfg.sharing.discovery.pex.max_peers, 256);

        let reachability = &cfg.sharing.reachability;
        assert!(!reachability.enabled);
        assert_eq!(
            reachability.protocols,
            vec!["upnp", "natpmp", "pcp"]
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        );
        assert_eq!(reachability.ipv6, "prefer");
        assert!(!reachability.hole_punching);
        assert_eq!(reachability.lease_secs, 3600);
        assert_eq!(reachability.renew_secs, 1800);
        assert_eq!(reachability.refresh_secs, 600);
    }

    #[test]
    fn reads_and_normalizes_the_reachability_block() {
        let cfg = load(
            r#"
[sharing]
enabled = true
mode = "wide"

[sharing.discovery.dns_seed]
enabled = false

[sharing.reachability]
enabled = true
protocols = ["PCP", "upnp", "pcp", "natpmp"]
ipv6 = "DISABLE"
hole_punching = true
lease_secs = 1200
renew_secs = 600
refresh_secs = 120

[trust]
mode = "strict"
"#,
        )
        .unwrap();

        let reachability = &cfg.sharing.reachability;
        assert!(reachability.enabled);
        assert_eq!(reachability.protocols, vec!["pcp", "upnp", "natpmp"]);
        assert_eq!(reachability.ipv6, "disable");
        assert!(reachability.hole_punching);
        assert_eq!(reachability.lease_secs, 1200);
        assert_eq!(reachability.renew_secs, 600);
        assert_eq!(reachability.refresh_secs, 120);
    }

    #[test]
    fn rejects_invalid_reachability_values() {
        let cases = [
            ("protocols = [\"gopher\"]", "sharing.reachability.protocols"),
            ("protocols = []", "sharing.reachability.protocols"),
            ("ipv6 = \"sometimes\"", "sharing.reachability.ipv6"),
            ("lease_secs = 0", "sharing.reachability.lease_secs"),
            ("renew_secs = 0", "sharing.reachability.renew_secs"),
            (
                "lease_secs = 60\nrenew_secs = 120",
                "sharing.reachability.renew_secs",
            ),
            ("refresh_secs = 0", "sharing.reachability.refresh_secs"),
        ];
        for (body, expected) in cases {
            let err = load(&format!(
                r#"
[sharing]
mode = "wide"

[sharing.discovery.dns_seed]
enabled = false

[sharing.reachability]
enabled = true
{body}
"#
            ))
            .unwrap_err()
            .to_string();
            assert!(err.contains(expected), "{body}: {err}");
        }
    }

    #[test]
    fn missing_reachability_keys_load_with_traversal_disabled() {
        let cfg = load(
            r#"
[sharing]
enabled = true
mode = "wide"

[sharing.discovery.dns_seed]
enabled = false

[trust]
mode = "strict"
"#,
        )
        .unwrap();
        assert!(!cfg.sharing.reachability.enabled);
        assert_eq!(cfg.sharing.reachability.lease_secs, 3600);
    }

    #[test]
    fn reads_full_sharing_block() {
        let cfg = load(
            r#"
[sharing]
enabled = true
mode = "wide"

[sharing.discovery.dns_seed]
enabled = true
server = "[2001:db8::1]:5353"
host = "seed.example"
record = "txt"
refresh_secs = 60
max_endpoints = 8
default_port = 7000

[sharing.discovery.dht]
enabled = false
bootstrap = ["203.0.113.1:6881"]

[sharing.discovery.pex]
enabled = false
max_peers = 5

[trust]
mode = "strict"
"#,
        )
        .unwrap();

        assert!(cfg.sharing.enabled);
        assert_eq!(cfg.sharing.mode, "wide");
        let seed = &cfg.sharing.discovery.dns_seed;
        assert_eq!(seed.server, "[2001:db8::1]:5353");
        assert_eq!(seed.host, "seed.example");
        assert_eq!(seed.record, "txt");
        assert_eq!(seed.refresh_secs, 60);
        assert_eq!(seed.max_endpoints, 8);
        assert_eq!(seed.default_port, 7000);
        assert_eq!(seed.record_kind().unwrap(), SeedRecord::Txt);
        assert_eq!(
            seed.resolver_addr().unwrap(),
            Some("[2001:db8::1]:5353".parse().unwrap())
        );
        assert!(!cfg.sharing.discovery.dht.enabled);
        assert_eq!(
            cfg.sharing.discovery.dht.bootstrap,
            vec!["203.0.113.1:6881"]
        );
        assert!(!cfg.sharing.discovery.pex.enabled);
        assert_eq!(cfg.sharing.discovery.pex.max_peers, 5);
    }

    #[test]
    fn host_is_required_when_sharing_and_seed_are_enabled() {
        let err = load(
            r#"
[sharing]
enabled = true

[sharing.discovery.dns_seed]
enabled = true
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("dns_seed.host"), "{err}");
    }

    #[test]
    fn host_is_not_required_when_sharing_is_disabled() {
        let cfg = load(
            r#"
[sharing.discovery.dns_seed]
enabled = true
"#,
        )
        .unwrap();
        assert!(!cfg.sharing.enabled);
        assert_eq!(cfg.sharing.discovery.dns_seed.host, "");
    }

    #[test]
    fn rejects_unknown_record_and_mode() {
        let err = load(
            r#"
[sharing]
mode = "galaxy"

[sharing.discovery.dns_seed]
host = "seed.example"
record = "mx"
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("sharing.mode"), "{err}");

        let err = load(
            r#"
[sharing.discovery.dns_seed]
host = "seed.example"
record = "mx"
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("dns_seed.record"), "{err}");
    }

    #[test]
    fn rejects_non_literal_server_and_bad_port() {
        let err = load(
            r#"
[sharing.discovery.dns_seed]
host = "seed.example"
server = "dns.example.com"
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("IP literal"), "{err}");

        let err = load(
            r#"
[sharing.discovery.dns_seed]
host = "seed.example"
server = "192.0.2.1:0"
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("non-zero"), "{err}");
    }

    #[test]
    fn accepts_ip_literal_server_forms() {
        let cases = [
            ("192.0.2.1", "192.0.2.1:53"),
            ("192.0.2.1:5353", "192.0.2.1:5353"),
            ("[2001:db8::1]", "[2001:db8::1]:53"),
            ("[2001:db8::1]:5353", "[2001:db8::1]:5353"),
        ];
        for (server, expected) in cases {
            let cfg = load(&format!(
                r#"
[sharing.discovery.dns_seed]
host = "seed.example"
server = "{server}"
"#
            ))
            .unwrap();
            let expected: SocketAddr = expected.parse().unwrap();
            assert_eq!(
                cfg.sharing.discovery.dns_seed.resolver_addr().unwrap(),
                Some(expected)
            );
        }
    }

    #[test]
    fn clamps_caps_and_rejects_zero_default_port() {
        let cfg = load(
            r#"
[sharing.discovery.dns_seed]
host = "seed.example"
max_endpoints = 0

[sharing.discovery.pex]
max_peers = 99999
"#,
        )
        .unwrap();
        assert_eq!(cfg.sharing.discovery.dns_seed.max_endpoints, 1);
        assert_eq!(cfg.sharing.discovery.pex.max_peers, 4096);

        let cfg = load(
            r#"
[sharing.discovery.dht]
announce_interval_secs = 0
"#,
        )
        .unwrap();
        assert_eq!(
            cfg.sharing.discovery.dht.announce_interval_secs,
            DHT_ANNOUNCE_INTERVAL_MIN_SECS
        );
        let cfg = load(
            r#"
[sharing.discovery.dht]
announce_interval_secs = 9999999
"#,
        )
        .unwrap();
        assert_eq!(
            cfg.sharing.discovery.dht.announce_interval_secs,
            DHT_ANNOUNCE_INTERVAL_MAX_SECS
        );

        let err = load(
            r#"
[sharing.discovery.dns_seed]
host = "seed.example"
default_port = 0
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("default_port"), "{err}");
    }

    #[test]
    fn old_config_without_trust_loads_with_safe_local_only_defaults() {
        let cfg = load("").unwrap();
        assert_eq!(cfg.trust.mode, "local_only");
        assert!(cfg.trust.quarantine);
        assert!(!cfg.trust.require_for_sharing);
        assert!(!cfg.trust.require_for_runner);
        assert!(cfg.trust.max_signature_age_secs.is_none());
        assert!(!cfg.trust.require_current_revision);
        assert!(cfg.trust.keys_file.ends_with("trust-keys.toml"));
    }

    #[test]
    fn trust_block_normalizes_mode_and_optional_freshness_fields() {
        let cfg = load(
            r#"
[trust]
mode = " STRICT "
quarantine = false
require_for_sharing = true
require_for_runner = true
max_signature_age_secs = 0
require_current_revision = true
"#,
        )
        .unwrap();
        assert_eq!(cfg.trust.mode, "strict");
        assert!(!cfg.trust.quarantine);
        assert!(cfg.trust.require_for_sharing);
        assert!(cfg.trust.require_for_runner);
        assert!(cfg.trust.max_signature_age_secs.is_none());
        assert!(cfg.trust.require_current_revision);

        let cfg = load(
            r#"
[trust]
max_signature_age_secs = 600
"#,
        )
        .unwrap();
        assert_eq!(cfg.trust.max_signature_age_secs, Some(600));

        let err = load(
            r#"
[trust]
mode = "galaxy"
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("trust.mode"), "{err}");
    }

    #[test]
    fn launch_gate_blocks_wide_and_public_discovery_until_explicit_trust_config() {
        let err = load(
            r#"
[sharing]
enabled = true
mode = "wide"

[sharing.discovery.dns_seed]
enabled = false

[sharing.discovery.dht]
enabled = false
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("launch gate"), "{err}");

        let err = load(
            r#"
[sharing]
enabled = true
mode = "lan"

[sharing.discovery.dns_seed]
enabled = true
host = "seed.example"

[sharing.discovery.dht]
enabled = false
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("launch gate"), "{err}");
        assert!(err.contains("DNS seed"), "{err}");

        let err = load(
            r#"
[sharing]
enabled = true
mode = "lan"

[sharing.discovery.dns_seed]
enabled = false
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("launch gate"), "{err}");
        assert!(err.contains("DHT"), "{err}");

        let cfg = load(
            r#"
[sharing]
enabled = true
mode = "lan"
peers = ["192.0.2.10:6881"]

[sharing.discovery.dns_seed]
enabled = false

[sharing.discovery.dht]
enabled = false
"#,
        )
        .unwrap();
        assert_eq!(cfg.sharing.peers, vec!["192.0.2.10:6881"]);

        let cfg = load(
            r#"
[sharing]
enabled = true
mode = "wide"

[sharing.discovery.dns_seed]
enabled = false

[sharing.discovery.dht]
enabled = true

[trust]
mode = "strict"
"#,
        )
        .unwrap();
        assert_eq!(cfg.sharing.mode, "wide");
        assert_eq!(cfg.trust.mode, "strict");
    }

    #[test]
    fn launch_gate_requires_strict_for_wide_and_allows_explicit_lan_trusted_opt_in() {
        let err = load(
            r#"
[sharing]
enabled = true
mode = "wide"

[sharing.discovery.dns_seed]
enabled = false

[sharing.discovery.dht]
enabled = false

[trust]
mode = "lan_trusted"
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("launch gate"), "{err}");
        assert!(err.contains("trust.mode = strict"), "{err}");

        let cfg = load(
            r#"
[sharing]
enabled = true
mode = "lan"

[sharing.discovery.dns_seed]
enabled = true
host = "seed.example"

[sharing.discovery.dht]
enabled = true

[trust]
mode = "lan_trusted"
"#,
        )
        .unwrap();
        assert_eq!(cfg.trust.mode, "lan_trusted");
        assert!(cfg.sharing.discovery.dns_seed.enabled);
        assert!(cfg.sharing.discovery.dht.enabled);
        cfg.enforce_launch_gate().unwrap();
    }

    #[test]
    fn sharing_global_limits_are_bounded_and_keep_defaults() {
        let cfg = load("").unwrap();
        assert_eq!(cfg.sharing.global_max_connections, 128);
        assert_eq!(cfg.sharing.global_connection_rate_per_sec, 64);

        let cfg = load(
            r#"
[sharing]
global_max_connections = 0
global_connection_rate_per_sec = 0
"#,
        )
        .unwrap();
        assert_eq!(cfg.sharing.global_max_connections, 1);
        assert_eq!(cfg.sharing.global_connection_rate_per_sec, 1);

        let cfg = load(
            r#"
[sharing]
global_max_connections = 999999
global_connection_rate_per_sec = 99999999
"#,
        )
        .unwrap();
        assert_eq!(cfg.sharing.global_max_connections, 4096);
        assert_eq!(cfg.sharing.global_connection_rate_per_sec, 65_536);
    }

    #[test]
    fn default_exposure_is_loopback_http_with_proxy_contract_for_non_loopback_sharing() {
        let cfg = load("").unwrap();
        assert!(cfg.server.bind_is_loopback());
        assert!(!cfg.sharing.enabled);
        assert!(!cfg.sharing.listen_is_loopback());
        assert!(cfg.sharing.requires_reverse_proxy_or_firewall());

        let cfg = load(
            r#"
[sharing]
listen = "127.0.0.1:6881"
"#,
        )
        .unwrap();
        assert!(cfg.sharing.listen_is_loopback());
        assert!(!cfg.sharing.requires_reverse_proxy_or_firewall());

        let cfg = load(
            r#"
[sharing]
listen = "127.0.0.1:6881"
mode = "wide"
"#,
        )
        .unwrap();
        assert!(cfg.sharing.requires_reverse_proxy_or_firewall());
    }
}
