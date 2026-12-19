use super::mapping::{
    parse_protocols, AttemptLimit, Listener, MappingConfig, MappingError, MappingManager,
    MappingMetrics, MappingMetricsSnapshot, MappingProtocol, PortProtocol, ProtocolAdapter,
};
use super::natpmp::NatPmpAdapter;
use super::pcp::PcpAdapter;
use super::state::{
    AddressFamily, ProbeOutcome, ProbeTarget, ProbeTrigger, ReachabilityConfig, ReachabilityState,
    ReachabilitySummary, ReachabilityTracker, RenewOutcome,
};
use super::upnp::{UpnpAdapter, UpnpGateway};
use crate::config::SharingConfig;
use crate::sharing::transport::Listeners;
use async_trait::async_trait;
use serde::Serialize;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

pub const GATEWAY_TIMEOUT: Duration = Duration::from_secs(2);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ipv6Mode {
    Prefer,
    Only,
    Disable,
}

impl Ipv6Mode {
    pub fn parse(value: &str) -> Result<Self, MappingError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "prefer" => Ok(Self::Prefer),
            "only" => Ok(Self::Only),
            "disable" => Ok(Self::Disable),
            other => Err(MappingError::InvalidInput(format!(
                "unknown ipv6 mode: {other}"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prefer => "prefer",
            Self::Only => "only",
            Self::Disable => "disable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReachabilityReason {
    Disabled,
    Lan,
    Ipv6Only,
    NoListener,
    NoGateway,
    CleanedUp,
}

impl ReachabilityReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Lan => "lan",
            Self::Ipv6Only => "ipv6_only",
            Self::NoListener => "no_listener",
            Self::NoGateway => "no_gateway",
            Self::CleanedUp => "cleaned_up",
        }
    }
}

impl fmt::Display for ReachabilityReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachabilityPolicy {
    pub enabled: bool,
    pub wide: bool,
    pub ipv6: Ipv6Mode,
    pub protocols: Vec<MappingProtocol>,
    pub lease: Duration,
    pub renew: Duration,
    pub refresh: Duration,
    pub hole_punching: bool,
}

impl Default for ReachabilityPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            wide: false,
            ipv6: Ipv6Mode::Prefer,
            protocols: vec![
                MappingProtocol::Upnp,
                MappingProtocol::NatPmp,
                MappingProtocol::Pcp,
            ],
            lease: Duration::from_secs(3600),
            renew: Duration::from_secs(1800),
            refresh: Duration::from_secs(600),
            hole_punching: false,
        }
    }
}

impl ReachabilityPolicy {
    pub fn from_config(sharing: &SharingConfig) -> Result<Self, MappingError> {
        let settings = &sharing.reachability;
        let protocols = parse_protocols(&settings.protocols)?;
        let ipv6 = Ipv6Mode::parse(&settings.ipv6)?;
        Ok(Self {
            enabled: settings.enabled,
            wide: sharing.mode.trim().eq_ignore_ascii_case("wide"),
            ipv6,
            protocols,
            lease: Duration::from_secs(settings.lease_secs),
            renew: Duration::from_secs(settings.renew_secs),
            refresh: Duration::from_secs(settings.refresh_secs),
            hole_punching: settings.hole_punching,
        })
    }

    pub fn mapping_allowed(&self) -> bool {
        self.enabled && self.wide && self.ipv6 != Ipv6Mode::Only && !self.protocols.is_empty()
    }

    pub fn reason_without_targets(&self) -> Option<ReachabilityReason> {
        if !self.enabled {
            Some(ReachabilityReason::Disabled)
        } else if !self.wide {
            Some(ReachabilityReason::Lan)
        } else if self.ipv6 == Ipv6Mode::Only {
            Some(ReachabilityReason::Ipv6Only)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ReachabilityTargets {
    pub ipv4: ProbeTarget,
    pub ipv6: ProbeTarget,
}

impl ReachabilityTargets {
    pub fn resolve(policy: &ReachabilityPolicy, listener: Option<&Listeners>) -> Self {
        let mut targets = Self::default();
        let Some((addr, protocol)) = primary_listener(listener) else {
            return targets;
        };
        match AddressFamily::of(addr) {
            AddressFamily::Ipv4 => {
                if policy.ipv6 == Ipv6Mode::Only {
                    return targets;
                }
                let Some(concrete) = concrete_ipv4(addr) else {
                    return targets;
                };
                if is_public_ipv4(concrete) {
                    targets.ipv4.direct = Some(concrete);
                } else if policy.mapping_allowed() {
                    targets.ipv4.listener = Some(Listener::new(concrete, protocol));
                }
            }
            AddressFamily::Ipv6 => {
                if policy.ipv6 != Ipv6Mode::Disable && usable_ipv6(addr) {
                    targets.ipv6.direct = Some(addr);
                }
            }
        }
        targets
    }

    pub fn is_empty(&self) -> bool {
        self.ipv4.direct.is_none()
            && self.ipv4.listener.is_none()
            && self.ipv6.direct.is_none()
            && self.ipv6.listener.is_none()
    }
}

fn primary_listener(listener: Option<&Listeners>) -> Option<(SocketAddr, PortProtocol)> {
    let listener = listener?;
    if let Some(addr) = listener.tcp_addr() {
        return Some((addr, PortProtocol::Tcp));
    }
    listener.utp_addr().map(|addr| (addr, PortProtocol::Udp))
}

fn concrete_ipv4(addr: SocketAddr) -> Option<SocketAddr> {
    match addr.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(addr),
        IpAddr::V4(_) => local_ipv4().map(|ip| SocketAddr::new(IpAddr::V4(ip), addr.port())),
        IpAddr::V6(_) => None,
    }
}

fn is_public_ipv4(addr: SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V4(ip) => {
            if ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
            {
                return false;
            }
            let octets = ip.octets();
            // Shared address space (RFC 6598), "this network", IETF protocol
            // assignments, benchmarking and reserved class E are not publicly
            // reachable either.
            !((octets[0] == 0)
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
                || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
                || (octets[0] == 198 && (18..=19).contains(&octets[1]))
                || octets[0] >= 240)
        }
        IpAddr::V6(_) => false,
    }
}

fn usable_ipv6(addr: SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V6(ip) => {
            if ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_loopback()
                || ip.to_ipv4_mapped().is_some()
            {
                return false;
            }
            let segments = ip.segments();
            let unique_local = segments[0] & 0xfe00 == 0xfc00;
            let link_local = segments[0] & 0xffc0 == 0xfe80;
            let documentation = segments[0] == 0x2001 && segments[1] == 0x0db8;
            !(unique_local || link_local || documentation)
        }
        IpAddr::V4(_) => false,
    }
}

fn local_ipv4() -> Option<Ipv4Addr> {
    for target in ["8.8.8.8:80", "192.168.1.1:80"] {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        if socket.connect(target).is_err() {
            continue;
        }
        if let Ok(local) = socket.local_addr() {
            if let IpAddr::V4(ip) = local.ip() {
                if !ip.is_unspecified() && !ip.is_loopback() {
                    return Some(ip);
                }
            }
        }
    }
    None
}

fn default_gateway_v4() -> Option<SocketAddr> {
    #[cfg(target_os = "linux")]
    {
        let routes = std::fs::read_to_string("/proc/net/route").ok()?;
        for line in routes.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 3 || fields[1] != "00000000" {
                continue;
            }
            let Ok(raw) = u32::from_str_radix(fields[2], 16) else {
                continue;
            };
            let bytes = raw.to_le_bytes();
            let ip = Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
            if ip.is_unspecified() {
                continue;
            }
            return Some(SocketAddr::new(IpAddr::V4(ip), 5351));
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[async_trait]
pub trait MappingBuilder: Send + Sync {
    async fn build(&self, policy: &ReachabilityPolicy) -> Vec<Arc<dyn ProtocolAdapter>>;
}

#[derive(Debug, Clone)]
pub struct SystemMappingBuilder {
    pub timeout: Duration,
}

impl Default for SystemMappingBuilder {
    fn default() -> Self {
        Self {
            timeout: GATEWAY_TIMEOUT,
        }
    }
}

#[async_trait]
impl MappingBuilder for SystemMappingBuilder {
    async fn build(&self, policy: &ReachabilityPolicy) -> Vec<Arc<dyn ProtocolAdapter>> {
        let mut adapters: Vec<Arc<dyn ProtocolAdapter>> = Vec::new();
        for protocol in &policy.protocols {
            match protocol {
                MappingProtocol::Upnp => {
                    if let Ok(gateway) = UpnpGateway::discover(self.timeout).await {
                        adapters.push(Arc::new(UpnpAdapter::new(gateway)));
                    }
                }
                MappingProtocol::NatPmp => {
                    if let Some(gateway) = default_gateway_v4() {
                        if let Ok(adapter) = NatPmpAdapter::new(gateway, self.timeout, 2) {
                            adapters.push(Arc::new(adapter));
                        }
                    }
                }
                MappingProtocol::Pcp => {
                    if let Some(gateway) = default_gateway_v4() {
                        if let Ok(adapter) = PcpAdapter::new(gateway, self.timeout, 2) {
                            adapters.push(Arc::new(adapter));
                        }
                    }
                }
            }
        }
        adapters
    }
}

#[derive(Debug, Default)]
pub struct ReachabilityStats {
    sessions_started: AtomicU64,
    sessions_stopped: AtomicU64,
    probes: AtomicU64,
    mapped: AtomicU64,
    direct: AtomicU64,
    unreachable: AtomicU64,
    reprobes: AtomicU64,
    cleanups: AtomicU64,
    renewal_failures: AtomicU64,
    external_changes: AtomicU64,
    lease_losses: AtomicU64,
    skipped: AtomicU64,
    gateway_missing: AtomicU64,
}

impl ReachabilityStats {
    fn bump(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }

    fn session_started(&self) {
        Self::bump(&self.sessions_started);
    }

    fn session_stopped(&self) {
        Self::bump(&self.sessions_stopped);
    }

    fn probe(&self) {
        Self::bump(&self.probes);
    }

    fn state(&self, state: ReachabilityState) {
        match state {
            ReachabilityState::Mapped => Self::bump(&self.mapped),
            ReachabilityState::Direct => Self::bump(&self.direct),
            ReachabilityState::Unreachable => Self::bump(&self.unreachable),
            _ => {}
        }
    }

    fn reprobe(&self) {
        Self::bump(&self.reprobes);
    }

    fn cleanup(&self) {
        Self::bump(&self.cleanups);
    }

    fn renewal_failure(&self) {
        Self::bump(&self.renewal_failures);
    }

    fn external_change(&self) {
        Self::bump(&self.external_changes);
    }

    fn lease_loss(&self) {
        Self::bump(&self.lease_losses);
    }

    fn skipped(&self) {
        Self::bump(&self.skipped);
    }

    fn gateway_missing(&self) {
        Self::bump(&self.gateway_missing);
    }

    pub fn snapshot(&self) -> ReachabilityStatsSnapshot {
        ReachabilityStatsSnapshot {
            sessions_started: self.sessions_started.load(Ordering::Relaxed),
            sessions_stopped: self.sessions_stopped.load(Ordering::Relaxed),
            probes: self.probes.load(Ordering::Relaxed),
            mapped: self.mapped.load(Ordering::Relaxed),
            direct: self.direct.load(Ordering::Relaxed),
            unreachable: self.unreachable.load(Ordering::Relaxed),
            reprobes: self.reprobes.load(Ordering::Relaxed),
            cleanups: self.cleanups.load(Ordering::Relaxed),
            renewal_failures: self.renewal_failures.load(Ordering::Relaxed),
            external_changes: self.external_changes.load(Ordering::Relaxed),
            lease_losses: self.lease_losses.load(Ordering::Relaxed),
            skipped: self.skipped.load(Ordering::Relaxed),
            gateway_missing: self.gateway_missing.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReachabilityStatsSnapshot {
    pub sessions_started: u64,
    pub sessions_stopped: u64,
    pub probes: u64,
    pub mapped: u64,
    pub direct: u64,
    pub unreachable: u64,
    pub reprobes: u64,
    pub cleanups: u64,
    pub renewal_failures: u64,
    pub external_changes: u64,
    pub lease_losses: u64,
    pub skipped: u64,
    pub gateway_missing: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReachabilityFamilyView {
    pub state: String,
    pub endpoint: Option<String>,
    pub endpoint_present: bool,
    pub has_mapping: bool,
}

impl fmt::Display for ReachabilityFamilyView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (endpoint: {}, mapping: {})",
            self.state,
            if self.endpoint_present {
                "present"
            } else {
                "none"
            },
            if self.has_mapping { "yes" } else { "no" }
        )
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReachabilityView {
    pub enabled: bool,
    pub wide: bool,
    pub ipv6: String,
    pub reason: Option<String>,
    pub ipv4: ReachabilityFamilyView,
    pub ipv6_state: ReachabilityFamilyView,
    pub external_present: bool,
}

impl fmt::Display for ReachabilityView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ipv4: {}; ipv6: {}; reason: {}",
            self.ipv4,
            self.ipv6_state,
            self.reason.as_deref().unwrap_or("none")
        )
    }
}

impl ReachabilityView {
    fn from_summary(
        policy: &ReachabilityPolicy,
        reason: Option<ReachabilityReason>,
        summary: ReachabilitySummary,
    ) -> Self {
        let ipv4 = family_view(summary.ipv4.state, summary.ipv4);
        let ipv6_state = family_view(summary.ipv6.state, summary.ipv6);
        Self {
            enabled: policy.enabled,
            wide: policy.wide,
            ipv6: policy.ipv6.as_str().to_string(),
            reason: reason.map(|reason| reason.as_str().to_string()),
            external_present: ipv4.endpoint_present || ipv6_state.endpoint_present,
            ipv4,
            ipv6_state,
        }
    }
}

fn family_view(
    state: ReachabilityState,
    status: super::state::ReachabilityStatus,
) -> ReachabilityFamilyView {
    ReachabilityFamilyView {
        state: state.as_str().to_string(),
        endpoint: status.endpoint.map(|endpoint| endpoint.to_string()),
        endpoint_present: status.endpoint.is_some(),
        has_mapping: status.has_mapping,
    }
}

enum Command {
    Reprobe,
    Cleanup,
    Stop(oneshot::Sender<()>),
}

struct Inner {
    policy: ReachabilityPolicy,
    targets: ReachabilityTargets,
    reason: Option<ReachabilityReason>,
    builder: Arc<dyn MappingBuilder>,
    stats: Arc<ReachabilityStats>,
    metrics: Arc<MappingMetrics>,
    view: Mutex<ReachabilityView>,
    discovery_timeout: Duration,
}

pub struct ReachabilityHandle {
    inner: Arc<Inner>,
    started: AtomicBool,
    receiver: Mutex<Option<mpsc::Receiver<Command>>>,
    commands: mpsc::Sender<Command>,
}

impl fmt::Debug for ReachabilityHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReachabilityHandle")
            .field("policy", &self.inner.policy)
            .finish()
    }
}

impl ReachabilityHandle {
    pub fn new(
        policy: ReachabilityPolicy,
        targets: ReachabilityTargets,
        builder: Arc<dyn MappingBuilder>,
        stats: Arc<ReachabilityStats>,
        metrics: Arc<MappingMetrics>,
    ) -> Self {
        Self::build(policy, targets, builder, stats, metrics, DISCOVERY_TIMEOUT)
    }

    #[cfg(test)]
    fn new_with_discovery_timeout(
        policy: ReachabilityPolicy,
        targets: ReachabilityTargets,
        builder: Arc<dyn MappingBuilder>,
        stats: Arc<ReachabilityStats>,
        metrics: Arc<MappingMetrics>,
        discovery_timeout: Duration,
    ) -> Self {
        Self::build(policy, targets, builder, stats, metrics, discovery_timeout)
    }

    fn build(
        policy: ReachabilityPolicy,
        targets: ReachabilityTargets,
        builder: Arc<dyn MappingBuilder>,
        stats: Arc<ReachabilityStats>,
        metrics: Arc<MappingMetrics>,
        discovery_timeout: Duration,
    ) -> Self {
        let reason = if !policy.enabled {
            Some(ReachabilityReason::Disabled)
        } else if !policy.wide {
            Some(ReachabilityReason::Lan)
        } else if policy.ipv6 == Ipv6Mode::Only {
            Some(ReachabilityReason::Ipv6Only)
        } else if targets.is_empty() {
            Some(ReachabilityReason::NoListener)
        } else {
            None
        };
        let view = ReachabilityView::from_summary(
            &policy,
            reason,
            ReachabilitySummary {
                ipv4: super::state::ReachabilityStatus {
                    family: AddressFamily::Ipv4,
                    state: ReachabilityState::Unknown,
                    endpoint: None,
                    has_mapping: false,
                },
                ipv6: super::state::ReachabilityStatus {
                    family: AddressFamily::Ipv6,
                    state: ReachabilityState::Unknown,
                    endpoint: None,
                    has_mapping: false,
                },
            },
        );
        let (commands, receiver) = mpsc::channel(8);
        Self {
            inner: Arc::new(Inner {
                policy,
                targets,
                reason,
                builder,
                stats,
                metrics,
                view: Mutex::new(view),
                discovery_timeout,
            }),
            started: AtomicBool::new(false),
            receiver: Mutex::new(Some(receiver)),
            commands,
        }
    }

    pub fn policy(&self) -> &ReachabilityPolicy {
        &self.inner.policy
    }

    pub fn view(&self) -> ReachabilityView {
        self.inner
            .view
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    pub fn start(&self) {
        if !self.inner.policy.enabled || self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let receiver = self
            .receiver
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        let Some(receiver) = receiver else {
            return;
        };
        self.inner.stats.session_started();
        let inner = Arc::clone(&self.inner);
        tokio::spawn(run(inner, receiver));
    }

    pub async fn stop(&self) {
        if !self.started.load(Ordering::SeqCst) {
            return;
        }
        let (tx, rx) = oneshot::channel();
        if self.commands.send(Command::Stop(tx)).await.is_err() {
            return;
        }
        let _ = timeout(STOP_TIMEOUT, rx).await;
    }

    pub fn reprobe(&self) -> bool {
        if !self.started.load(Ordering::SeqCst) {
            return false;
        }
        self.commands.try_send(Command::Reprobe).is_ok()
    }

    pub fn cleanup(&self) -> bool {
        if !self.started.load(Ordering::SeqCst) {
            return false;
        }
        self.commands.try_send(Command::Cleanup).is_ok()
    }
}

async fn run(inner: Arc<Inner>, mut commands: mpsc::Receiver<Command>) {
    let adapters = if inner.policy.mapping_allowed() {
        timeout(inner.discovery_timeout, inner.builder.build(&inner.policy))
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if inner.policy.mapping_allowed() && adapters.is_empty() {
        inner.stats.gateway_missing();
    }
    let manager = MappingManager::with_metrics(
        MappingConfig {
            protocols: inner.policy.protocols.clone(),
            lease: inner.policy.lease,
            limit: AttemptLimit::default(),
        },
        adapters,
        Arc::clone(&inner.metrics),
    );
    let mut tracker = ReachabilityTracker::new(
        manager,
        ReachabilityConfig {
            refresh: inner.policy.refresh,
            renew: inner.policy.renew,
            probe_limit: AttemptLimit::default(),
        },
    );
    let mut warned = false;

    if inner.policy.ipv6 != Ipv6Mode::Disable {
        probe_family(
            &inner,
            &mut tracker,
            AddressFamily::Ipv6,
            inner.targets.ipv6,
        )
        .await;
    }
    if inner.policy.ipv6 != Ipv6Mode::Only {
        probe_family(
            &inner,
            &mut tracker,
            AddressFamily::Ipv4,
            inner.targets.ipv4,
        )
        .await;
    }
    publish(&inner, &tracker, &mut warned);

    let mut next_renew = Instant::now() + inner.policy.renew;
    let mut next_refresh = Instant::now() + inner.policy.refresh;
    loop {
        let renew_in = next_renew.saturating_duration_since(Instant::now());
        let refresh_in = next_refresh.saturating_duration_since(Instant::now());
        tokio::select! {
            command = commands.recv() => {
                match command {
                    Some(Command::Reprobe) => {
                        inner.stats.reprobe();
                        if inner.policy.ipv6 != Ipv6Mode::Disable {
                            probe_family(&inner, &mut tracker, AddressFamily::Ipv6, inner.targets.ipv6).await;
                        }
                        if inner.policy.ipv6 != Ipv6Mode::Only {
                            probe_family(&inner, &mut tracker, AddressFamily::Ipv4, inner.targets.ipv4).await;
                        }
                        publish(&inner, &tracker, &mut warned);
                        next_renew = Instant::now() + inner.policy.renew;
                        next_refresh = Instant::now() + inner.policy.refresh;
                    }
                    Some(Command::Cleanup) => {
                        inner.stats.cleanup();
                        tracker.stop(Instant::now()).await;
                        let reason = if inner.policy.enabled {
                            inner.reason.or(Some(ReachabilityReason::CleanedUp))
                        } else {
                            inner.reason
                        };
                        publish_reason(&inner, &tracker, &mut warned, reason);
                    }
                    Some(Command::Stop(done)) => {
                        tracker.stop(Instant::now()).await;
                        publish(&inner, &tracker, &mut warned);
                        inner.stats.session_stopped();
                        let _ = done.send(());
                        break;
                    }
                    None => {
                        tracker.stop(Instant::now()).await;
                        publish(&inner, &tracker, &mut warned);
                        inner.stats.session_stopped();
                        break;
                    }
                }
            }
            _ = tokio::time::sleep(renew_in) => {
                let now = Instant::now();
                match tracker.renew(now).await {
                    RenewOutcome::Renewed => {}
                    RenewOutcome::LeaseLost => {
                        inner.stats.renewal_failure();
                        inner.stats.lease_loss();
                    }
                    RenewOutcome::ExternalChanged => {
                        inner.stats.external_change();
                    }
                    RenewOutcome::NoMapping | RenewOutcome::NotDue => {}
                }
                next_renew = now + inner.policy.renew;
                publish(&inner, &tracker, &mut warned);
            }
            _ = tokio::time::sleep(refresh_in) => {
                let now = Instant::now();
                if inner.policy.ipv6 != Ipv6Mode::Disable {
                    tracker
                        .reprobe(AddressFamily::Ipv6, ProbeTrigger::Periodic, now)
                        .await;
                }
                if inner.policy.ipv6 != Ipv6Mode::Only {
                    tracker
                        .reprobe(AddressFamily::Ipv4, ProbeTrigger::Periodic, now)
                        .await;
                }
                next_refresh = now + inner.policy.refresh;
                publish(&inner, &tracker, &mut warned);
            }
        }
    }
}

async fn probe_family(
    inner: &Arc<Inner>,
    tracker: &mut ReachabilityTracker,
    family: AddressFamily,
    target: ProbeTarget,
) {
    inner.stats.probe();
    match tracker.start(family, Instant::now(), target).await {
        ProbeOutcome::Probed(state) => inner.stats.state(state),
        ProbeOutcome::Skipped => inner.stats.skipped(),
    }
}

fn publish(inner: &Arc<Inner>, tracker: &ReachabilityTracker, warned: &mut bool) {
    publish_reason(inner, tracker, warned, inner.reason);
}

fn publish_reason(
    inner: &Arc<Inner>,
    tracker: &ReachabilityTracker,
    warned: &mut bool,
    reason: Option<ReachabilityReason>,
) {
    let summary = tracker.status();
    let view = ReachabilityView::from_summary(&inner.policy, reason, summary);
    if inner.policy.mapping_allowed()
        && view.ipv4.state == ReachabilityState::Mapped.as_str()
        && !*warned
    {
        *warned = true;
        tracing::warn!(
            "sharing reachability: wide port mapping is active; the sharing listener is \
             exposed on the network (lease {}s)",
            inner.policy.lease.as_secs()
        );
    }
    *inner
        .view
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = view;
}

pub fn mapping_snapshot(metrics: &MappingMetrics) -> MappingMetricsSnapshot {
    metrics.snapshot()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::reachability::mapping::{
        MappedEndpoint, Mapping, MappingProtocol, DEFAULT_LEASE,
    };
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeState {
        add: Result<MappedEndpoint, MappingError>,
        refresh: Result<MappedEndpoint, MappingError>,
    }

    struct FakeAdapter {
        protocol: MappingProtocol,
        adds: AtomicUsize,
        refreshes: AtomicUsize,
        deletes: AtomicUsize,
        state: Mutex<FakeState>,
    }

    impl FakeAdapter {
        fn new(protocol: MappingProtocol) -> Arc<Self> {
            Arc::new(Self {
                protocol,
                adds: AtomicUsize::new(0),
                refreshes: AtomicUsize::new(0),
                deletes: AtomicUsize::new(0),
                state: Mutex::new(FakeState {
                    add: Err(MappingError::NoGateway),
                    refresh: Err(MappingError::NoGateway),
                }),
            })
        }

        fn set_add(&self, result: Result<MappedEndpoint, MappingError>) {
            self.state.lock().unwrap_or_else(|e| e.into_inner()).add = result;
        }

        fn set_refresh(&self, result: Result<MappedEndpoint, MappingError>) {
            self.state.lock().unwrap_or_else(|e| e.into_inner()).refresh = result;
        }

        fn adds(&self) -> usize {
            self.adds.load(Ordering::SeqCst)
        }

        fn refreshes(&self) -> usize {
            self.refreshes.load(Ordering::SeqCst)
        }

        fn deletes(&self) -> usize {
            self.deletes.load(Ordering::SeqCst)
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
            self.adds.fetch_add(1, Ordering::SeqCst);
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .add
                .clone()
        }

        async fn refresh(&self, _mapping: &Mapping) -> Result<MappedEndpoint, MappingError> {
            self.refreshes.fetch_add(1, Ordering::SeqCst);
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .refresh
                .clone()
        }

        async fn delete(&self, _mapping: &Mapping) -> Result<(), MappingError> {
            self.deletes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    struct FixtureBuilder {
        adapters: Vec<Arc<dyn ProtocolAdapter>>,
        builds: AtomicUsize,
    }

    impl FixtureBuilder {
        fn new(adapters: Vec<Arc<dyn ProtocolAdapter>>) -> Arc<Self> {
            Arc::new(Self {
                adapters,
                builds: AtomicUsize::new(0),
            })
        }

        fn builds(&self) -> usize {
            self.builds.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl MappingBuilder for FixtureBuilder {
        async fn build(&self, _policy: &ReachabilityPolicy) -> Vec<Arc<dyn ProtocolAdapter>> {
            self.builds.fetch_add(1, Ordering::SeqCst);
            self.adapters.clone()
        }
    }

    struct HangingBuilder;

    #[async_trait]
    impl MappingBuilder for HangingBuilder {
        async fn build(&self, _policy: &ReachabilityPolicy) -> Vec<Arc<dyn ProtocolAdapter>> {
            std::future::pending().await
        }
    }

    fn endpoint(ip: &str, port: u16) -> MappedEndpoint {
        MappedEndpoint {
            external: format!("{ip}:{port}").parse().unwrap(),
            lease: DEFAULT_LEASE,
        }
    }

    fn listener() -> Listener {
        Listener::new("192.168.1.10:6881".parse().unwrap(), PortProtocol::Tcp)
    }

    fn targets() -> ReachabilityTargets {
        ReachabilityTargets {
            ipv4: ProbeTarget {
                direct: None,
                listener: Some(listener()),
            },
            ipv6: ProbeTarget::default(),
        }
    }

    fn policy(enabled: bool, wide: bool) -> ReachabilityPolicy {
        ReachabilityPolicy {
            enabled,
            wide,
            protocols: vec![MappingProtocol::Upnp],
            ..ReachabilityPolicy::default()
        }
    }

    struct Fixture {
        handle: ReachabilityHandle,
        adapter: Arc<FakeAdapter>,
        builder: Arc<FixtureBuilder>,
        stats: Arc<ReachabilityStats>,
        metrics: Arc<MappingMetrics>,
    }

    fn fixture(policy: ReachabilityPolicy, targets: ReachabilityTargets) -> Fixture {
        let adapter = FakeAdapter::new(MappingProtocol::Upnp);
        let builder = FixtureBuilder::new(vec![adapter.clone()]);
        let stats = Arc::new(ReachabilityStats::default());
        let metrics = Arc::new(MappingMetrics::default());
        let handle = ReachabilityHandle::new(
            policy,
            targets,
            builder.clone(),
            stats.clone(),
            metrics.clone(),
        );
        Fixture {
            handle,
            adapter,
            builder,
            stats,
            metrics,
        }
    }

    async fn wait_until<F>(handle: &ReachabilityHandle, mut predicate: F) -> ReachabilityView
    where
        F: FnMut(&ReachabilityView) -> bool,
    {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let view = handle.view();
            if predicate(&view) {
                return view;
            }
            if Instant::now() >= deadline {
                panic!("reachability did not reach the expected state: {view}");
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[test]
    fn policy_requires_opt_in_and_wide_mode() {
        let mut sharing = crate::config::SharingConfig::default();
        let policy = ReachabilityPolicy::from_config(&sharing).unwrap();
        assert!(!policy.enabled);
        assert!(!policy.wide);
        assert!(!policy.mapping_allowed());

        sharing.mode = "wide".to_string();
        let policy = ReachabilityPolicy::from_config(&sharing).unwrap();
        assert!(!policy.enabled);
        assert!(!policy.mapping_allowed());

        sharing.reachability.enabled = true;
        let policy = ReachabilityPolicy::from_config(&sharing).unwrap();
        assert!(policy.mapping_allowed());

        sharing.reachability.ipv6 = "only".to_string();
        let policy = ReachabilityPolicy::from_config(&sharing).unwrap();
        assert!(!policy.mapping_allowed());

        sharing.mode = "lan".to_string();
        sharing.reachability.ipv6 = "prefer".to_string();
        let policy = ReachabilityPolicy::from_config(&sharing).unwrap();
        assert!(!policy.mapping_allowed());
    }

    #[tokio::test]
    async fn disabled_and_lan_never_map() {
        let disabled = fixture(policy(false, false), ReachabilityTargets::default());
        disabled.handle.start();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(disabled.adapter.adds(), 0);
        assert_eq!(disabled.builder.builds(), 0);
        assert_eq!(disabled.handle.view().reason.as_deref(), Some("disabled"));

        let lan = fixture(policy(true, false), ReachabilityTargets::default());
        lan.handle.start();
        let view = wait_until(&lan.handle, |view| {
            view.ipv4.state == "unreachable" && view.ipv6_state.state == "unreachable"
        })
        .await;
        assert_eq!(view.reason.as_deref(), Some("lan"));
        assert_eq!(lan.adapter.adds(), 0);
        assert_eq!(lan.builder.builds(), 0);
        lan.handle.stop().await;
    }

    #[tokio::test]
    async fn wide_mapping_starts_and_stops() {
        let test = fixture(policy(true, true), targets());
        test.adapter.set_add(Ok(endpoint("203.0.113.20", 6881)));
        test.handle.start();
        let view = wait_until(&test.handle, |view| view.ipv4.state == "mapped").await;
        assert!(view.external_present);
        assert_eq!(view.ipv4.endpoint.as_deref(), Some("203.0.113.20:6881"));
        assert_eq!(test.adapter.adds(), 1);
        assert_eq!(test.builder.builds(), 1);

        test.handle.stop().await;
        assert_eq!(test.adapter.deletes(), 1);
        assert_eq!(test.handle.view().ipv4.state, "unknown");
        let stats = test.stats.snapshot();
        assert_eq!(stats.sessions_started, 1);
        assert_eq!(stats.sessions_stopped, 1);
        assert_eq!(test.metrics.snapshot().add_succeeded, 1);
        assert_eq!(test.metrics.snapshot().delete_succeeded, 1);
    }

    #[tokio::test]
    async fn no_gateway_and_refusal_are_unreachable() {
        let stats = Arc::new(ReachabilityStats::default());
        let empty = ReachabilityHandle::new(
            policy(true, true),
            targets(),
            FixtureBuilder::new(Vec::new()),
            stats.clone(),
            Arc::new(MappingMetrics::default()),
        );
        empty.start();
        let view = wait_until(&empty, |view| view.ipv4.state == "unreachable").await;
        assert_eq!(view.reason.as_deref(), None);
        assert_eq!(stats.snapshot().gateway_missing, 1);
        empty.stop().await;

        let refused = fixture(policy(true, true), targets());
        refused.adapter.set_add(Err(MappingError::Refused));
        refused.handle.start();
        wait_until(&refused.handle, |view| view.ipv4.state == "unreachable").await;
        let metrics = refused.metrics.snapshot();
        assert_eq!(metrics.upnp_attempted, 1);
        assert_eq!(metrics.upnp_failed, 1);
        assert_eq!(metrics.add_failed, 1);
        assert_eq!(metrics.conflicts, 0);
        refused.handle.stop().await;
    }

    #[tokio::test]
    async fn cgnat_or_symmetric_conflict_is_counted() {
        let test = fixture(policy(true, true), targets());
        test.adapter.set_add(Err(MappingError::Conflict));
        test.handle.start();
        wait_until(&test.handle, |view| view.ipv4.state == "unreachable").await;
        let metrics = test.metrics.snapshot();
        assert_eq!(metrics.conflicts, 1);
        assert_eq!(metrics.add_failed, 1);
        test.handle.stop().await;
    }

    #[tokio::test]
    async fn renewal_failure_degrades_to_unreachable() {
        let mut policy = policy(true, true);
        policy.renew = Duration::from_millis(30);
        let test = fixture(policy, targets());
        test.adapter.set_add(Ok(endpoint("203.0.113.20", 6881)));
        test.adapter.set_refresh(Err(MappingError::Timeout));
        test.handle.start();
        wait_until(&test.handle, |view| view.ipv4.state == "mapped").await;
        test.adapter.set_add(Err(MappingError::NoGateway));
        wait_until(&test.handle, |view| view.ipv4.state == "unreachable").await;
        let stats = test.stats.snapshot();
        assert!(stats.renewal_failures >= 1);
        assert!(stats.lease_losses >= 1);
        assert!(test.metrics.snapshot().renew_failed >= 1);
        assert_eq!(test.adapter.refreshes(), 1);
        test.handle.stop().await;
    }

    #[tokio::test]
    async fn external_address_change_updates_the_endpoint() {
        let mut policy = policy(true, true);
        policy.renew = Duration::from_millis(30);
        let test = fixture(policy, targets());
        test.adapter.set_add(Ok(endpoint("203.0.113.20", 6881)));
        test.adapter.set_refresh(Ok(endpoint("198.51.100.7", 6881)));
        test.handle.start();
        wait_until(&test.handle, |view| view.ipv4.state == "mapped").await;
        test.adapter.set_add(Ok(endpoint("198.51.100.7", 6881)));
        let view = wait_until(&test.handle, |view| {
            view.ipv4.endpoint.as_deref() == Some("198.51.100.7:6881")
        })
        .await;
        assert_eq!(view.ipv4.state, "mapped");
        assert_eq!(test.adapter.refreshes(), 1);
        assert_eq!(test.adapter.adds(), 2);
        assert!(test.stats.snapshot().external_changes >= 1);
        test.handle.stop().await;
    }

    #[tokio::test]
    async fn cleanup_deletes_and_reprobe_maps_again() {
        let test = fixture(policy(true, true), targets());
        test.adapter.set_add(Ok(endpoint("203.0.113.20", 6881)));
        test.handle.start();
        wait_until(&test.handle, |view| view.ipv4.state == "mapped").await;
        assert!(test.handle.cleanup());
        wait_until(&test.handle, |view| view.ipv4.state == "unknown").await;
        assert_eq!(test.adapter.deletes(), 1);
        assert!(test.handle.reprobe());
        wait_until(&test.handle, |view| view.ipv4.state == "mapped").await;
        assert_eq!(test.adapter.adds(), 2);
        assert_eq!(test.stats.snapshot().cleanups, 1);
        assert!(test.stats.snapshot().reprobes >= 1);
        test.handle.stop().await;
    }

    #[tokio::test]
    async fn counts_and_display_redact_addresses() {
        let test = fixture(policy(true, true), targets());
        test.adapter.set_add(Ok(endpoint("203.0.113.20", 6881)));
        test.handle.start();
        wait_until(&test.handle, |view| view.ipv4.state == "mapped").await;
        let rendered = format!("{}", test.handle.view());
        assert!(!rendered.contains("203.0.113.20"));
        assert!(!rendered.contains("192.168.1.10"));
        assert!(rendered.contains("present"));
        let stats = test.stats.snapshot();
        assert_eq!(stats.probes, 2);
        assert_eq!(stats.mapped, 1);
        assert!(serde_json::to_string(&test.handle.view())
            .unwrap()
            .contains("203.0.113.20"));
        test.handle.stop().await;
    }

    #[tokio::test]
    async fn ipv6_direct_is_preferred_without_mapping() {
        let mut policy = policy(true, true);
        policy.protocols = vec![MappingProtocol::Upnp];
        let test = fixture(policy, ReachabilityTargets::default());
        let stats = test.stats.clone();
        let direct: SocketAddr = "[2001:db8::1]:6881".parse().unwrap();
        let handle = ReachabilityHandle::new(
            test.handle.policy().clone(),
            ReachabilityTargets {
                ipv4: ProbeTarget::default(),
                ipv6: ProbeTarget {
                    direct: Some(direct),
                    listener: None,
                },
            },
            test.builder.clone(),
            test.stats.clone(),
            test.metrics.clone(),
        );
        handle.start();
        wait_until(&handle, |view| view.ipv6_state.state == "direct").await;
        assert_eq!(
            handle.view().ipv6_state.endpoint.as_deref(),
            Some("[2001:db8::1]:6881")
        );
        assert_eq!(stats.snapshot().direct, 1);
        handle.stop().await;
    }

    #[tokio::test]
    async fn slow_discovery_is_bounded_and_degrades_to_unreachable() {
        let stats = Arc::new(ReachabilityStats::default());
        let handle = ReachabilityHandle::new_with_discovery_timeout(
            policy(true, true),
            targets(),
            Arc::new(HangingBuilder),
            stats.clone(),
            Arc::new(MappingMetrics::default()),
            Duration::from_millis(30),
        );
        handle.start();
        let view = wait_until(&handle, |view| view.ipv4.state == "unreachable").await;
        assert_eq!(view.reason.as_deref(), None);
        assert_eq!(stats.snapshot().gateway_missing, 1);
        assert!(timeout(Duration::from_secs(1), handle.stop()).await.is_ok());
    }

    #[tokio::test]
    async fn dropping_the_handle_deletes_the_mapping() {
        let test = fixture(policy(true, true), targets());
        test.adapter.set_add(Ok(endpoint("203.0.113.20", 6881)));
        test.handle.start();
        wait_until(&test.handle, |view| view.ipv4.state == "mapped").await;
        let Fixture {
            handle, adapter, ..
        } = test;
        drop(handle);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if adapter.deletes() == 1 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "mapping was not deleted after the handle was dropped"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn restarting_creates_a_new_mapping_and_cleans_it_up() {
        let test = fixture(policy(true, true), targets());
        test.adapter.set_add(Ok(endpoint("203.0.113.20", 6881)));
        test.handle.start();
        wait_until(&test.handle, |view| view.ipv4.state == "mapped").await;
        let Fixture {
            handle,
            adapter,
            builder,
            metrics,
            ..
        } = test;
        drop(handle);
        let deadline = Instant::now() + Duration::from_secs(3);
        while adapter.deletes() < 1 {
            assert!(
                Instant::now() < deadline,
                "the first mapping was not deleted before the restart"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let restarted = ReachabilityHandle::new(
            policy(true, true),
            targets(),
            builder,
            Arc::new(ReachabilityStats::default()),
            metrics,
        );
        restarted.start();
        let view = wait_until(&restarted, |view| view.ipv4.state == "mapped").await;
        assert!(view.external_present);
        restarted.stop().await;
        assert_eq!(adapter.adds(), 2);
        assert_eq!(adapter.deletes(), 2);
    }

    #[test]
    fn address_classification_excludes_non_public_ranges() {
        let public = |address: &str| is_public_ipv4(address.parse().unwrap());
        let usable6 = |address: &str| usable_ipv6(address.parse().unwrap());

        assert!(public("8.8.8.8:6881"));
        assert!(!public("203.0.113.10:6881"));
        assert!(!public("100.127.255.254:6881"));
        assert!(!public("0.1.2.3:6881"));
        assert!(!public("192.0.0.1:6881"));
        assert!(!public("198.18.0.1:6881"));
        assert!(!public("198.19.255.255:6881"));
        assert!(!public("240.0.0.1:6881"));
        assert!(!public("255.255.255.255:6881"));

        assert!(usable6("[2001:4860:4860::8888]:6881"));
        assert!(!usable6("[fc00::1]:6881"));
        assert!(!usable6("[fd12:3456::1]:6881"));
        assert!(!usable6("[fe80::1]:6881"));
        assert!(!usable6("[2001:db8::1]:6881"));
        assert!(!usable6("[::ffff:8.8.8.8]:6881"));
    }
}
