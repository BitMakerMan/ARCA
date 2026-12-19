use async_trait::async_trait;
use serde::Serialize;
use std::collections::VecDeque;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_LEASE_SECS: u64 = 3600;
pub const RENEW_LEASE_SECS: u64 = 1800;
pub const DEFAULT_LEASE: Duration = Duration::from_secs(DEFAULT_LEASE_SECS);
pub const RENEW_LEASE: Duration = Duration::from_secs(RENEW_LEASE_SECS);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MappingProtocol {
    Upnp,
    NatPmp,
    Pcp,
}

impl MappingProtocol {
    pub fn parse(value: &str) -> Result<Self, MappingError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "upnp" => Ok(Self::Upnp),
            "natpmp" => Ok(Self::NatPmp),
            "pcp" => Ok(Self::Pcp),
            other => Err(MappingError::InvalidInput(format!(
                "unknown mapping protocol: {other}"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upnp => "upnp",
            Self::NatPmp => "natpmp",
            Self::Pcp => "pcp",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Upnp => 0,
            Self::NatPmp => 1,
            Self::Pcp => 2,
        }
    }
}

pub fn parse_protocols(values: &[String]) -> Result<Vec<MappingProtocol>, MappingError> {
    let mut protocols = Vec::new();
    for value in values {
        let protocol = MappingProtocol::parse(value)?;
        if !protocols.contains(&protocol) {
            protocols.push(protocol);
        }
    }
    if protocols.is_empty() {
        return Err(MappingError::InvalidInput(
            "mapping protocol list is empty".to_string(),
        ));
    }
    Ok(protocols)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortProtocol {
    Tcp,
    Udp,
}

impl PortProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listener {
    pub addr: SocketAddr,
    pub protocol: PortProtocol,
}

impl Listener {
    pub fn new(addr: SocketAddr, protocol: PortProtocol) -> Self {
        Self { addr, protocol }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MappedEndpoint {
    pub external: SocketAddr,
    pub lease: Duration,
}

#[derive(Debug, Clone)]
pub struct Mapping {
    pub listener: Listener,
    pub protocol: MappingProtocol,
    pub external: SocketAddr,
    pub lease: Duration,
    pub created_at: Instant,
    pub renew_at: Instant,
}

impl Mapping {
    pub fn new(
        listener: Listener,
        protocol: MappingProtocol,
        external: SocketAddr,
        lease: Duration,
    ) -> Self {
        let created_at = Instant::now();
        Self {
            listener,
            protocol,
            external,
            lease,
            created_at,
            renew_at: created_at + renew_after(lease),
        }
    }
}

pub fn renew_after(lease: Duration) -> Duration {
    lease / 2
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingError {
    InvalidInput(String),
    NoGateway,
    Timeout,
    Refused,
    Conflict,
    RateLimited,
    MalformedResponse,
    Unsupported,
    Io(String),
}

impl fmt::Display for MappingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => write!(f, "invalid mapping input: {message}"),
            Self::NoGateway => f.write_str("no mapping gateway is available"),
            Self::Timeout => f.write_str("mapping request timed out"),
            Self::Refused => f.write_str("mapping was refused"),
            Self::Conflict => f.write_str("port mapping conflicts with another service"),
            Self::RateLimited => f.write_str("mapping attempts are rate limited"),
            Self::MalformedResponse => f.write_str("malformed gateway response"),
            Self::Unsupported => f.write_str("mapping protocol is not supported"),
            Self::Io(message) => write!(f, "gateway io error: {message}"),
        }
    }
}

impl std::error::Error for MappingError {}

pub fn io_error(error: std::io::Error) -> MappingError {
    MappingError::Io(error.to_string())
}

pub fn is_local_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local()
}

pub fn validate_listener(listener: &Listener) -> Result<(), MappingError> {
    if listener.addr.port() == 0 {
        return Err(MappingError::InvalidInput(
            "listener port must be non-zero".to_string(),
        ));
    }
    match listener.addr.ip() {
        IpAddr::V4(ip) => {
            if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
                return Err(MappingError::InvalidInput(
                    "listener address must be a concrete unicast IPv4 address".to_string(),
                ));
            }
            if !is_local_ipv4(ip) {
                return Err(MappingError::InvalidInput(
                    "listener address must be local, private or link-local".to_string(),
                ));
            }
            Ok(())
        }
        IpAddr::V6(_) => Err(MappingError::InvalidInput(
            "IPv6 mapping is not supported".to_string(),
        )),
    }
}

pub fn validate_lease(lease: Duration) -> Result<(), MappingError> {
    if lease.is_zero() {
        return Err(MappingError::InvalidInput(
            "mapping lease must be non-zero".to_string(),
        ));
    }
    if lease.as_secs() > u32::MAX as u64 {
        return Err(MappingError::InvalidInput(
            "mapping lease is too large".to_string(),
        ));
    }
    Ok(())
}

pub fn validate_gateway(gateway: SocketAddr) -> Result<(), MappingError> {
    if gateway.port() == 0 {
        return Err(MappingError::InvalidInput(
            "gateway port must be non-zero".to_string(),
        ));
    }
    match gateway.ip() {
        IpAddr::V4(ip) if is_local_ipv4(ip) => Ok(()),
        IpAddr::V4(_) => Err(MappingError::InvalidInput(
            "gateway must be a local, private or link-local IPv4 address".to_string(),
        )),
        IpAddr::V6(_) => Err(MappingError::InvalidInput(
            "IPv6 gateways are not supported".to_string(),
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttemptLimit {
    pub max_attempts: usize,
    pub window: Duration,
}

impl Default for AttemptLimit {
    fn default() -> Self {
        Self {
            max_attempts: 8,
            window: Duration::from_secs(60),
        }
    }
}

#[derive(Debug)]
pub struct AttemptLimiter {
    limit: AttemptLimit,
    attempts: Mutex<VecDeque<Instant>>,
}

impl AttemptLimiter {
    pub fn new(limit: AttemptLimit) -> Self {
        Self {
            limit,
            attempts: Mutex::new(VecDeque::new()),
        }
    }

    pub fn allow(&self, now: Instant) -> bool {
        let mut attempts = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(front) = attempts.front() {
            if now.saturating_duration_since(*front) >= self.limit.window {
                attempts.pop_front();
            } else {
                break;
            }
        }
        if attempts.len() >= self.limit.max_attempts {
            false
        } else {
            attempts.push_back(now);
            true
        }
    }
}

#[async_trait]
pub trait ProtocolAdapter: Send + Sync {
    fn protocol(&self) -> MappingProtocol;

    async fn add(
        &self,
        listener: &Listener,
        lease: Duration,
    ) -> Result<MappedEndpoint, MappingError>;

    async fn refresh(&self, mapping: &Mapping) -> Result<MappedEndpoint, MappingError>;

    async fn delete(&self, mapping: &Mapping) -> Result<(), MappingError>;
}

#[derive(Debug, Clone)]
pub struct MappingConfig {
    pub protocols: Vec<MappingProtocol>,
    pub lease: Duration,
    pub limit: AttemptLimit,
}

impl Default for MappingConfig {
    fn default() -> Self {
        Self {
            protocols: vec![
                MappingProtocol::Upnp,
                MappingProtocol::NatPmp,
                MappingProtocol::Pcp,
            ],
            lease: DEFAULT_LEASE,
            limit: AttemptLimit::default(),
        }
    }
}

#[derive(Debug, Default)]
pub struct MappingMetrics {
    attempted: [AtomicU64; 3],
    succeeded: [AtomicU64; 3],
    failed: [AtomicU64; 3],
    add_succeeded: AtomicU64,
    add_failed: AtomicU64,
    renew_succeeded: AtomicU64,
    renew_failed: AtomicU64,
    delete_succeeded: AtomicU64,
    delete_failed: AtomicU64,
    conflicts: AtomicU64,
}

impl MappingMetrics {
    fn bump(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }

    fn attempted(&self, protocol: MappingProtocol) {
        Self::bump(&self.attempted[protocol.index()]);
    }

    fn succeeded(&self, protocol: MappingProtocol) {
        Self::bump(&self.succeeded[protocol.index()]);
    }

    fn failed(&self, protocol: MappingProtocol) {
        Self::bump(&self.failed[protocol.index()]);
    }

    fn add_succeeded(&self) {
        Self::bump(&self.add_succeeded);
    }

    fn add_failed(&self) {
        Self::bump(&self.add_failed);
    }

    fn renew_succeeded(&self) {
        Self::bump(&self.renew_succeeded);
    }

    fn renew_failed(&self) {
        Self::bump(&self.renew_failed);
    }

    fn delete_succeeded(&self) {
        Self::bump(&self.delete_succeeded);
    }

    fn delete_failed(&self) {
        Self::bump(&self.delete_failed);
    }

    fn conflict(&self) {
        Self::bump(&self.conflicts);
    }

    pub fn snapshot(&self) -> MappingMetricsSnapshot {
        MappingMetricsSnapshot {
            upnp_attempted: self.attempted[0].load(Ordering::Relaxed),
            upnp_succeeded: self.succeeded[0].load(Ordering::Relaxed),
            upnp_failed: self.failed[0].load(Ordering::Relaxed),
            natpmp_attempted: self.attempted[1].load(Ordering::Relaxed),
            natpmp_succeeded: self.succeeded[1].load(Ordering::Relaxed),
            natpmp_failed: self.failed[1].load(Ordering::Relaxed),
            pcp_attempted: self.attempted[2].load(Ordering::Relaxed),
            pcp_succeeded: self.succeeded[2].load(Ordering::Relaxed),
            pcp_failed: self.failed[2].load(Ordering::Relaxed),
            add_succeeded: self.add_succeeded.load(Ordering::Relaxed),
            add_failed: self.add_failed.load(Ordering::Relaxed),
            renew_succeeded: self.renew_succeeded.load(Ordering::Relaxed),
            renew_failed: self.renew_failed.load(Ordering::Relaxed),
            delete_succeeded: self.delete_succeeded.load(Ordering::Relaxed),
            delete_failed: self.delete_failed.load(Ordering::Relaxed),
            conflicts: self.conflicts.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MappingMetricsSnapshot {
    pub upnp_attempted: u64,
    pub upnp_succeeded: u64,
    pub upnp_failed: u64,
    pub natpmp_attempted: u64,
    pub natpmp_succeeded: u64,
    pub natpmp_failed: u64,
    pub pcp_attempted: u64,
    pub pcp_succeeded: u64,
    pub pcp_failed: u64,
    pub add_succeeded: u64,
    pub add_failed: u64,
    pub renew_succeeded: u64,
    pub renew_failed: u64,
    pub delete_succeeded: u64,
    pub delete_failed: u64,
    pub conflicts: u64,
}

pub struct MappingManager {
    config: MappingConfig,
    adapters: Vec<Arc<dyn ProtocolAdapter>>,
    limiter: AttemptLimiter,
    metrics: Arc<MappingMetrics>,
}

impl MappingManager {
    pub fn new(config: MappingConfig, adapters: Vec<Arc<dyn ProtocolAdapter>>) -> Self {
        Self::with_metrics(config, adapters, Arc::new(MappingMetrics::default()))
    }

    pub fn with_metrics(
        config: MappingConfig,
        adapters: Vec<Arc<dyn ProtocolAdapter>>,
        metrics: Arc<MappingMetrics>,
    ) -> Self {
        let limiter = AttemptLimiter::new(config.limit);
        Self {
            config,
            adapters,
            limiter,
            metrics,
        }
    }

    pub fn config(&self) -> &MappingConfig {
        &self.config
    }

    pub fn metrics(&self) -> Arc<MappingMetrics> {
        Arc::clone(&self.metrics)
    }

    pub async fn map(&self, listener: Listener) -> Result<MappedService, MappingError> {
        validate_listener(&listener)?;
        validate_lease(self.config.lease)?;
        if !self.limiter.allow(Instant::now()) {
            return Err(MappingError::RateLimited);
        }

        let mut last_error = MappingError::NoGateway;
        for protocol in &self.config.protocols {
            let Some(adapter) = self
                .adapters
                .iter()
                .find(|adapter| adapter.protocol() == *protocol)
            else {
                continue;
            };
            self.metrics.attempted(*protocol);
            match adapter.add(&listener, self.config.lease).await {
                Ok(endpoint) => {
                    self.metrics.succeeded(*protocol);
                    self.metrics.add_succeeded();
                    let mapping =
                        Mapping::new(listener, *protocol, endpoint.external, endpoint.lease);
                    return Ok(MappedService {
                        adapter: Arc::clone(adapter),
                        mapping,
                        metrics: Arc::clone(&self.metrics),
                    });
                }
                Err(error) => {
                    self.metrics.failed(*protocol);
                    self.metrics.add_failed();
                    if error == MappingError::Conflict {
                        self.metrics.conflict();
                    }
                    last_error = error;
                }
            }
        }
        Err(last_error)
    }
}

pub struct MappedService {
    adapter: Arc<dyn ProtocolAdapter>,
    mapping: Mapping,
    metrics: Arc<MappingMetrics>,
}

impl fmt::Debug for MappedService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MappedService")
            .field("mapping", &self.mapping)
            .finish()
    }
}

impl MappedService {
    pub fn endpoint(&self) -> SocketAddr {
        self.mapping.external
    }

    pub fn protocol(&self) -> MappingProtocol {
        self.mapping.protocol
    }

    pub fn listener(&self) -> Listener {
        self.mapping.listener
    }

    pub fn lease(&self) -> Duration {
        self.mapping.lease
    }

    pub fn created_at(&self) -> Instant {
        self.mapping.created_at
    }

    pub fn renew_at(&self) -> Instant {
        self.mapping.renew_at
    }

    pub fn expires_at(&self) -> Instant {
        self.mapping.created_at + self.mapping.lease
    }

    pub fn needs_renewal(&self, now: Instant) -> bool {
        now >= self.mapping.renew_at
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now >= self.expires_at()
    }

    pub async fn renew(&mut self) -> Result<(), MappingError> {
        let endpoint = match self.adapter.refresh(&self.mapping).await {
            Ok(endpoint) => {
                self.metrics.renew_succeeded();
                endpoint
            }
            Err(error) => {
                self.metrics.renew_failed();
                return Err(error);
            }
        };
        let now = Instant::now();
        self.mapping.external = endpoint.external;
        self.mapping.lease = endpoint.lease;
        self.mapping.created_at = now;
        self.mapping.renew_at = now + renew_after(endpoint.lease);
        Ok(())
    }

    pub async fn delete(self) -> Result<(), MappingError> {
        let result = self.adapter.delete(&self.mapping).await;
        if result.is_ok() {
            self.metrics.delete_succeeded();
        } else {
            self.metrics.delete_failed();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeAdapter {
        protocol: MappingProtocol,
        outcome: Result<MappedEndpoint, MappingError>,
        calls: Arc<AtomicUsize>,
        renewals: Arc<AtomicUsize>,
        deletes: Arc<AtomicUsize>,
    }

    impl FakeAdapter {
        fn new(
            protocol: MappingProtocol,
            outcome: Result<MappedEndpoint, MappingError>,
        ) -> (Arc<Self>, Arc<AtomicUsize>) {
            let calls = Arc::new(AtomicUsize::new(0));
            let adapter = Arc::new(Self {
                protocol,
                outcome,
                calls: Arc::clone(&calls),
                renewals: Arc::new(AtomicUsize::new(0)),
                deletes: Arc::new(AtomicUsize::new(0)),
            });
            (adapter, calls)
        }
    }

    #[async_trait]
    impl ProtocolAdapter for FakeAdapter {
        fn protocol(&self) -> MappingProtocol {
            self.protocol
        }

        async fn add(
            &self,
            _listener: &Listener,
            _lease: Duration,
        ) -> Result<MappedEndpoint, MappingError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.outcome.clone()
        }

        async fn refresh(&self, mapping: &Mapping) -> Result<MappedEndpoint, MappingError> {
            self.renewals.fetch_add(1, Ordering::SeqCst);
            Ok(MappedEndpoint {
                external: mapping.external,
                lease: mapping.lease,
            })
        }

        async fn delete(&self, _mapping: &Mapping) -> Result<(), MappingError> {
            self.deletes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn listener() -> Listener {
        Listener::new("192.168.1.10:6881".parse().unwrap(), PortProtocol::Tcp)
    }

    fn endpoint() -> MappedEndpoint {
        MappedEndpoint {
            external: "198.51.100.20:6881".parse().unwrap(),
            lease: DEFAULT_LEASE,
        }
    }

    #[test]
    fn default_protocols_are_upnp_natpmp_pcp() {
        let config = MappingConfig::default();
        assert_eq!(
            config.protocols,
            vec![
                MappingProtocol::Upnp,
                MappingProtocol::NatPmp,
                MappingProtocol::Pcp
            ]
        );
        assert_eq!(config.lease, DEFAULT_LEASE);
        assert_eq!(DEFAULT_LEASE.as_secs(), 3600);
        assert_eq!(RENEW_LEASE.as_secs(), 1800);
    }

    #[test]
    fn protocol_list_is_configurable_and_deduplicated() {
        let protocols =
            parse_protocols(&["pcp".to_string(), "upnp".to_string(), "pcp".to_string()]).unwrap();
        assert_eq!(protocols, vec![MappingProtocol::Pcp, MappingProtocol::Upnp]);
        assert!(parse_protocols(&[]).is_err());
        assert!(parse_protocols(&["gopher".to_string()]).is_err());
    }

    #[test]
    fn invalid_listeners_are_refused() {
        assert!(validate_listener(&Listener::new(
            "192.168.1.10:0".parse().unwrap(),
            PortProtocol::Tcp
        ))
        .is_err());
        assert!(validate_listener(&Listener::new(
            "0.0.0.0:6881".parse().unwrap(),
            PortProtocol::Tcp
        ))
        .is_err());
        assert!(validate_listener(&Listener::new(
            "8.8.8.8:6881".parse().unwrap(),
            PortProtocol::Tcp
        ))
        .is_err());
        assert!(validate_listener(&Listener::new(
            "[2001:db8::1]:6881".parse().unwrap(),
            PortProtocol::Tcp
        ))
        .is_err());
        assert!(validate_listener(&listener()).is_ok());
        assert!(validate_listener(&Listener::new(
            "127.0.0.1:6881".parse().unwrap(),
            PortProtocol::Udp
        ))
        .is_ok());
    }

    #[test]
    fn invalid_leases_and_gateways_are_refused() {
        assert!(validate_lease(Duration::ZERO).is_err());
        assert!(validate_lease(DEFAULT_LEASE).is_ok());
        assert!(validate_gateway("8.8.8.8:5351".parse().unwrap()).is_err());
        assert!(validate_gateway("[2001:db8::1]:5351".parse().unwrap()).is_err());
        assert!(validate_gateway("192.168.1.1:0".parse().unwrap()).is_err());
        assert!(validate_gateway("192.168.1.1:5351".parse().unwrap()).is_ok());
    }

    #[test]
    fn renewal_happens_at_half_the_lease() {
        let mapping = Mapping::new(
            listener(),
            MappingProtocol::Upnp,
            endpoint().external,
            DEFAULT_LEASE,
        );
        assert_eq!(
            mapping
                .renew_at
                .saturating_duration_since(mapping.created_at),
            Duration::from_secs(1800)
        );
        assert_eq!(renew_after(DEFAULT_LEASE), RENEW_LEASE);
    }

    #[test]
    fn attempt_limiter_bounds_attempts_in_a_window() {
        let limiter = AttemptLimiter::new(AttemptLimit {
            max_attempts: 2,
            window: Duration::from_secs(10),
        });
        let now = Instant::now();
        assert!(limiter.allow(now));
        assert!(limiter.allow(now));
        assert!(!limiter.allow(now));
        assert!(limiter.allow(now + Duration::from_secs(11)));
    }

    #[tokio::test]
    async fn fallback_follows_the_configured_order_once() {
        let (upnp, upnp_calls) =
            FakeAdapter::new(MappingProtocol::Upnp, Err(MappingError::NoGateway));
        let (natpmp, natpmp_calls) = FakeAdapter::new(MappingProtocol::NatPmp, Ok(endpoint()));
        let (pcp, pcp_calls) = FakeAdapter::new(MappingProtocol::Pcp, Ok(endpoint()));
        let upnp: Arc<dyn ProtocolAdapter> = upnp;
        let natpmp: Arc<dyn ProtocolAdapter> = natpmp;
        let pcp: Arc<dyn ProtocolAdapter> = pcp;
        let manager = MappingManager::new(MappingConfig::default(), vec![upnp, natpmp, pcp]);
        let service = manager.map(listener()).await.unwrap();
        assert_eq!(service.protocol(), MappingProtocol::NatPmp);
        assert_eq!(upnp_calls.load(Ordering::SeqCst), 1);
        assert_eq!(natpmp_calls.load(Ordering::SeqCst), 1);
        assert_eq!(pcp_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn configured_order_is_honoured() {
        let (upnp, upnp_calls) = FakeAdapter::new(MappingProtocol::Upnp, Ok(endpoint()));
        let (natpmp, natpmp_calls) = FakeAdapter::new(MappingProtocol::NatPmp, Ok(endpoint()));
        let (pcp, pcp_calls) = FakeAdapter::new(MappingProtocol::Pcp, Err(MappingError::Refused));
        let config = MappingConfig {
            protocols: vec![MappingProtocol::Pcp, MappingProtocol::Upnp],
            ..MappingConfig::default()
        };
        let upnp: Arc<dyn ProtocolAdapter> = upnp;
        let natpmp: Arc<dyn ProtocolAdapter> = natpmp;
        let pcp: Arc<dyn ProtocolAdapter> = pcp;
        let manager = MappingManager::new(config, vec![upnp, natpmp, pcp]);
        let service = manager.map(listener()).await.unwrap();
        assert_eq!(service.protocol(), MappingProtocol::Upnp);
        assert_eq!(pcp_calls.load(Ordering::SeqCst), 1);
        assert_eq!(upnp_calls.load(Ordering::SeqCst), 1);
        assert_eq!(natpmp_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn all_protocols_failing_returns_the_last_error() {
        let (upnp, _) = FakeAdapter::new(MappingProtocol::Upnp, Err(MappingError::NoGateway));
        let (natpmp, _) = FakeAdapter::new(MappingProtocol::NatPmp, Err(MappingError::Refused));
        let (pcp, _) = FakeAdapter::new(MappingProtocol::Pcp, Err(MappingError::Timeout));
        let upnp: Arc<dyn ProtocolAdapter> = upnp;
        let natpmp: Arc<dyn ProtocolAdapter> = natpmp;
        let pcp: Arc<dyn ProtocolAdapter> = pcp;
        let manager = MappingManager::new(MappingConfig::default(), vec![upnp, natpmp, pcp]);
        assert_eq!(
            manager.map(listener()).await.unwrap_err(),
            MappingError::Timeout
        );
    }

    #[tokio::test]
    async fn rate_limiter_refuses_repeated_maps() {
        let (upnp, _) = FakeAdapter::new(MappingProtocol::Upnp, Ok(endpoint()));
        let config = MappingConfig {
            protocols: vec![MappingProtocol::Upnp],
            limit: AttemptLimit {
                max_attempts: 1,
                window: Duration::from_secs(60),
            },
            ..MappingConfig::default()
        };
        let manager = MappingManager::new(config, vec![upnp]);
        assert!(manager.map(listener()).await.is_ok());
        assert_eq!(
            manager.map(listener()).await.unwrap_err(),
            MappingError::RateLimited
        );
    }

    #[tokio::test]
    async fn renew_and_delete_use_the_selected_adapter() {
        let (upnp, _) = FakeAdapter::new(MappingProtocol::Upnp, Ok(endpoint()));
        let renewals = Arc::clone(&upnp.renewals);
        let deletes = Arc::clone(&upnp.deletes);
        let manager = MappingManager::new(
            MappingConfig {
                protocols: vec![MappingProtocol::Upnp],
                ..MappingConfig::default()
            },
            vec![upnp],
        );
        let mut service = manager.map(listener()).await.unwrap();
        assert!(!service.needs_renewal(Instant::now()));
        assert!(!service.is_expired(Instant::now()));
        assert!(service.needs_renewal(Instant::now() + RENEW_LEASE));
        assert!(service.is_expired(Instant::now() + DEFAULT_LEASE));
        service.renew().await.unwrap();
        service.delete().await.unwrap();
        assert_eq!(renewals.load(Ordering::SeqCst), 1);
        assert_eq!(deletes.load(Ordering::SeqCst), 1);
    }
}
