use super::dht::{bootstrap_plan, AnnounceInput, DhtDiscovery, DhtLookupResult};
use super::dns::{resolve_seed_with_resolver, HickorySeedResolver, SeedResolver};
use super::peer_set::PeerSet;
use super::pex::{exchange_with_peer, PEX_EXCHANGE_TIMEOUT};
use super::stats::{DiscoveryStats, DiscoveryStatsSnapshot};
use super::{normalize_endpoints, Endpoint, Source};
use crate::config::SharingConfig;
use anyhow::Result;
use async_trait::async_trait;
use std::time::{Duration, Instant};
use tokio::time::{timeout_at, Instant as TokioInstant};
use tracing::{debug, info, warn};

pub const DISCOVERY_DEADLINE: Duration = Duration::from_secs(30);
pub const PEX_CONNECT_LIMIT: usize = 4;
pub const ARCA_PEX_PEER_ID: [u8; 20] = *b"-AR0001-ARCA-PEX----";

#[async_trait]
pub trait DhtSource: Send + Sync {
    async fn discover(
        &self,
        sharing: &SharingConfig,
        seed_endpoints: &[Endpoint],
        swarm_key: &[u8; 20],
        announce: AnnounceInput,
    ) -> Result<DhtLookupResult>;
}

#[async_trait]
pub trait PexExchange: Send + Sync {
    async fn exchange(
        &self,
        info_hash: &[u8; 20],
        peers: &[Endpoint],
        max_peers: usize,
        budget: Duration,
    ) -> Vec<Endpoint>;
}

pub struct LiveDhtSource {
    discovery: tokio::sync::Mutex<Option<DhtDiscovery>>,
    stats: DiscoveryStats,
}

impl LiveDhtSource {
    pub fn new(stats: DiscoveryStats) -> Self {
        Self {
            discovery: tokio::sync::Mutex::new(None),
            stats,
        }
    }
}

#[async_trait]
impl DhtSource for LiveDhtSource {
    async fn discover(
        &self,
        sharing: &SharingConfig,
        seed_endpoints: &[Endpoint],
        swarm_key: &[u8; 20],
        announce: AnnounceInput,
    ) -> Result<DhtLookupResult> {
        let empty = DhtLookupResult {
            endpoints: Vec::new(),
            announced: false,
        };
        if !sharing.enabled || !sharing.discovery.dht.enabled {
            return Ok(empty);
        }

        let plan = bootstrap_plan(seed_endpoints, &sharing.discovery.dht);
        if plan.used_configured_fallback {
            self.stats.record_dht_fallback();
        }
        if plan.merged_configured {
            debug!(
                seed = plan.seed_count,
                configured = plan.configured_count,
                "DHT bootstrap merges seed endpoints with configured nodes"
            );
        }

        let started = Instant::now();
        let discovery = {
            let mut guard = self.discovery.lock().await;
            if guard.is_none() {
                match DhtDiscovery::bootstrap(sharing, seed_endpoints).await {
                    Ok(Some(discovery)) => *guard = Some(discovery),
                    Ok(None) => {
                        self.stats.record_dht_failure();
                        self.stats.add_dht_latency(started.elapsed());
                        return Ok(empty);
                    }
                    Err(error) => {
                        self.stats.record_dht_failure();
                        self.stats.add_dht_latency(started.elapsed());
                        return Err(error);
                    }
                }
            }
            // Clone the handle and release the lock: lookups take up to
            // DHT_LOOKUP_DEADLINE and must not serialize other sessions.
            guard.clone()
        };

        let Some(discovery) = discovery else {
            self.stats.record_dht_failure();
            self.stats.add_dht_latency(started.elapsed());
            return Ok(empty);
        };
        let result = discovery.lookup(swarm_key, announce).await;
        self.stats.add_dht_latency(started.elapsed());
        match &result {
            Ok(lookup) => self.stats.add_dht_endpoints(lookup.endpoints.len() as u64),
            Err(_) => self.stats.record_dht_failure(),
        }
        result
    }
}

pub struct LivePexExchange {
    peer_id: [u8; 20],
}

impl LivePexExchange {
    pub fn new() -> Self {
        Self {
            peer_id: ARCA_PEX_PEER_ID,
        }
    }
}

impl Default for LivePexExchange {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl PexExchange for LivePexExchange {
    async fn exchange(
        &self,
        info_hash: &[u8; 20],
        peers: &[Endpoint],
        max_peers: usize,
        budget: Duration,
    ) -> Vec<Endpoint> {
        if peers.is_empty() || max_peers == 0 {
            return Vec::new();
        }
        let started = Instant::now();
        let mut collected = Vec::new();
        for peer in peers {
            let elapsed = started.elapsed();
            if elapsed >= budget {
                break;
            }
            let remaining = (budget - elapsed).min(PEX_EXCHANGE_TIMEOUT);
            match exchange_with_peer(peer.addr, info_hash, &self.peer_id, max_peers, remaining)
                .await
            {
                Ok(endpoints) => collected.extend(endpoints),
                Err(error) => {
                    debug!(peer = %peer.addr, error = %error, "PEX exchange with peer failed")
                }
            }
        }
        normalize_endpoints(
            collected.iter().map(|endpoint| endpoint.addr),
            Source::Pex,
            max_peers,
            false,
        )
    }
}

pub struct LiveDiscovery {
    stats: DiscoveryStats,
    pipeline: DiscoveryPipeline<HickorySeedResolver, LiveDhtSource, LivePexExchange>,
}

impl LiveDiscovery {
    pub fn from_config(sharing: &SharingConfig) -> Result<Option<Self>> {
        Self::from_config_with_stats(sharing, DiscoveryStats::default())
    }

    /// Build live discovery using the process-wide stats handle owned by the
    /// sharing manager, so per-session lookups accumulate into one snapshot.
    pub fn from_config_with_stats(
        sharing: &SharingConfig,
        stats: DiscoveryStats,
    ) -> Result<Option<Self>> {
        if !sharing.enabled {
            return Ok(None);
        }
        let seed = HickorySeedResolver::from_config(&sharing.discovery.dns_seed)?;
        let pipeline = DiscoveryPipeline::new(
            seed,
            LiveDhtSource::new(stats.clone()),
            LivePexExchange::new(),
        )
        .with_stats(stats.clone());
        Ok(Some(Self { stats, pipeline }))
    }

    pub async fn lookup(
        &self,
        sharing: &SharingConfig,
        swarm_key: &[u8; 20],
        announce: AnnounceInput,
    ) -> ConvergenceResult {
        self.pipeline.converge(sharing, swarm_key, announce).await
    }

    pub fn stats(&self) -> DiscoveryStatsSnapshot {
        self.stats.snapshot()
    }
}

#[derive(Debug, Clone)]
pub struct ConvergenceResult {
    pub peers: PeerSet,
    pub seed_found: usize,
    pub dht_found: usize,
    pub pex_found: usize,
    pub announced: bool,
}

pub struct DiscoveryPipeline<S, D, P> {
    seed: S,
    dht: D,
    pex: P,
    deadline: Duration,
    stats: DiscoveryStats,
}

impl<S, D, P> DiscoveryPipeline<S, D, P>
where
    S: SeedResolver,
    D: DhtSource,
    P: PexExchange,
{
    pub fn new(seed: S, dht: D, pex: P) -> Self {
        Self {
            seed,
            dht,
            pex,
            deadline: DISCOVERY_DEADLINE,
            stats: DiscoveryStats::default(),
        }
    }

    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    pub fn with_stats(mut self, stats: DiscoveryStats) -> Self {
        self.stats = stats;
        self
    }

    pub fn stats(&self) -> DiscoveryStats {
        self.stats.clone()
    }

    pub async fn converge(
        &self,
        sharing: &SharingConfig,
        swarm_key: &[u8; 20],
        announce: AnnounceInput,
    ) -> ConvergenceResult {
        self.converge_at(sharing, swarm_key, announce, Instant::now())
            .await
    }

    pub async fn converge_at(
        &self,
        sharing: &SharingConfig,
        swarm_key: &[u8; 20],
        announce: AnnounceInput,
        now: Instant,
    ) -> ConvergenceResult {
        let cap = sharing
            .discovery
            .dns_seed
            .max_endpoints
            .saturating_add(sharing.discovery.pex.max_peers)
            .max(1);
        let mut result = ConvergenceResult {
            peers: PeerSet::new(cap),
            seed_found: 0,
            dht_found: 0,
            pex_found: 0,
            announced: false,
        };

        if !sharing.enabled {
            return result;
        }

        self.stats.record_lookup();
        let pipeline_started = Instant::now();
        let deadline = TokioInstant::now() + self.deadline;

        let mut seed_endpoints = Vec::new();
        if !expired(deadline) {
            let stage_started = Instant::now();
            match timeout_at(deadline, resolve_seed_with_resolver(sharing, &self.seed)).await {
                Ok(Ok(resolution)) => {
                    let ttl = resolution
                        .ttl
                        .max(Duration::from_secs(sharing.discovery.dns_seed.refresh_secs));
                    for endpoint in &resolution.endpoints {
                        result
                            .peers
                            .insert_with_ttl(now, endpoint.addr, endpoint.source, ttl);
                    }
                    seed_endpoints = resolution.endpoints;
                    result.seed_found = seed_endpoints.len();
                    self.stats.add_seed_endpoints(result.seed_found as u64);
                    self.stats.add_seed_latency(stage_started.elapsed());
                    if result.seed_found >= sharing.discovery.dns_seed.max_endpoints {
                        self.stats.record_cap_hit();
                    }
                }
                Ok(Err(error)) => {
                    self.stats.record_seed_failure();
                    self.stats.add_seed_latency(stage_started.elapsed());
                    warn!(error = %error, "DNS seed resolution failed");
                }
                Err(_) => {
                    self.stats.record_seed_failure();
                    self.stats.record_stage_timeout();
                    self.stats.add_seed_latency(stage_started.elapsed());
                    warn!("DNS seed resolution timed out");
                }
            }
        }

        if sharing.discovery.dht.enabled && !expired(deadline) {
            let stage_started = Instant::now();
            match timeout_at(
                deadline,
                self.dht
                    .discover(sharing, &seed_endpoints, swarm_key, announce),
            )
            .await
            {
                Ok(Ok(lookup)) => {
                    result.peers.insert_endpoints(now, &lookup.endpoints);
                    result.dht_found = lookup.endpoints.len();
                    result.announced = lookup.announced;
                    self.stats.add_dht_endpoints(result.dht_found as u64);
                    self.stats.add_dht_latency(stage_started.elapsed());
                    if result.announced {
                        self.stats.record_announce_allowed();
                    } else {
                        self.stats.record_announce_refused();
                    }
                    if result.dht_found >= sharing.discovery.dns_seed.max_endpoints {
                        self.stats.record_cap_hit();
                    }
                }
                Ok(Err(error)) => {
                    self.stats.record_dht_failure();
                    self.stats.add_dht_latency(stage_started.elapsed());
                    warn!(error = %error, "DHT discovery failed");
                }
                Err(_) => {
                    self.stats.record_dht_failure();
                    self.stats.record_stage_timeout();
                    self.stats.add_dht_latency(stage_started.elapsed());
                    warn!("DHT discovery timed out");
                }
            }
        }

        if sharing.discovery.pex.enabled && !expired(deadline) {
            let candidates = result.peers.ready(now);
            if !candidates.is_empty() {
                let peers_to_query = &candidates[..candidates.len().min(PEX_CONNECT_LIMIT)];
                let max_peers = sharing.discovery.pex.max_peers;
                let budget = deadline.saturating_duration_since(TokioInstant::now());
                match timeout_at(
                    deadline,
                    self.pex.exchange(
                        swarm_key,
                        peers_to_query,
                        max_peers,
                        budget.min(PEX_EXCHANGE_TIMEOUT),
                    ),
                )
                .await
                {
                    Ok(endpoints) => {
                        let raw = endpoints.len();
                        let normalized = normalize_endpoints(
                            endpoints.iter().map(|endpoint| endpoint.addr),
                            Source::Pex,
                            max_peers,
                            false,
                        );
                        result.peers.insert_endpoints(now, &normalized);
                        result.pex_found = normalized.len();
                        self.stats.add_pex_accepted(result.pex_found as u64);
                        self.stats
                            .add_pex_dropped(raw.saturating_sub(result.pex_found) as u64);
                        if raw > max_peers {
                            self.stats.record_cap_hit();
                        }
                        debug!(
                            raw,
                            accepted = result.pex_found,
                            dropped = raw.saturating_sub(result.pex_found),
                            "PEX exchange completed"
                        );
                    }
                    Err(_) => {
                        self.stats.record_stage_timeout();
                        warn!("PEX exchange timed out");
                    }
                }
            }
        }

        result.peers.prune(now);
        self.stats.add_total_duration(pipeline_started.elapsed());
        info!(
            seed_found = result.seed_found,
            dht_found = result.dht_found,
            pex_found = result.pex_found,
            peers = result.peers.len(),
            announced = result.announced,
            "discovery lookup complete"
        );
        result
    }
}

fn expired(deadline: TokioInstant) -> bool {
    TokioInstant::now() >= deadline
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DhtConfig, DiscoveryConfig, DnsSeedConfig, PexConfig};
    use crate::discovery::dns::ResolvedRecord;
    use std::net::Ipv4Addr;
    use std::sync::{Arc, Mutex};
    use tokio::time::timeout;

    type EventLog = Arc<Mutex<Vec<&'static str>>>;

    fn log() -> EventLog {
        Arc::new(Mutex::new(Vec::new()))
    }

    fn record(event: &'static str, events: &EventLog) {
        events.lock().unwrap().push(event);
    }

    fn snapshot(events: &EventLog) -> Vec<&'static str> {
        events.lock().unwrap().clone()
    }

    fn endpoint(addr: &str, source: Source) -> Endpoint {
        Endpoint::new(addr.parse().unwrap(), source)
    }

    fn sharing_with(pex_enabled: bool, dht_enabled: bool) -> SharingConfig {
        SharingConfig {
            enabled: true,
            discovery: DiscoveryConfig {
                dns_seed: DnsSeedConfig {
                    enabled: true,
                    host: "seed.example".to_string(),
                    record: "a".to_string(),
                    ..DnsSeedConfig::default()
                },
                dht: DhtConfig {
                    enabled: dht_enabled,
                    ..DhtConfig::default()
                },
                pex: PexConfig {
                    enabled: pex_enabled,
                    ..PexConfig::default()
                },
            },
            ..SharingConfig::default()
        }
    }

    struct FakeSeed {
        events: EventLog,
        addr: Ipv4Addr,
        fail: bool,
    }

    impl FakeSeed {
        fn new(events: EventLog, addr: Ipv4Addr) -> Self {
            Self {
                events,
                addr,
                fail: false,
            }
        }

        fn failing(events: EventLog) -> Self {
            Self {
                events,
                addr: Ipv4Addr::UNSPECIFIED,
                fail: true,
            }
        }
    }

    #[async_trait]
    impl SeedResolver for FakeSeed {
        async fn lookup_a(&self, _host: &str) -> Result<Vec<ResolvedRecord<Ipv4Addr>>> {
            record("seed", &self.events);
            if self.fail {
                anyhow::bail!("resolver is unreachable");
            }
            Ok(vec![ResolvedRecord {
                value: self.addr,
                ttl: Duration::from_secs(60),
            }])
        }

        async fn lookup_aaaa(
            &self,
            _host: &str,
        ) -> Result<Vec<ResolvedRecord<std::net::Ipv6Addr>>> {
            Ok(Vec::new())
        }

        async fn lookup_txt(&self, _host: &str) -> Result<Vec<ResolvedRecord<String>>> {
            Ok(Vec::new())
        }
    }

    struct FakeDht {
        events: EventLog,
        endpoints: Vec<Endpoint>,
        announced: bool,
        hang: bool,
    }

    #[async_trait]
    impl DhtSource for FakeDht {
        async fn discover(
            &self,
            _sharing: &SharingConfig,
            _seed_endpoints: &[Endpoint],
            _swarm_key: &[u8; 20],
            _announce: AnnounceInput,
        ) -> Result<DhtLookupResult> {
            record("dht", &self.events);
            if self.hang {
                std::future::pending::<()>().await;
            }
            Ok(DhtLookupResult {
                endpoints: self.endpoints.clone(),
                announced: self.announced,
            })
        }
    }

    struct FakePex {
        events: EventLog,
        endpoints: Vec<Endpoint>,
    }

    #[async_trait]
    impl PexExchange for FakePex {
        async fn exchange(
            &self,
            _info_hash: &[u8; 20],
            _peers: &[Endpoint],
            _max_peers: usize,
            _budget: Duration,
        ) -> Vec<Endpoint> {
            record("pex", &self.events);
            self.endpoints.clone()
        }
    }

    #[tokio::test]
    async fn converges_seed_then_dht_then_pex() {
        let events = log();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 10)),
            FakeDht {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.11:6881", Source::Dht)],
                announced: false,
                hang: false,
            },
            FakePex {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.12:6881", Source::Pex)],
            },
        );

        let result = pipeline
            .converge_at(
                &sharing_with(true, true),
                &[7u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            )
            .await;

        assert_eq!(snapshot(&events), vec!["seed", "dht", "pex"]);
        assert_eq!(result.seed_found, 1);
        assert_eq!(result.dht_found, 1);
        assert_eq!(result.pex_found, 1);
        assert_eq!(result.peers.len(), 3);
        assert!(result.peers.contains(&"203.0.113.10:6881".parse().unwrap()));
        assert!(result.peers.contains(&"203.0.113.11:6881".parse().unwrap()));
        assert!(result.peers.contains(&"203.0.113.12:6881".parse().unwrap()));
    }

    #[tokio::test]
    async fn merges_cross_source_duplicates_and_keeps_provenance() {
        let events = log();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 20)),
            FakeDht {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.20:6881", Source::Dht)],
                announced: true,
                hang: false,
            },
            FakePex {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.20:6881", Source::Pex)],
            },
        );

        let result = pipeline
            .converge_at(
                &sharing_with(true, true),
                &[8u8; 20],
                AnnounceInput {
                    shared: true,
                    verified: true,
                    mode_allows: true,
                    local_port: 6881,
                },
                Instant::now(),
            )
            .await;

        assert_eq!(result.peers.len(), 1);
        assert!(result.announced);
        let provenance = result
            .peers
            .provenance(&"203.0.113.20:6881".parse().unwrap())
            .unwrap();
        assert_eq!(provenance.len(), 3);
        assert!(provenance.contains(&Source::Pex));
        assert!(provenance.contains(&Source::Dht));
        assert!(provenance.contains(&Source::DnsSeed));
    }

    #[tokio::test]
    async fn disabled_sharing_makes_no_stage_calls() {
        let events = log();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 30)),
            FakeDht {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.31:6881", Source::Dht)],
                announced: false,
                hang: false,
            },
            FakePex {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.32:6881", Source::Pex)],
            },
        );

        let result = pipeline
            .converge_at(
                &SharingConfig::default(),
                &[9u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            )
            .await;

        assert!(snapshot(&events).is_empty());
        assert!(result.peers.is_empty());
    }

    #[tokio::test]
    async fn skips_pex_cleanly_when_no_extension_peer_answers() {
        let events = log();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 40)),
            FakeDht {
                events: events.clone(),
                endpoints: Vec::new(),
                announced: false,
                hang: false,
            },
            FakePex {
                events: events.clone(),
                endpoints: Vec::new(),
            },
        );

        let result = pipeline
            .converge_at(
                &sharing_with(true, true),
                &[10u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            )
            .await;

        assert_eq!(snapshot(&events), vec!["seed", "dht", "pex"]);
        assert_eq!(result.pex_found, 0);
        assert_eq!(result.peers.len(), 1);
    }

    #[tokio::test]
    async fn pex_disabled_does_not_call_the_exchange() {
        let events = log();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 50)),
            FakeDht {
                events: events.clone(),
                endpoints: Vec::new(),
                announced: false,
                hang: false,
            },
            FakePex {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.51:6881", Source::Pex)],
            },
        );

        let result = pipeline
            .converge_at(
                &sharing_with(false, true),
                &[11u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            )
            .await;

        assert_eq!(snapshot(&events), vec!["seed", "dht"]);
        assert_eq!(result.peers.len(), 1);
    }

    #[tokio::test]
    async fn terminates_at_the_deadline_even_with_a_stalled_dht() {
        let events = log();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 60)),
            FakeDht {
                events: events.clone(),
                endpoints: Vec::new(),
                announced: false,
                hang: true,
            },
            FakePex {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.61:6881", Source::Pex)],
            },
        )
        .with_deadline(Duration::from_millis(30));

        let result = timeout(
            Duration::from_secs(1),
            pipeline.converge_at(
                &sharing_with(true, true),
                &[12u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            ),
        )
        .await
        .expect("the pipeline must stop at its deadline");

        assert_eq!(snapshot(&events), vec!["seed", "dht"]);
        assert_eq!(result.seed_found, 1);
        assert_eq!(result.dht_found, 0);
        assert_eq!(result.pex_found, 0);
        assert_eq!(result.peers.len(), 1);
    }

    struct FailingDht;

    #[async_trait]
    impl DhtSource for FailingDht {
        async fn discover(
            &self,
            _sharing: &SharingConfig,
            _seed_endpoints: &[Endpoint],
            _swarm_key: &[u8; 20],
            _announce: AnnounceInput,
        ) -> Result<DhtLookupResult> {
            anyhow::bail!("DHT is unreachable")
        }
    }

    struct RecordingPex {
        seen: Arc<Mutex<Vec<usize>>>,
        endpoints: Vec<Endpoint>,
    }

    #[async_trait]
    impl PexExchange for RecordingPex {
        async fn exchange(
            &self,
            _info_hash: &[u8; 20],
            peers: &[Endpoint],
            _max_peers: usize,
            _budget: Duration,
        ) -> Vec<Endpoint> {
            self.seen.lock().unwrap().push(peers.len());
            self.endpoints.clone()
        }
    }

    fn unique_endpoints(count: usize, source: Source) -> Vec<Endpoint> {
        (0..count)
            .map(|index| {
                Endpoint::new(
                    format!("203.0.{}.{}:6881", index / 250 + 1, index % 250 + 1)
                        .parse()
                        .unwrap(),
                    source,
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn dead_resolver_degrades_to_dht_and_counts_failure() {
        let events = log();
        let stats = DiscoveryStats::default();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::failing(events.clone()),
            FakeDht {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.71:6881", Source::Dht)],
                announced: false,
                hang: false,
            },
            FakePex {
                events: events.clone(),
                endpoints: Vec::new(),
            },
        )
        .with_stats(stats.clone());

        let result = pipeline
            .converge_at(
                &sharing_with(true, true),
                &[13u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            )
            .await;

        assert_eq!(snapshot(&events), vec!["seed", "dht", "pex"]);
        assert_eq!(result.seed_found, 0);
        assert_eq!(result.dht_found, 1);
        let recorded = stats.snapshot();
        assert_eq!(recorded.lookups, 1);
        assert_eq!(recorded.seed_failures, 1);
        assert_eq!(recorded.seed_endpoints, 0);
        assert_eq!(recorded.dht_endpoints, 1);
    }

    #[tokio::test]
    async fn poisoned_seed_answer_is_dropped_without_stopping_discovery() {
        let events = log();
        let stats = DiscoveryStats::default();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::LOCALHOST),
            FakeDht {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.72:6881", Source::Dht)],
                announced: false,
                hang: false,
            },
            FakePex {
                events: events.clone(),
                endpoints: Vec::new(),
            },
        )
        .with_stats(stats.clone());

        let result = pipeline
            .converge_at(
                &sharing_with(true, true),
                &[14u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            )
            .await;

        assert_eq!(snapshot(&events), vec!["seed", "dht", "pex"]);
        assert_eq!(result.seed_found, 0);
        assert_eq!(result.dht_found, 1);
        let recorded = stats.snapshot();
        assert_eq!(recorded.seed_failures, 0);
        assert_eq!(recorded.seed_endpoints, 0);
    }

    #[tokio::test]
    async fn unreachable_dht_degrades_to_seed_results() {
        let events = log();
        let stats = DiscoveryStats::default();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 73)),
            FailingDht,
            FakePex {
                events: events.clone(),
                endpoints: vec![endpoint("203.0.113.74:6881", Source::Pex)],
            },
        )
        .with_stats(stats.clone());

        let result = pipeline
            .converge_at(
                &sharing_with(true, true),
                &[15u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            )
            .await;

        assert_eq!(snapshot(&events), vec!["seed", "pex"]);
        assert_eq!(result.seed_found, 1);
        assert_eq!(result.dht_found, 0);
        assert_eq!(result.pex_found, 1);
        assert_eq!(stats.snapshot().dht_failures, 1);
    }

    #[tokio::test]
    async fn oversized_pex_list_is_capped_and_counted() {
        let events = log();
        let stats = DiscoveryStats::default();
        let mut sharing = sharing_with(true, true);
        sharing.discovery.pex.max_peers = 5;
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 75)),
            FakeDht {
                events: events.clone(),
                endpoints: Vec::new(),
                announced: false,
                hang: false,
            },
            FakePex {
                events: events.clone(),
                endpoints: unique_endpoints(100, Source::Pex),
            },
        )
        .with_stats(stats.clone());

        let result = timeout(
            Duration::from_secs(1),
            pipeline.converge_at(
                &sharing,
                &[16u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            ),
        )
        .await
        .expect("an oversized PEX list must not stall the pipeline");

        assert_eq!(result.pex_found, 5);
        assert_eq!(result.peers.len(), 6);
        let recorded = stats.snapshot();
        assert_eq!(recorded.pex_accepted, 5);
        assert_eq!(recorded.pex_dropped, 95);
        assert!(recorded.caps_hit >= 1);
    }

    #[tokio::test]
    async fn pex_queries_are_bounded_and_terminate_with_eager_peers() {
        let events = log();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stats = DiscoveryStats::default();
        let mut sharing = sharing_with(true, true);
        sharing.discovery.pex.max_peers = 8;
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(events.clone(), Ipv4Addr::new(203, 0, 113, 76)),
            FakeDht {
                events: events.clone(),
                endpoints: unique_endpoints(16, Source::Dht),
                announced: false,
                hang: false,
            },
            RecordingPex {
                seen: seen.clone(),
                endpoints: unique_endpoints(1000, Source::Pex),
            },
        )
        .with_stats(stats.clone());

        let result = timeout(
            Duration::from_secs(1),
            pipeline.converge_at(
                &sharing,
                &[17u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            ),
        )
        .await
        .expect("eager PEX peers must not extend the run");

        assert_eq!(*seen.lock().unwrap(), vec![PEX_CONNECT_LIMIT]);
        assert_eq!(result.pex_found, 8);
        assert_eq!(stats.snapshot().pex_accepted, 8);
    }

    #[tokio::test]
    async fn announce_decisions_are_counted_for_both_gates() {
        let lookup_stats = DiscoveryStats::default();
        let lookup_pipeline = DiscoveryPipeline::new(
            FakeSeed::new(log(), Ipv4Addr::new(203, 0, 113, 77)),
            FakeDht {
                events: log(),
                endpoints: Vec::new(),
                announced: false,
                hang: false,
            },
            FakePex {
                events: log(),
                endpoints: Vec::new(),
            },
        )
        .with_stats(lookup_stats.clone());
        lookup_pipeline
            .converge_at(
                &sharing_with(true, true),
                &[18u8; 20],
                AnnounceInput::lookup(),
                Instant::now(),
            )
            .await;
        assert_eq!(lookup_stats.snapshot().announce_refused, 1);
        assert_eq!(lookup_stats.snapshot().announce_allowed, 0);

        let announce_stats = DiscoveryStats::default();
        let announce_pipeline = DiscoveryPipeline::new(
            FakeSeed::new(log(), Ipv4Addr::new(203, 0, 113, 78)),
            FakeDht {
                events: log(),
                endpoints: Vec::new(),
                announced: true,
                hang: false,
            },
            FakePex {
                events: log(),
                endpoints: Vec::new(),
            },
        )
        .with_stats(announce_stats.clone());
        announce_pipeline
            .converge_at(
                &sharing_with(true, true),
                &[19u8; 20],
                AnnounceInput {
                    shared: true,
                    verified: true,
                    mode_allows: true,
                    local_port: 6881,
                },
                Instant::now(),
            )
            .await;
        assert_eq!(announce_stats.snapshot().announce_allowed, 1);
        assert_eq!(announce_stats.snapshot().announce_refused, 0);
    }

    struct RecordingDht {
        seen: Arc<Mutex<Vec<AnnounceInput>>>,
    }

    #[async_trait]
    impl DhtSource for RecordingDht {
        async fn discover(
            &self,
            _sharing: &SharingConfig,
            _seed_endpoints: &[Endpoint],
            _swarm_key: &[u8; 20],
            announce: AnnounceInput,
        ) -> Result<DhtLookupResult> {
            self.seen.lock().unwrap().push(announce);
            Ok(DhtLookupResult {
                endpoints: Vec::new(),
                announced: announce.announce_port().is_some(),
            })
        }
    }

    #[tokio::test]
    async fn announce_fixture_passes_input_only_when_every_gate_allows() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stats = DiscoveryStats::default();
        let pipeline = DiscoveryPipeline::new(
            FakeSeed::new(log(), Ipv4Addr::new(203, 0, 113, 79)),
            RecordingDht { seen: seen.clone() },
            FakePex {
                events: log(),
                endpoints: Vec::new(),
            },
        )
        .with_stats(stats.clone());
        let allowed = AnnounceInput {
            shared: true,
            verified: true,
            mode_allows: true,
            local_port: 6881,
        };
        pipeline
            .converge_at(
                &sharing_with(false, true),
                &[20u8; 20],
                allowed,
                Instant::now(),
            )
            .await;
        assert_eq!(seen.lock().unwrap().last().copied(), Some(allowed));
        assert_eq!(stats.snapshot().announce_allowed, 1);
        assert_eq!(stats.snapshot().announce_refused, 0);

        let refused_seen = Arc::new(Mutex::new(Vec::new()));
        let refused_stats = DiscoveryStats::default();
        let refused_pipeline = DiscoveryPipeline::new(
            FakeSeed::new(log(), Ipv4Addr::new(203, 0, 113, 80)),
            RecordingDht {
                seen: refused_seen.clone(),
            },
            FakePex {
                events: log(),
                endpoints: Vec::new(),
            },
        )
        .with_stats(refused_stats.clone());
        let refused_cases = [
            AnnounceInput::lookup(),
            AnnounceInput {
                shared: false,
                ..allowed
            },
            AnnounceInput {
                verified: false,
                ..allowed
            },
            AnnounceInput {
                mode_allows: false,
                ..allowed
            },
            AnnounceInput {
                local_port: 0,
                ..allowed
            },
        ];
        for input in refused_cases {
            refused_pipeline
                .converge_at(
                    &sharing_with(false, true),
                    &[21u8; 20],
                    input,
                    Instant::now(),
                )
                .await;
        }
        let recorded = refused_seen.lock().unwrap();
        assert_eq!(recorded.len(), refused_cases.len());
        assert!(recorded.iter().all(|input| input.announce_port().is_none()));
        assert_eq!(refused_stats.snapshot().announce_allowed, 0);
        assert_eq!(
            refused_stats.snapshot().announce_refused,
            refused_cases.len() as u64
        );
    }

    #[tokio::test]
    async fn live_discovery_is_inert_when_sharing_is_disabled() {
        let sharing = SharingConfig::default();
        assert!(LiveDiscovery::from_config(&sharing).unwrap().is_none());

        let stats = DiscoveryStats::default();
        let source = LiveDhtSource::new(stats.clone());
        let result = source
            .discover(&sharing, &[], &[0u8; 20], AnnounceInput::lookup())
            .await
            .unwrap();
        assert!(result.endpoints.is_empty());
        assert!(!result.announced);
        assert_eq!(stats.snapshot(), DiscoveryStatsSnapshot::default());
    }

    #[tokio::test]
    async fn live_pex_exchange_without_candidates_makes_no_connection() {
        let endpoints = LivePexExchange::new()
            .exchange(&[1u8; 20], &[], 8, Duration::from_millis(50))
            .await;
        assert!(endpoints.is_empty());
    }

    #[test]
    fn deadline_helper_compares_against_now() {
        let past = TokioInstant::now() - Duration::from_secs(1);
        assert!(expired(past));
        let future = TokioInstant::now() + Duration::from_secs(10);
        assert!(!expired(future));
    }
}
