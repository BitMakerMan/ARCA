use super::dht::{AnnounceInput, DhtLookupResult};
use super::dns::{resolve_seed_with_resolver, SeedResolver};
use super::peer_set::PeerSet;
use super::pex::PEX_EXCHANGE_TIMEOUT;
use super::{normalize_endpoints, Endpoint, Source};
use crate::config::SharingConfig;
use anyhow::Result;
use async_trait::async_trait;
use std::time::{Duration, Instant};
use tokio::time::{timeout_at, Instant as TokioInstant};
use tracing::warn;

pub const DISCOVERY_DEADLINE: Duration = Duration::from_secs(30);
pub const PEX_CONNECT_LIMIT: usize = 4;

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
        }
    }

    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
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

        let deadline = TokioInstant::now() + self.deadline;

        let mut seed_endpoints = Vec::new();
        if !expired(deadline) {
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
                }
                Ok(Err(error)) => warn!(error = %error, "DNS seed resolution failed"),
                Err(_) => warn!("DNS seed resolution timed out"),
            }
        }

        if sharing.discovery.dht.enabled && !expired(deadline) {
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
                }
                Ok(Err(error)) => warn!(error = %error, "DHT discovery failed"),
                Err(_) => warn!("DHT discovery timed out"),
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
                        let normalized = normalize_endpoints(
                            endpoints.iter().map(|endpoint| endpoint.addr),
                            Source::Pex,
                            max_peers,
                            true,
                        );
                        result.peers.insert_endpoints(now, &normalized);
                        result.pex_found = normalized.len();
                    }
                    Err(_) => warn!("PEX exchange timed out"),
                }
            }
        }

        result.peers.prune(now);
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
    }

    #[async_trait]
    impl SeedResolver for FakeSeed {
        async fn lookup_a(&self, _host: &str) -> Result<Vec<ResolvedRecord<Ipv4Addr>>> {
            record("seed", &self.events);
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
            FakeSeed {
                events: events.clone(),
                addr: Ipv4Addr::new(203, 0, 113, 10),
            },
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
            FakeSeed {
                events: events.clone(),
                addr: Ipv4Addr::new(203, 0, 113, 20),
            },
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
            FakeSeed {
                events: events.clone(),
                addr: Ipv4Addr::new(203, 0, 113, 30),
            },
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
            FakeSeed {
                events: events.clone(),
                addr: Ipv4Addr::new(203, 0, 113, 40),
            },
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
            FakeSeed {
                events: events.clone(),
                addr: Ipv4Addr::new(203, 0, 113, 50),
            },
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
            FakeSeed {
                events: events.clone(),
                addr: Ipv4Addr::new(203, 0, 113, 60),
            },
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

    #[test]
    fn deadline_helper_compares_against_now() {
        let past = TokioInstant::now() - Duration::from_secs(1);
        assert!(expired(past));
        let future = TokioInstant::now() + Duration::from_secs(10);
        assert!(!expired(future));
    }
}
