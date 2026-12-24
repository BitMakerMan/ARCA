use crate::config::SharingConfig;
use crate::discovery::dht::AnnounceInput;
use crate::discovery::pipeline::LiveDiscovery;
use crate::discovery::stats::DiscoveryStats;
use crate::discovery::Endpoint;
use anyhow::Result;
use async_trait::async_trait;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::debug;

#[async_trait]
pub trait EndpointSource: Send + Sync {
    async fn endpoints(&self, swarm_key: &[u8; 20]) -> Result<Vec<Endpoint>>;
}

#[derive(Debug, Clone, Default)]
pub struct StaticEndpoints {
    endpoints: Vec<Endpoint>,
}

impl StaticEndpoints {
    pub fn new(endpoints: Vec<Endpoint>) -> Self {
        Self { endpoints }
    }

    pub fn empty() -> Self {
        Self::default()
    }
}

#[async_trait]
impl EndpointSource for StaticEndpoints {
    async fn endpoints(&self, _swarm_key: &[u8; 20]) -> Result<Vec<Endpoint>> {
        Ok(self.endpoints.clone())
    }
}

/// Static endpoints (usually for an explicit peer) merged with an optional
/// live discovery source. Static entries are returned first so an operator can
/// bootstrap interoperability even when live discovery is unavailable.
pub struct CombinedEndpoints {
    pub static_peers: StaticEndpoints,
    pub live: Option<LiveEndpoints>,
}

impl CombinedEndpoints {
    pub fn new(static_peers: StaticEndpoints, live: Option<LiveEndpoints>) -> Self {
        Self { static_peers, live }
    }
}

#[async_trait]
impl EndpointSource for CombinedEndpoints {
    async fn endpoints(&self, swarm_key: &[u8; 20]) -> Result<Vec<Endpoint>> {
        let mut out = self.static_peers.endpoints(swarm_key).await?;
        if let Some(live) = &self.live {
            if let Ok(mut found) = live.endpoints(swarm_key).await {
                out.append(&mut found);
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnounceRefusal {
    NotSeedSession,
    NotVerified,
    ModeNotWide,
    NoListenerPort,
    Cooldown,
}

impl AnnounceRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotSeedSession => "not_seed",
            Self::NotVerified => "not_verified",
            Self::ModeNotWide => "mode_not_wide",
            Self::NoListenerPort => "no_listener_port",
            Self::Cooldown => "cooldown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnounceDecision {
    Allowed(AnnounceInput),
    Refused(AnnounceRefusal),
}

impl AnnounceDecision {
    pub fn input(self) -> AnnounceInput {
        match self {
            Self::Allowed(input) => input,
            Self::Refused(_) => AnnounceInput::lookup(),
        }
    }

    pub fn outcome_label(self) -> &'static str {
        match self {
            Self::Allowed(_) => "allowed",
            Self::Refused(_) => "refused",
        }
    }

    pub fn reason_label(self) -> &'static str {
        match self {
            Self::Allowed(_) => "all_gates",
            Self::Refused(reason) => reason.as_str(),
        }
    }
}

/// Session-aware announce permission for the live DHT provider. It carries the
/// shared intent (seed vs download), the trust/verification decision, the
/// mode permission (explicit `wide` only), the effective listener port, and
/// the announce cooldown interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionAnnounce {
    seed_session: bool,
    verified: bool,
    mode_allows: bool,
    listener_port: u16,
    interval: Duration,
}

impl SessionAnnounce {
    pub fn lookup(interval: Duration) -> Self {
        Self::new(false, false, false, None, interval)
    }

    pub fn new(
        seed_session: bool,
        verified: bool,
        mode_allows: bool,
        listener_port: Option<u16>,
        interval: Duration,
    ) -> Self {
        Self {
            seed_session,
            verified,
            mode_allows,
            listener_port: listener_port.filter(|port| *port != 0).unwrap_or(0),
            interval: interval.max(Duration::from_secs(1)),
        }
    }

    pub fn input(&self) -> AnnounceInput {
        AnnounceInput::for_session(
            self.seed_session,
            self.verified,
            self.mode_allows,
            Some(self.listener_port),
        )
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    fn static_refusal(&self) -> Option<AnnounceRefusal> {
        if !self.seed_session {
            return Some(AnnounceRefusal::NotSeedSession);
        }
        if !self.verified {
            return Some(AnnounceRefusal::NotVerified);
        }
        if !self.mode_allows {
            return Some(AnnounceRefusal::ModeNotWide);
        }
        if self.listener_port == 0 {
            return Some(AnnounceRefusal::NoListenerPort);
        }
        None
    }
}

struct AnnounceThrottle {
    session: SessionAnnounce,
    last_attempt: Mutex<Option<Instant>>,
}

impl AnnounceThrottle {
    fn new(session: SessionAnnounce) -> Self {
        Self {
            session,
            last_attempt: Mutex::new(None),
        }
    }

    /// Decide whether this lookup may announce. The cooldown is consumed when
    /// an announce is allowed, before the network result is known, so failed
    /// attempts cannot hot-loop on every discovery refresh.
    fn decide_at(&self, now: Instant) -> AnnounceDecision {
        if let Some(reason) = self.session.static_refusal() {
            return AnnounceDecision::Refused(reason);
        }
        let mut last = self
            .last_attempt
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(previous) = *last {
            if now.saturating_duration_since(previous) < self.session.interval {
                return AnnounceDecision::Refused(AnnounceRefusal::Cooldown);
            }
        }
        *last = Some(now);
        AnnounceDecision::Allowed(self.session.input())
    }
}

pub struct LiveEndpoints {
    sharing: SharingConfig,
    discovery: LiveDiscovery,
    announce: AnnounceThrottle,
}

impl LiveEndpoints {
    pub fn from_config(sharing: &SharingConfig) -> Result<Option<Self>> {
        Self::from_config_with_stats(sharing, DiscoveryStats::default())
    }

    pub fn from_config_with_stats(
        sharing: &SharingConfig,
        stats: DiscoveryStats,
    ) -> Result<Option<Self>> {
        let session = SessionAnnounce::lookup(sharing.discovery.dht.announce_interval());
        Self::from_config_with_stats_and_session(sharing, stats, session)
    }

    pub fn from_config_with_stats_and_session(
        sharing: &SharingConfig,
        stats: DiscoveryStats,
        announce: SessionAnnounce,
    ) -> Result<Option<Self>> {
        let discovery = match LiveDiscovery::from_config_with_stats(sharing, stats)? {
            Some(discovery) => discovery,
            None => return Ok(None),
        };
        Ok(Some(Self {
            sharing: sharing.clone(),
            discovery,
            announce: AnnounceThrottle::new(announce),
        }))
    }
}

#[async_trait]
impl EndpointSource for LiveEndpoints {
    async fn endpoints(&self, swarm_key: &[u8; 20]) -> Result<Vec<Endpoint>> {
        let decision = self.announce.decide_at(Instant::now());
        debug!(
            outcome = decision.outcome_label(),
            reason = decision.reason_label(),
            "DHT announce gate decision"
        );
        let result = self
            .discovery
            .lookup(&self.sharing, swarm_key, decision.input())
            .await;
        Ok(result.peers.endpoints())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(
        seed_session: bool,
        verified: bool,
        mode_allows: bool,
        port: Option<u16>,
    ) -> SessionAnnounce {
        SessionAnnounce::new(
            seed_session,
            verified,
            mode_allows,
            port,
            Duration::from_secs(900),
        )
    }

    #[test]
    fn all_gates_allow_announce_and_each_failed_gate_refuses() {
        let allowed = AnnounceThrottle::new(session(true, true, true, Some(6881)));
        let now = Instant::now();
        assert_eq!(
            allowed.decide_at(now),
            AnnounceDecision::Allowed(AnnounceInput {
                shared: true,
                verified: true,
                mode_allows: true,
                local_port: 6881,
            })
        );

        let cases = [
            (
                session(false, true, true, Some(6881)),
                AnnounceRefusal::NotSeedSession,
            ),
            (
                session(true, false, true, Some(6881)),
                AnnounceRefusal::NotVerified,
            ),
            (
                session(true, true, false, Some(6881)),
                AnnounceRefusal::ModeNotWide,
            ),
            (
                session(true, true, true, None),
                AnnounceRefusal::NoListenerPort,
            ),
            (
                session(true, true, true, Some(0)),
                AnnounceRefusal::NoListenerPort,
            ),
        ];
        for (session, refusal) in cases {
            let throttle = AnnounceThrottle::new(session);
            let decision = throttle.decide_at(now);
            assert_eq!(decision, AnnounceDecision::Refused(refusal));
            assert_eq!(decision.input().announce_port(), None);
        }
    }

    #[test]
    fn startup_and_download_only_lookups_never_announce() {
        let throttle = AnnounceThrottle::new(SessionAnnounce::lookup(Duration::from_secs(900)));
        assert_eq!(
            throttle.decide_at(Instant::now()),
            AnnounceDecision::Refused(AnnounceRefusal::NotSeedSession)
        );
        assert_eq!(AnnounceInput::lookup().announce_port(), None);
    }

    #[test]
    fn cooldown_bounds_announce_frequency_across_refreshes() {
        let throttle = AnnounceThrottle::new(session(true, true, true, Some(6881)));
        let start = Instant::now();
        assert!(matches!(
            throttle.decide_at(start),
            AnnounceDecision::Allowed(_)
        ));
        assert_eq!(
            throttle.decide_at(start + Duration::from_secs(899)),
            AnnounceDecision::Refused(AnnounceRefusal::Cooldown)
        );
        assert!(matches!(
            throttle.decide_at(start + Duration::from_secs(900)),
            AnnounceDecision::Allowed(_)
        ));
        assert_eq!(
            throttle.decide_at(start + Duration::from_secs(1799)),
            AnnounceDecision::Refused(AnnounceRefusal::Cooldown)
        );
        assert!(matches!(
            throttle.decide_at(start + Duration::from_secs(1800)),
            AnnounceDecision::Allowed(_)
        ));
    }

    #[test]
    fn allowed_attempt_consumes_cooldown_before_the_network_result() {
        let throttle = AnnounceThrottle::new(session(true, true, true, Some(6881)));
        let start = Instant::now();
        let _first = throttle.decide_at(start);
        // Even if the first lookup failed, the next refresh stays refused.
        assert_eq!(
            throttle.decide_at(start + Duration::from_secs(60)),
            AnnounceDecision::Refused(AnnounceRefusal::Cooldown)
        );
    }

    #[test]
    fn deny_order_is_static_and_counts_only() {
        let static_reasons = [
            AnnounceRefusal::NotSeedSession,
            AnnounceRefusal::NotVerified,
            AnnounceRefusal::ModeNotWide,
            AnnounceRefusal::NoListenerPort,
            AnnounceRefusal::Cooldown,
        ]
        .map(AnnounceRefusal::as_str);
        assert_eq!(
            static_reasons,
            [
                "not_seed",
                "not_verified",
                "mode_not_wide",
                "no_listener_port",
                "cooldown"
            ]
        );
        let decision = AnnounceDecision::Refused(AnnounceRefusal::Cooldown);
        assert_eq!(decision.outcome_label(), "refused");
        assert_eq!(decision.reason_label(), "cooldown");
        let rendered = format!("{decision:?}");
        assert!(!rendered.contains("203.0.113"));
        assert!(!rendered.contains("swarm"));
    }
}
