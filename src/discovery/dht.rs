use super::{normalize_endpoints, Endpoint, Source};
use crate::config::{DhtConfig, SharingConfig};
use anyhow::{Context, Result};
use futures::{Stream, StreamExt};
use librqbit_dht::{Dht, DhtBuilder, DhtConfig as LibDhtConfig, Id20};
use std::net::{Ipv6Addr, SocketAddr};
use std::time::Duration;
use tracing::{debug, warn};

pub const DHT_LOOKUP_DEADLINE: Duration = Duration::from_secs(30);
const MAX_RAW_RESULTS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnnounceInput {
    /// Shared intent: true only for a seed session, false for download-only,
    /// startup and metadata-only lookups.
    pub shared: bool,
    /// Trust/verification decision for the shared item.
    pub verified: bool,
    /// Explicit mode permission (`wide` opt-in); `lan` never announces.
    pub mode_allows: bool,
    /// Effective listener port from the bound listener, or 0 when absent.
    pub local_port: u16,
}

impl AnnounceInput {
    pub fn lookup() -> Self {
        Self {
            shared: false,
            verified: false,
            mode_allows: false,
            local_port: 0,
        }
    }

    pub fn for_session(
        seed_session: bool,
        verified: bool,
        mode_allows: bool,
        local_port: Option<u16>,
    ) -> Self {
        Self {
            shared: seed_session,
            verified,
            mode_allows,
            local_port: local_port.unwrap_or(0),
        }
    }

    pub fn announce_port(&self) -> Option<u16> {
        if self.shared && self.verified && self.mode_allows && self.local_port != 0 {
            Some(self.local_port)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DhtLookupResult {
    pub endpoints: Vec<Endpoint>,
    pub announced: bool,
}

#[derive(Clone)]
pub struct DhtDiscovery {
    dht: Dht,
    max_endpoints: usize,
    deadline: Duration,
}

impl DhtDiscovery {
    pub async fn bootstrap(
        sharing: &SharingConfig,
        seed_endpoints: &[Endpoint],
    ) -> Result<Option<Self>> {
        Self::bootstrap_with_deadline(sharing, seed_endpoints, DHT_LOOKUP_DEADLINE).await
    }

    pub async fn bootstrap_with_deadline(
        sharing: &SharingConfig,
        seed_endpoints: &[Endpoint],
        deadline: Duration,
    ) -> Result<Option<Self>> {
        if !sharing.enabled {
            return Ok(None);
        }
        let dht_cfg = &sharing.discovery.dht;
        if !dht_cfg.enabled {
            return Ok(None);
        }
        let bootstrap = bootstrap_addrs(seed_endpoints, dht_cfg);
        if bootstrap.is_empty() {
            return Ok(None);
        }

        let config = LibDhtConfig {
            bootstrap_addrs: Some(bootstrap),
            listen_addr: Some(SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))),
            ..Default::default()
        };
        match DhtBuilder::with_config(config).await {
            Ok(dht) => Ok(Some(Self {
                dht,
                max_endpoints: sharing.discovery.dns_seed.max_endpoints,
                deadline,
            })),
            Err(err) => {
                warn!(error = %err, "DHT bootstrap failed");
                Ok(None)
            }
        }
    }

    pub fn max_endpoints(&self) -> usize {
        self.max_endpoints
    }

    pub async fn lookup(
        &self,
        swarm_key: &[u8; 20],
        announce: AnnounceInput,
    ) -> Result<DhtLookupResult> {
        let announce_port = announce.announce_port();
        let info_hash = id20_from_bytes(swarm_key)?;
        let dht = self.dht.clone();
        let peers = collect_peers(info_hash, announce_port, self.deadline, move |id, port| {
            dht.get_peers(id, port)
        })
        .await;
        Ok(DhtLookupResult {
            endpoints: endpoints_from_peers(peers, self.max_endpoints),
            announced: announce_port.is_some(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapPlan {
    pub addrs: Vec<String>,
    pub seed_count: usize,
    pub configured_count: usize,
    pub merged_configured: bool,
    pub used_configured_fallback: bool,
}

impl BootstrapPlan {
    pub fn is_empty(&self) -> bool {
        self.addrs.is_empty()
    }
}

pub fn bootstrap_plan(seed_endpoints: &[Endpoint], cfg: &DhtConfig) -> BootstrapPlan {
    let seed_addrs = dedupe_candidates(
        seed_endpoints
            .iter()
            .map(|endpoint| endpoint.addr.to_string()),
    );
    let configured_addrs = dedupe_candidates(
        cfg.bootstrap
            .iter()
            .map(|addr| addr.trim().to_string())
            .filter(|addr| !addr.is_empty()),
    );

    let seed_count = seed_addrs.len();
    let configured_count = configured_addrs.len();

    let mut addrs = seed_addrs;
    for addr in &configured_addrs {
        if !addrs.contains(addr) {
            addrs.push(addr.clone());
        }
    }

    BootstrapPlan {
        merged_configured: seed_count > 0 && configured_count > 0,
        used_configured_fallback: seed_count == 0 && configured_count > 0,
        seed_count,
        configured_count,
        addrs,
    }
}

pub fn bootstrap_addrs(seed_endpoints: &[Endpoint], cfg: &DhtConfig) -> Vec<String> {
    bootstrap_plan(seed_endpoints, cfg).addrs
}

fn dedupe_candidates<I: IntoIterator<Item = String>>(items: I) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .filter(move |item| seen.insert(item.clone()))
        .collect()
}

fn id20_from_bytes(bytes: &[u8]) -> Result<Id20> {
    Id20::from_bytes(bytes).context("DHT swarm key must be exactly 20 bytes")
}

async fn collect_peers<S, F>(
    info_hash: Id20,
    announce_port: Option<u16>,
    deadline: Duration,
    make_stream: F,
) -> Vec<SocketAddr>
where
    S: Stream<Item = SocketAddr>,
    F: FnOnce(Id20, Option<u16>) -> S,
{
    let stream = make_stream(info_hash, announce_port);
    futures::pin_mut!(stream);
    let sleep = tokio::time::sleep(deadline);
    tokio::pin!(sleep);

    let mut peers = Vec::new();
    loop {
        tokio::select! {
            _ = &mut sleep => {
                debug!(peers = peers.len(), "DHT lookup deadline reached");
                break;
            }
            item = stream.next() => match item {
                Some(addr) => {
                    peers.push(addr);
                    if peers.len() >= MAX_RAW_RESULTS {
                        debug!(peers = peers.len(), "DHT lookup result cap reached");
                        break;
                    }
                }
                None => break,
            },
        }
    }
    peers
}

pub fn endpoints_from_peers(peers: Vec<SocketAddr>, max_endpoints: usize) -> Vec<Endpoint> {
    normalize_endpoints(peers, Source::Dht, max_endpoints, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DiscoveryConfig;
    use futures::stream;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use tokio::time::timeout;

    fn seed_endpoint(addr: &str) -> Endpoint {
        Endpoint::new(addr.parse().unwrap(), Source::DnsSeed)
    }

    fn dht_cfg(bootstrap: &[&str]) -> DhtConfig {
        DhtConfig {
            enabled: true,
            bootstrap: bootstrap.iter().map(|value| value.to_string()).collect(),
            ..DhtConfig::default()
        }
    }

    fn sharing_with_dht(enabled: bool, dht_enabled: bool) -> SharingConfig {
        SharingConfig {
            enabled,
            discovery: DiscoveryConfig {
                dht: DhtConfig {
                    enabled: dht_enabled,
                    ..DhtConfig::default()
                },
                ..DiscoveryConfig::default()
            },
            ..SharingConfig::default()
        }
    }

    #[test]
    fn converts_swarm_key_to_id20() {
        let bytes = [7u8; 20];
        let id = id20_from_bytes(&bytes).unwrap();
        assert_eq!(id, Id20::new(bytes));
    }

    #[test]
    fn rejects_swarm_keys_with_wrong_length() {
        for len in [0usize, 19, 21, 32] {
            let bytes = vec![9u8; len];
            assert!(id20_from_bytes(&bytes).is_err(), "len {len} should fail");
        }
    }

    #[test]
    fn merges_seed_endpoints_with_configured_bootstrap_seed_first() {
        let seeds = vec![
            seed_endpoint("203.0.113.10:6881"),
            seed_endpoint("[2001:db8::1]:6881"),
        ];
        let cfg = dht_cfg(&["router.example:6881", "203.0.113.10:6881"]);
        let plan = bootstrap_plan(&seeds, &cfg);
        assert_eq!(
            plan.addrs,
            vec![
                "203.0.113.10:6881",
                "[2001:db8::1]:6881",
                "router.example:6881"
            ]
        );
        assert_eq!(plan.seed_count, 2);
        assert_eq!(plan.configured_count, 2);
        assert!(plan.merged_configured);
        assert!(!plan.used_configured_fallback);
    }

    #[test]
    fn falls_back_to_configured_bootstrap_when_seed_is_empty() {
        let cfg = dht_cfg(&[" router.example:6881 ", "router.example:6881", ""]);
        let plan = bootstrap_plan(&[], &cfg);
        assert_eq!(plan.addrs, vec!["router.example:6881"]);
        assert_eq!(plan.seed_count, 0);
        assert_eq!(plan.configured_count, 1);
        assert!(!plan.merged_configured);
        assert!(plan.used_configured_fallback);
    }

    #[test]
    fn empty_seed_and_empty_bootstrap_yields_nothing() {
        let plan = bootstrap_plan(&[], &dht_cfg(&[]));
        assert!(plan.is_empty());
        assert!(!plan.merged_configured);
        assert!(!plan.used_configured_fallback);
    }

    #[test]
    fn normalizes_deduplicates_and_caps_dht_peers() {
        let peers = vec![
            "203.0.113.10:6881".parse().unwrap(),
            "[::ffff:203.0.113.10]:6881".parse().unwrap(),
            "203.0.113.10:6881".parse().unwrap(),
            "203.0.113.11:6881".parse().unwrap(),
            "203.0.113.12:6881".parse().unwrap(),
        ];
        let endpoints = endpoints_from_peers(peers, 2);
        assert_eq!(endpoints.len(), 2);
        assert_eq!(endpoints[0].addr, "203.0.113.10:6881".parse().unwrap());
        assert_eq!(endpoints[1].addr, "203.0.113.11:6881".parse().unwrap());
        assert!(endpoints.iter().all(|item| item.source == Source::Dht));
    }

    #[test]
    fn rejects_loopback_and_unusable_dht_addresses() {
        let peers = vec![
            "127.0.0.1:6881".parse().unwrap(),
            "[::1]:6881".parse().unwrap(),
            "0.0.0.0:6881".parse().unwrap(),
            "[::]:6881".parse().unwrap(),
            "224.0.0.1:6881".parse().unwrap(),
            "255.255.255.255:6881".parse().unwrap(),
            "203.0.113.20:0".parse().unwrap(),
            "203.0.113.20:6881".parse().unwrap(),
        ];
        let endpoints = endpoints_from_peers(peers, 64);
        let addrs: Vec<SocketAddr> = endpoints.iter().map(|item| item.addr).collect();
        assert_eq!(addrs, vec!["203.0.113.20:6881".parse().unwrap()]);
    }

    #[test]
    fn announce_requires_shared_verified_and_mode_permission() {
        let allowed = AnnounceInput {
            shared: true,
            verified: true,
            mode_allows: true,
            local_port: 6881,
        };
        assert_eq!(allowed.announce_port(), Some(6881));

        for input in [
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
        ] {
            assert_eq!(input.announce_port(), None);
        }
    }

    #[test]
    fn lookup_mode_never_announces() {
        assert_eq!(AnnounceInput::lookup().announce_port(), None);
    }

    #[test]
    fn session_announce_input_carries_seed_verified_mode_and_port() {
        let announce = AnnounceInput::for_session(true, true, true, Some(6881));
        assert_eq!(announce.announce_port(), Some(6881));
        assert_eq!(
            AnnounceInput::for_session(true, true, true, Some(0)).announce_port(),
            None
        );
        assert_eq!(
            AnnounceInput::for_session(true, true, true, None).announce_port(),
            None
        );
        assert_eq!(
            AnnounceInput::for_session(false, true, true, Some(6881)).announce_port(),
            None
        );
    }

    #[tokio::test]
    async fn collects_peers_until_the_stream_ends() {
        let first: SocketAddr = "203.0.113.30:6881".parse().unwrap();
        let second: SocketAddr = "203.0.113.31:6881".parse().unwrap();
        let peers = collect_peers(
            Id20::new([1u8; 20]),
            None,
            Duration::from_secs(1),
            move |_, _| stream::iter(vec![first, second]),
        )
        .await;
        assert_eq!(peers, vec![first, second]);
    }

    #[tokio::test]
    async fn returns_partial_results_at_the_deadline() {
        let first: SocketAddr = "203.0.113.40:6881".parse().unwrap();
        let second: SocketAddr = "203.0.113.41:6881".parse().unwrap();
        let peers = collect_peers(
            Id20::new([2u8; 20]),
            None,
            Duration::from_millis(50),
            move |_, _| stream::iter(vec![first, second]).chain(stream::pending()),
        )
        .await;
        assert_eq!(peers, vec![first, second]);
    }

    #[tokio::test]
    async fn a_silent_dht_degrades_to_an_empty_result() {
        let result = timeout(
            Duration::from_secs(1),
            collect_peers(
                Id20::new([3u8; 20]),
                None,
                Duration::from_millis(30),
                |_, _| stream::pending(),
            ),
        )
        .await
        .expect("collect_peers must stop at the deadline");
        assert!(result.is_empty());
    }

    #[tokio::test]
    async fn disabled_sharing_or_dht_does_not_bootstrap() {
        let seeds = [seed_endpoint("203.0.113.50:6881")];
        let disabled_sharing = DhtDiscovery::bootstrap_with_deadline(
            &sharing_with_dht(false, true),
            &seeds,
            Duration::from_millis(10),
        )
        .await
        .unwrap();
        assert!(disabled_sharing.is_none());

        let disabled_dht = DhtDiscovery::bootstrap_with_deadline(
            &sharing_with_dht(true, false),
            &seeds,
            Duration::from_millis(10),
        )
        .await
        .unwrap();
        assert!(disabled_dht.is_none());
    }

    #[tokio::test]
    async fn no_bootstrap_endpoints_does_not_start_a_dht() {
        let sharing = SharingConfig {
            enabled: true,
            discovery: DiscoveryConfig {
                dht: dht_cfg(&[]),
                ..DiscoveryConfig::default()
            },
            ..SharingConfig::default()
        };
        let result =
            DhtDiscovery::bootstrap_with_deadline(&sharing, &[], Duration::from_millis(10))
                .await
                .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn endpoint_validation_keeps_ip_families() {
        let peers = vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 60)), 7000),
            SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x60)),
                7001,
            ),
        ];
        let endpoints = endpoints_from_peers(peers, 64);
        assert_eq!(endpoints[0].addr, "203.0.113.60:7000".parse().unwrap());
        assert_eq!(endpoints[1].addr, "[2001:db8::60]:7001".parse().unwrap());
    }
}
