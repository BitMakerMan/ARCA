use super::mapping::{
    AttemptLimit, AttemptLimiter, Listener, MappedService, MappingManager, RENEW_LEASE,
};
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

pub const DEFAULT_REFRESH: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AddressFamily {
    Ipv4,
    Ipv6,
}

impl AddressFamily {
    pub fn of(addr: SocketAddr) -> Self {
        match addr.ip() {
            IpAddr::V4(_) => Self::Ipv4,
            IpAddr::V6(_) => Self::Ipv6,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReachabilityState {
    Unknown,
    Direct,
    Mapped,
    Unreachable,
    HolePunched,
}

impl ReachabilityState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Direct => "direct",
            Self::Mapped => "mapped",
            Self::Unreachable => "unreachable",
            Self::HolePunched => "hole-punched",
        }
    }

    pub fn is_reachable(self) -> bool {
        matches!(self, Self::Direct | Self::Mapped | Self::HolePunched)
    }

    pub fn is_reserved(self) -> bool {
        matches!(self, Self::HolePunched)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeTrigger {
    Start,
    RenewalFailure,
    ExternalAddressChange,
    LeaseLost,
    Explicit,
    Periodic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProbeTarget {
    pub direct: Option<SocketAddr>,
    pub listener: Option<Listener>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    Probed(ReachabilityState),
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewOutcome {
    NoMapping,
    NotDue,
    Renewed,
    ExternalChanged,
    LeaseLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReachabilityConfig {
    pub refresh: Duration,
    pub renew: Duration,
    pub probe_limit: AttemptLimit,
}

impl Default for ReachabilityConfig {
    fn default() -> Self {
        Self {
            refresh: DEFAULT_REFRESH,
            renew: RENEW_LEASE,
            probe_limit: AttemptLimit::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReachabilityStatus {
    pub family: AddressFamily,
    pub state: ReachabilityState,
    pub endpoint: Option<SocketAddr>,
    pub has_mapping: bool,
}

impl fmt::Display for ReachabilityStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let endpoint = if self.endpoint.is_some() {
            "present"
        } else {
            "none"
        };
        write!(
            f,
            "{}: {} (endpoint: {}, mapping: {})",
            self.family.as_str(),
            self.state.as_str(),
            endpoint,
            if self.has_mapping { "yes" } else { "no" }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReachabilitySummary {
    pub ipv4: ReachabilityStatus,
    pub ipv6: ReachabilityStatus,
}

impl fmt::Display for ReachabilitySummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}; {}", self.ipv4, self.ipv6)
    }
}

struct FamilyReachability {
    state: ReachabilityState,
    endpoint: Option<SocketAddr>,
    external: Option<SocketAddr>,
    target: ProbeTarget,
    mapping: Option<MappedService>,
    last_probe: Option<Instant>,
    limiter: AttemptLimiter,
}

impl FamilyReachability {
    fn new(limit: AttemptLimit) -> Self {
        Self {
            state: ReachabilityState::Unknown,
            endpoint: None,
            external: None,
            target: ProbeTarget {
                direct: None,
                listener: None,
            },
            mapping: None,
            last_probe: None,
            limiter: AttemptLimiter::new(limit),
        }
    }

    fn record(&mut self, state: ReachabilityState, endpoint: Option<SocketAddr>, now: Instant) {
        self.state = state;
        self.endpoint = endpoint;
        self.external = endpoint;
        self.last_probe = Some(now);
    }

    fn demote(&mut self) {
        self.state = ReachabilityState::Unknown;
        self.endpoint = None;
        self.external = None;
        self.mapping = None;
    }
}

pub struct ReachabilityTracker {
    mapping: MappingManager,
    config: ReachabilityConfig,
    ipv4: FamilyReachability,
    ipv6: FamilyReachability,
}

impl ReachabilityTracker {
    pub fn new(mapping: MappingManager, config: ReachabilityConfig) -> Self {
        Self {
            mapping,
            config,
            ipv4: FamilyReachability::new(config.probe_limit),
            ipv6: FamilyReachability::new(config.probe_limit),
        }
    }

    fn family_state(&self, family: AddressFamily) -> &FamilyReachability {
        match family {
            AddressFamily::Ipv4 => &self.ipv4,
            AddressFamily::Ipv6 => &self.ipv6,
        }
    }

    fn family_state_mut(&mut self, family: AddressFamily) -> &mut FamilyReachability {
        match family {
            AddressFamily::Ipv4 => &mut self.ipv4,
            AddressFamily::Ipv6 => &mut self.ipv6,
        }
    }

    pub fn state(&self, family: AddressFamily) -> ReachabilityState {
        self.family_state(family).state
    }

    pub fn endpoint(&self, family: AddressFamily) -> Option<SocketAddr> {
        let family_state = self.family_state(family);
        match family_state.state {
            ReachabilityState::Direct | ReachabilityState::Mapped => family_state.endpoint,
            _ => None,
        }
    }

    pub fn mapped_endpoint(&self, family: AddressFamily) -> Option<SocketAddr> {
        let family_state = self.family_state(family);
        if family_state.state == ReachabilityState::Mapped {
            family_state.endpoint
        } else {
            None
        }
    }

    pub fn observed_external(&self, family: AddressFamily) -> Option<SocketAddr> {
        let family_state = self.family_state(family);
        if family_state.state == ReachabilityState::Mapped {
            family_state.external
        } else {
            None
        }
    }

    pub fn status_for(&self, family: AddressFamily) -> ReachabilityStatus {
        let family_state = self.family_state(family);
        ReachabilityStatus {
            family,
            state: family_state.state,
            endpoint: family_state.endpoint,
            has_mapping: family_state.mapping.is_some(),
        }
    }

    pub fn status(&self) -> ReachabilitySummary {
        ReachabilitySummary {
            ipv4: self.status_for(AddressFamily::Ipv4),
            ipv6: self.status_for(AddressFamily::Ipv6),
        }
    }

    pub async fn start(
        &mut self,
        family: AddressFamily,
        now: Instant,
        target: ProbeTarget,
    ) -> ProbeOutcome {
        self.family_state_mut(family).target = target;
        if !self.allow_probe(family, ProbeTrigger::Start, now) {
            return ProbeOutcome::Skipped;
        }
        let state = self.run_probe(family, now, target).await;
        ProbeOutcome::Probed(state)
    }

    pub async fn reprobe(
        &mut self,
        family: AddressFamily,
        trigger: ProbeTrigger,
        now: Instant,
    ) -> ProbeOutcome {
        if !self.allow_probe(family, trigger, now) {
            return ProbeOutcome::Skipped;
        }
        let target = self.family_state(family).target;
        let mapped = self.family_state(family).mapping.is_some();
        if trigger == ProbeTrigger::Periodic && mapped {
            self.family_state_mut(family).last_probe = Some(now);
            return ProbeOutcome::Probed(self.family_state(family).state);
        }
        let state = self.run_probe(family, now, target).await;
        ProbeOutcome::Probed(state)
    }

    pub async fn renew(&mut self, now: Instant) -> RenewOutcome {
        let Some(family) = self.mapped_family() else {
            return RenewOutcome::NoMapping;
        };
        let (needs, expired) = {
            let family_state = self.family_state(family);
            match family_state.mapping.as_ref() {
                Some(service) => (
                    now >= service.created_at() + self.config.renew,
                    service.is_expired(now),
                ),
                None => (false, false),
            }
        };
        if !needs && !expired {
            return RenewOutcome::NotDue;
        }
        if expired {
            self.drop_mapping(family).await;
            self.family_state_mut(family).demote();
            let _ = self.reprobe(family, ProbeTrigger::LeaseLost, now).await;
            return RenewOutcome::LeaseLost;
        }
        let mut service = match self.family_state_mut(family).mapping.take() {
            Some(service) => service,
            None => return RenewOutcome::NoMapping,
        };
        let previous = service.endpoint();
        match service.renew().await {
            Ok(()) => {
                let current = service.endpoint();
                if current != previous {
                    let _ = service.delete().await;
                    self.family_state_mut(family).demote();
                    let _ = self
                        .reprobe(family, ProbeTrigger::ExternalAddressChange, now)
                        .await;
                    RenewOutcome::ExternalChanged
                } else {
                    let family_state = self.family_state_mut(family);
                    family_state.mapping = Some(service);
                    family_state.record(ReachabilityState::Mapped, Some(current), now);
                    RenewOutcome::Renewed
                }
            }
            Err(_) => {
                let _ = service.delete().await;
                self.family_state_mut(family).demote();
                let _ = self
                    .reprobe(family, ProbeTrigger::RenewalFailure, now)
                    .await;
                RenewOutcome::LeaseLost
            }
        }
    }

    pub async fn stop(&mut self, now: Instant) {
        for family in [AddressFamily::Ipv4, AddressFamily::Ipv6] {
            self.drop_mapping(family).await;
            let family_state = self.family_state_mut(family);
            family_state.demote();
            family_state.last_probe = Some(now);
            family_state.target = ProbeTarget {
                direct: None,
                listener: None,
            };
        }
    }

    fn mapped_family(&self) -> Option<AddressFamily> {
        [AddressFamily::Ipv4, AddressFamily::Ipv6]
            .into_iter()
            .find(|family| self.family_state(*family).mapping.is_some())
    }

    fn allow_probe(&self, family: AddressFamily, trigger: ProbeTrigger, now: Instant) -> bool {
        let family_state = self.family_state(family);
        if trigger == ProbeTrigger::Periodic
            && family_state
                .last_probe
                .is_some_and(|last| now.saturating_duration_since(last) < self.config.refresh)
        {
            return false;
        }
        family_state.limiter.allow(now)
    }

    async fn drop_mapping(&mut self, family: AddressFamily) {
        let service = self.family_state_mut(family).mapping.take();
        if let Some(service) = service {
            let _ = service.delete().await;
        }
    }

    async fn run_probe(
        &mut self,
        family: AddressFamily,
        now: Instant,
        target: ProbeTarget,
    ) -> ReachabilityState {
        if let Some(direct) = target.direct.filter(|addr| usable_direct(family, *addr)) {
            self.drop_mapping(family).await;
            self.family_state_mut(family)
                .record(ReachabilityState::Direct, Some(direct), now);
            return ReachabilityState::Direct;
        }
        if family == AddressFamily::Ipv6 {
            self.drop_mapping(family).await;
            self.family_state_mut(family)
                .record(ReachabilityState::Unreachable, None, now);
            return ReachabilityState::Unreachable;
        }
        match target.listener {
            Some(listener) if AddressFamily::of(listener.addr) == AddressFamily::Ipv4 => {
                self.drop_mapping(family).await;
                match self.mapping.map(listener).await {
                    Ok(service) => {
                        let endpoint = service.endpoint();
                        let family_state = self.family_state_mut(family);
                        family_state.mapping = Some(service);
                        family_state.record(ReachabilityState::Mapped, Some(endpoint), now);
                        ReachabilityState::Mapped
                    }
                    Err(_) => {
                        self.family_state_mut(family).record(
                            ReachabilityState::Unreachable,
                            None,
                            now,
                        );
                        ReachabilityState::Unreachable
                    }
                }
            }
            _ => {
                self.drop_mapping(family).await;
                self.family_state_mut(family)
                    .record(ReachabilityState::Unreachable, None, now);
                ReachabilityState::Unreachable
            }
        }
    }
}

fn usable_direct(family: AddressFamily, addr: SocketAddr) -> bool {
    match (family, addr.ip()) {
        (AddressFamily::Ipv6, IpAddr::V6(ip)) => {
            !ip.is_unspecified() && !ip.is_multicast() && !ip.is_loopback()
        }
        (AddressFamily::Ipv4, IpAddr::V4(ip)) => {
            !ip.is_unspecified()
                && !ip.is_multicast()
                && !ip.is_loopback()
                && !ip.is_private()
                && !ip.is_link_local()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::reachability::mapping::{
        MappedEndpoint, Mapping, MappingConfig, MappingError, MappingProtocol, PortProtocol,
        ProtocolAdapter, DEFAULT_LEASE, RENEW_LEASE,
    };
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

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
        fn new(
            add: Result<MappedEndpoint, MappingError>,
            refresh: Result<MappedEndpoint, MappingError>,
        ) -> Arc<Self> {
            Arc::new(Self {
                protocol: MappingProtocol::Upnp,
                adds: AtomicUsize::new(0),
                refreshes: AtomicUsize::new(0),
                deletes: AtomicUsize::new(0),
                state: Mutex::new(FakeState { add, refresh }),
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

    fn endpoint(ip: &str, port: u16, lease: Duration) -> MappedEndpoint {
        MappedEndpoint {
            external: format!("{ip}:{port}").parse().unwrap(),
            lease,
        }
    }

    fn listener() -> Listener {
        Listener::new("192.168.1.10:6881".parse().unwrap(), PortProtocol::Tcp)
    }

    fn v6_listener() -> Listener {
        Listener::new("[2001:db8::2]:6881".parse().unwrap(), PortProtocol::Tcp)
    }

    fn target(direct: Option<SocketAddr>, listener: Option<Listener>) -> ProbeTarget {
        ProbeTarget { direct, listener }
    }

    fn tracker(adapter: Arc<FakeAdapter>, config: ReachabilityConfig) -> ReachabilityTracker {
        let manager = MappingManager::new(
            MappingConfig {
                protocols: vec![adapter.protocol],
                ..MappingConfig::default()
            },
            vec![adapter],
        );
        ReachabilityTracker::new(manager, config)
    }

    #[test]
    fn hole_punched_is_reserved() {
        assert!(ReachabilityState::HolePunched.is_reserved());
        assert!(ReachabilityState::HolePunched.is_reachable());
        assert!(!ReachabilityState::Mapped.is_reserved());
        assert!(ReachabilityState::Direct.is_reachable());
        assert!(!ReachabilityState::Unreachable.is_reachable());
    }

    #[tokio::test]
    async fn ipv4_maps_and_exposes_the_mapped_endpoint() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        let outcome = tracker
            .start(
                AddressFamily::Ipv4,
                Instant::now(),
                target(None, Some(listener())),
            )
            .await;
        assert_eq!(outcome, ProbeOutcome::Probed(ReachabilityState::Mapped));
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Mapped
        );
        assert_eq!(
            tracker.mapped_endpoint(AddressFamily::Ipv4),
            Some("203.0.113.20:6881".parse().unwrap())
        );
        assert_eq!(adapter.adds(), 1);
    }

    #[tokio::test]
    async fn mapping_failure_falls_back_to_unreachable() {
        let adapter = FakeAdapter::new(
            Err(MappingError::NoGateway),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        let outcome = tracker
            .start(
                AddressFamily::Ipv4,
                Instant::now(),
                target(None, Some(listener())),
            )
            .await;
        assert_eq!(
            outcome,
            ProbeOutcome::Probed(ReachabilityState::Unreachable)
        );
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Unreachable
        );
        assert_eq!(tracker.mapped_endpoint(AddressFamily::Ipv4), None);
        assert_eq!(adapter.adds(), 1);
    }

    #[tokio::test]
    async fn ipv6_prefers_direct_and_never_maps() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        let direct: SocketAddr = "[2001:db8::1]:6881".parse().unwrap();
        let outcome = tracker
            .start(
                AddressFamily::Ipv6,
                Instant::now(),
                target(Some(direct), Some(v6_listener())),
            )
            .await;
        assert_eq!(outcome, ProbeOutcome::Probed(ReachabilityState::Direct));
        assert_eq!(
            tracker.state(AddressFamily::Ipv6),
            ReachabilityState::Direct
        );
        assert_eq!(tracker.endpoint(AddressFamily::Ipv6), Some(direct));
        assert_eq!(adapter.adds(), 0);
    }

    #[tokio::test]
    async fn ipv6_without_a_usable_direct_address_is_unreachable_and_not_mapped() {
        let adapter = FakeAdapter::new(Err(MappingError::NoGateway), Err(MappingError::NoGateway));
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        let outcome = tracker
            .start(
                AddressFamily::Ipv6,
                Instant::now(),
                target(None, Some(v6_listener())),
            )
            .await;
        assert_eq!(
            outcome,
            ProbeOutcome::Probed(ReachabilityState::Unreachable)
        );
        let loopback: SocketAddr = "[::1]:6881".parse().unwrap();
        let outcome = tracker
            .start(
                AddressFamily::Ipv6,
                Instant::now(),
                target(Some(loopback), Some(v6_listener())),
            )
            .await;
        assert_eq!(
            outcome,
            ProbeOutcome::Probed(ReachabilityState::Unreachable)
        );
        assert_eq!(adapter.adds(), 0);
    }

    #[tokio::test]
    async fn public_ipv4_is_direct_without_mapping() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        let direct: SocketAddr = "203.0.113.9:6881".parse().unwrap();
        let outcome = tracker
            .start(
                AddressFamily::Ipv4,
                Instant::now(),
                target(Some(direct), Some(listener())),
            )
            .await;
        assert_eq!(outcome, ProbeOutcome::Probed(ReachabilityState::Direct));
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Direct
        );
        assert_eq!(adapter.adds(), 0);
    }

    #[tokio::test]
    async fn renewal_failure_downgrades_and_reprobes() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        tracker
            .start(
                AddressFamily::Ipv4,
                Instant::now(),
                target(None, Some(listener())),
            )
            .await;
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Mapped
        );
        adapter.set_refresh(Err(MappingError::Timeout));
        adapter.set_add(Err(MappingError::NoGateway));
        let later = Instant::now() + RENEW_LEASE + Duration::from_secs(1);
        let outcome = tracker.renew(later).await;
        assert_eq!(outcome, RenewOutcome::LeaseLost);
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Unreachable
        );
        assert_eq!(adapter.refreshes(), 1);
        assert_eq!(adapter.adds(), 2);
    }

    #[tokio::test]
    async fn expired_mapping_is_treated_as_a_lease_loss() {
        let short = Duration::from_millis(20);
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, short)),
            Ok(endpoint("203.0.113.20", 6881, short)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        tracker
            .start(
                AddressFamily::Ipv4,
                Instant::now(),
                target(None, Some(listener())),
            )
            .await;
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Mapped
        );
        tokio::time::sleep(Duration::from_millis(60)).await;
        adapter.set_add(Err(MappingError::NoGateway));
        let outcome = tracker.renew(Instant::now()).await;
        assert_eq!(outcome, RenewOutcome::LeaseLost);
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Unreachable
        );
        assert_eq!(adapter.refreshes(), 0);
        assert_eq!(adapter.adds(), 2);
    }

    #[tokio::test]
    async fn external_address_change_downgrades_and_reprobes() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("198.51.100.7", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        tracker
            .start(
                AddressFamily::Ipv4,
                Instant::now(),
                target(None, Some(listener())),
            )
            .await;
        assert_eq!(
            tracker.mapped_endpoint(AddressFamily::Ipv4),
            Some("203.0.113.20:6881".parse().unwrap())
        );
        adapter.set_add(Ok(endpoint("198.51.100.7", 6881, DEFAULT_LEASE)));
        let later = Instant::now() + RENEW_LEASE + Duration::from_secs(1);
        let outcome = tracker.renew(later).await;
        assert_eq!(outcome, RenewOutcome::ExternalChanged);
        assert_eq!(
            tracker.mapped_endpoint(AddressFamily::Ipv4),
            Some("198.51.100.7:6881".parse().unwrap())
        );
        assert_eq!(adapter.refreshes(), 1);
        assert_eq!(adapter.adds(), 2);
    }

    #[tokio::test]
    async fn renewal_before_half_the_lease_is_not_due() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        tracker
            .start(
                AddressFamily::Ipv4,
                Instant::now(),
                target(None, Some(listener())),
            )
            .await;
        let outcome = tracker.renew(Instant::now()).await;
        assert_eq!(outcome, RenewOutcome::NotDue);
        assert_eq!(adapter.refreshes(), 0);
    }

    #[tokio::test]
    async fn periodic_checks_are_bounded_and_do_not_churn_mappings() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        let start = Instant::now();
        tracker
            .start(AddressFamily::Ipv4, start, target(None, Some(listener())))
            .await;
        assert_eq!(
            tracker
                .reprobe(
                    AddressFamily::Ipv4,
                    ProbeTrigger::Periodic,
                    start + Duration::from_secs(599)
                )
                .await,
            ProbeOutcome::Skipped
        );
        assert_eq!(
            tracker
                .reprobe(
                    AddressFamily::Ipv4,
                    ProbeTrigger::Periodic,
                    start + DEFAULT_REFRESH
                )
                .await,
            ProbeOutcome::Probed(ReachabilityState::Mapped)
        );
        assert_eq!(adapter.adds(), 1);
        assert_eq!(adapter.deletes(), 0);
    }

    #[tokio::test]
    async fn repeated_reprobes_are_rate_limited() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let config = ReachabilityConfig {
            probe_limit: AttemptLimit {
                max_attempts: 1,
                window: Duration::from_secs(60),
            },
            ..ReachabilityConfig::default()
        };
        let mut tracker = tracker(adapter.clone(), config);
        let start = Instant::now();
        tracker
            .start(AddressFamily::Ipv4, start, target(None, Some(listener())))
            .await;
        assert_eq!(
            tracker
                .reprobe(
                    AddressFamily::Ipv4,
                    ProbeTrigger::Explicit,
                    start + Duration::from_secs(1)
                )
                .await,
            ProbeOutcome::Skipped
        );
        assert_eq!(adapter.adds(), 1);
        assert_eq!(
            tracker
                .reprobe(
                    AddressFamily::Ipv4,
                    ProbeTrigger::Explicit,
                    start + Duration::from_secs(61)
                )
                .await,
            ProbeOutcome::Probed(ReachabilityState::Mapped)
        );
        assert_eq!(adapter.adds(), 2);
    }

    #[tokio::test]
    async fn families_are_independent_and_display_redacts_addresses() {
        let adapter = FakeAdapter::new(Err(MappingError::NoGateway), Err(MappingError::NoGateway));
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        let now = Instant::now();
        tracker
            .start(AddressFamily::Ipv4, now, target(None, Some(listener())))
            .await;
        let direct: SocketAddr = "[2001:db8::1]:6881".parse().unwrap();
        tracker
            .start(
                AddressFamily::Ipv6,
                now,
                target(Some(direct), Some(v6_listener())),
            )
            .await;
        let summary = tracker.status();
        assert_eq!(summary.ipv4.state, ReachabilityState::Unreachable);
        assert_eq!(summary.ipv6.state, ReachabilityState::Direct);
        let rendered = format!("{summary}");
        assert!(!rendered.contains("2001:db8"));
        assert!(!rendered.contains("192.168"));
        let debug = format!("{summary:?}");
        assert!(debug.contains("2001:db8"));
    }

    #[tokio::test]
    async fn repeated_renewal_failures_are_bounded() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let config = ReachabilityConfig {
            renew: Duration::from_secs(1),
            probe_limit: AttemptLimit {
                max_attempts: 2,
                window: Duration::from_secs(60),
            },
            ..ReachabilityConfig::default()
        };
        let mut tracker = tracker(adapter.clone(), config);
        let start = Instant::now();
        tracker
            .start(AddressFamily::Ipv4, start, target(None, Some(listener())))
            .await;
        adapter.set_refresh(Err(MappingError::Timeout));
        assert_eq!(
            tracker.renew(start + Duration::from_secs(2)).await,
            RenewOutcome::LeaseLost
        );
        assert_eq!(
            tracker.renew(start + Duration::from_secs(3)).await,
            RenewOutcome::LeaseLost
        );
        assert_eq!(
            tracker.renew(start + Duration::from_secs(4)).await,
            RenewOutcome::NoMapping
        );
        assert_eq!(adapter.adds(), 2);
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Unknown
        );
        assert!(adapter.refreshes() >= 2);
    }

    #[tokio::test]
    async fn stop_deletes_the_mapping_and_clears_state() {
        let adapter = FakeAdapter::new(
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
            Ok(endpoint("203.0.113.20", 6881, DEFAULT_LEASE)),
        );
        let mut tracker = tracker(adapter.clone(), ReachabilityConfig::default());
        tracker
            .start(
                AddressFamily::Ipv4,
                Instant::now(),
                target(None, Some(listener())),
            )
            .await;
        tracker.stop(Instant::now()).await;
        assert_eq!(adapter.deletes(), 1);
        assert_eq!(
            tracker.state(AddressFamily::Ipv4),
            ReachabilityState::Unknown
        );
        assert_eq!(tracker.endpoint(AddressFamily::Ipv4), None);
    }
}
