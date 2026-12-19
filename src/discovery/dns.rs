use super::{Endpoint, Source};
use crate::config::{DnsSeedConfig, SeedRecord, SharingConfig};
use anyhow::{Context, Result};
use async_trait::async_trait;
use hickory_resolver::config::{ConnectionConfig, NameServerConfig, ResolverConfig};
use hickory_resolver::net::runtime::TokioRuntimeProvider;
use hickory_resolver::proto::rr::RData;
use hickory_resolver::{Resolver, TokioResolver};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

pub const INITIAL_BACKOFF: Duration = Duration::from_secs(30);
pub const MAX_BACKOFF: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRecord<T> {
    pub value: T,
    pub ttl: Duration,
}

#[async_trait]
pub trait SeedResolver: Send + Sync {
    async fn lookup_a(&self, host: &str) -> Result<Vec<ResolvedRecord<Ipv4Addr>>>;
    async fn lookup_aaaa(&self, host: &str) -> Result<Vec<ResolvedRecord<Ipv6Addr>>>;
    async fn lookup_txt(&self, host: &str) -> Result<Vec<ResolvedRecord<String>>>;
}

pub struct HickorySeedResolver {
    resolver: TokioResolver,
}

impl HickorySeedResolver {
    pub fn from_config(cfg: &DnsSeedConfig) -> Result<Self> {
        let resolver = match cfg.resolver_addr()? {
            Some(addr) => Resolver::<TokioRuntimeProvider>::builder_with_config(
                ResolverConfig::from_name_servers(vec![name_server_config(addr)]),
                TokioRuntimeProvider::default(),
            )
            .build()
            .context("cannot build the configured DNS resolver")?,
            None => TokioResolver::builder_tokio()
                .context("cannot read the system DNS configuration")?
                .build()
                .context("cannot build the system DNS resolver")?,
        };
        Ok(Self { resolver })
    }
}

fn name_server_config(addr: SocketAddr) -> NameServerConfig {
    if addr.port() == 53 {
        return NameServerConfig::udp_and_tcp(addr.ip());
    }
    let mut udp = ConnectionConfig::udp();
    udp.port = addr.port();
    let mut tcp = ConnectionConfig::tcp();
    tcp.port = addr.port();
    NameServerConfig::new(addr.ip(), true, vec![udp, tcp])
}

#[async_trait]
impl SeedResolver for HickorySeedResolver {
    async fn lookup_a(&self, host: &str) -> Result<Vec<ResolvedRecord<Ipv4Addr>>> {
        let lookup = self
            .resolver
            .ipv4_lookup(host)
            .await
            .with_context(|| format!("DNS A lookup failed for {host}"))?;
        Ok(lookup
            .answers()
            .iter()
            .filter_map(|record| match record.data {
                RData::A(address) => Some(ResolvedRecord {
                    value: address.0,
                    ttl: Duration::from_secs(u64::from(record.ttl)),
                }),
                _ => None,
            })
            .collect())
    }

    async fn lookup_aaaa(&self, host: &str) -> Result<Vec<ResolvedRecord<Ipv6Addr>>> {
        let lookup = self
            .resolver
            .ipv6_lookup(host)
            .await
            .with_context(|| format!("DNS AAAA lookup failed for {host}"))?;
        Ok(lookup
            .answers()
            .iter()
            .filter_map(|record| match record.data {
                RData::AAAA(address) => Some(ResolvedRecord {
                    value: address.0,
                    ttl: Duration::from_secs(u64::from(record.ttl)),
                }),
                _ => None,
            })
            .collect())
    }

    async fn lookup_txt(&self, host: &str) -> Result<Vec<ResolvedRecord<String>>> {
        let lookup = self
            .resolver
            .txt_lookup(host)
            .await
            .with_context(|| format!("DNS TXT lookup failed for {host}"))?;
        Ok(lookup
            .answers()
            .iter()
            .filter_map(|record| match &record.data {
                RData::TXT(txt) => {
                    let text = txt
                        .txt_data
                        .iter()
                        .map(|part| String::from_utf8_lossy(part).into_owned())
                        .collect::<Vec<_>>()
                        .join("\n");
                    Some(ResolvedRecord {
                        value: text,
                        ttl: Duration::from_secs(u64::from(record.ttl)),
                    })
                }
                _ => None,
            })
            .collect())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedStatus {
    Disabled,
    SeedDisabled,
    Resolved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedResolution {
    pub status: SeedStatus,
    pub endpoints: Vec<Endpoint>,
    pub ttl: Duration,
}

impl SeedResolution {
    fn status_only(status: SeedStatus) -> Self {
        Self {
            status,
            endpoints: Vec::new(),
            ttl: Duration::ZERO,
        }
    }
}

pub async fn resolve_from_config(sharing: &SharingConfig) -> Result<SeedResolution> {
    if !sharing.enabled {
        return Ok(SeedResolution::status_only(SeedStatus::Disabled));
    }
    let seed = &sharing.discovery.dns_seed;
    if !seed.enabled {
        return Ok(SeedResolution::status_only(SeedStatus::SeedDisabled));
    }
    let resolver = HickorySeedResolver::from_config(seed)?;
    resolve_seed(seed, &resolver).await
}

pub async fn resolve_seed_with_resolver<R: SeedResolver + ?Sized>(
    sharing: &SharingConfig,
    resolver: &R,
) -> Result<SeedResolution> {
    if !sharing.enabled {
        return Ok(SeedResolution::status_only(SeedStatus::Disabled));
    }
    if !sharing.discovery.dns_seed.enabled {
        return Ok(SeedResolution::status_only(SeedStatus::SeedDisabled));
    }
    resolve_seed(&sharing.discovery.dns_seed, resolver).await
}

pub async fn resolve_seed<R: SeedResolver + ?Sized>(
    cfg: &DnsSeedConfig,
    resolver: &R,
) -> Result<SeedResolution> {
    let record = cfg.record_kind()?;
    let mut candidates = Vec::new();
    let mut ttl: Option<Duration> = None;
    let mut successes = 0usize;
    let mut last_error: Option<anyhow::Error> = None;

    if matches!(record, SeedRecord::Auto | SeedRecord::A) {
        match resolver.lookup_a(&cfg.host).await {
            Ok(records) => {
                successes += 1;
                for record in records {
                    ttl = min_ttl(ttl, record.ttl);
                    candidates.push(SocketAddr::new(IpAddr::V4(record.value), cfg.default_port));
                }
            }
            Err(err) => last_error = Some(err),
        }
    }

    if matches!(record, SeedRecord::Auto | SeedRecord::Aaaa) {
        match resolver.lookup_aaaa(&cfg.host).await {
            Ok(records) => {
                successes += 1;
                for record in records {
                    ttl = min_ttl(ttl, record.ttl);
                    candidates.push(SocketAddr::new(IpAddr::V6(record.value), cfg.default_port));
                }
            }
            Err(err) => last_error = Some(err),
        }
    }

    if matches!(record, SeedRecord::Auto | SeedRecord::Txt) {
        match resolver.lookup_txt(&cfg.host).await {
            Ok(records) => {
                successes += 1;
                let texts: Vec<String> =
                    records.iter().map(|record| record.value.clone()).collect();
                for record in &records {
                    ttl = min_ttl(ttl, record.ttl);
                }
                for target in parse_txt_records(&texts, cfg.default_port) {
                    match target {
                        TxtTarget::Addr(addr) => candidates.push(addr),
                        TxtTarget::Host { host, port } => {
                            match resolver.lookup_a(&host).await {
                                Ok(records) => {
                                    for record in records {
                                        ttl = min_ttl(ttl, record.ttl);
                                        candidates
                                            .push(SocketAddr::new(IpAddr::V4(record.value), port));
                                    }
                                }
                                Err(err) => last_error = Some(err),
                            }
                            match resolver.lookup_aaaa(&host).await {
                                Ok(records) => {
                                    for record in records {
                                        ttl = min_ttl(ttl, record.ttl);
                                        candidates
                                            .push(SocketAddr::new(IpAddr::V6(record.value), port));
                                    }
                                }
                                Err(err) => last_error = Some(err),
                            }
                        }
                    }
                }
            }
            Err(err) => last_error = Some(err),
        }
    }

    if successes == 0 {
        return Err(
            last_error.unwrap_or_else(|| anyhow::anyhow!("DNS seed resolution returned no answer"))
        );
    }

    Ok(SeedResolution {
        status: SeedStatus::Resolved,
        endpoints: normalize(candidates, cfg.max_endpoints),
        ttl: ttl.unwrap_or(Duration::ZERO),
    })
}

fn min_ttl(current: Option<Duration>, candidate: Duration) -> Option<Duration> {
    Some(match current {
        Some(value) => value.min(candidate),
        None => candidate,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TxtTarget {
    Addr(SocketAddr),
    Host { host: String, port: u16 },
}

fn parse_txt_records(texts: &[String], default_port: u16) -> Vec<TxtTarget> {
    let lines: Vec<&str> = texts
        .iter()
        .flat_map(|text| text.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let versioned = lines.iter().any(|line| line.eq_ignore_ascii_case("v1"));
    let mut tokens = Vec::new();
    if versioned {
        for line in lines {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim().eq_ignore_ascii_case("endpoint") {
                    tokens.push(value.trim());
                }
            }
        }
    } else {
        for line in lines {
            tokens.extend(line.split(|c: char| c.is_whitespace() || c == ','));
        }
    }
    tokens
        .into_iter()
        .filter(|token| !token.is_empty())
        .filter_map(|token| parse_txt_token(token, default_port))
        .collect()
}

fn parse_txt_token(token: &str, default_port: u16) -> Option<TxtTarget> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    if let Some(inner) = token.strip_prefix('[') {
        let (inside, rest) = inner.split_once(']')?;
        let ip: IpAddr = inside.parse().ok()?;
        let port = if rest.is_empty() {
            default_port
        } else {
            rest.strip_prefix(':')?.parse().ok()?
        };
        if port == 0 {
            return None;
        }
        return Some(TxtTarget::Addr(SocketAddr::new(ip, port)));
    }
    if let Ok(addr) = token.parse::<SocketAddr>() {
        return (addr.port() != 0).then_some(TxtTarget::Addr(addr));
    }
    if let Ok(ip) = token.parse::<IpAddr>() {
        return Some(TxtTarget::Addr(SocketAddr::new(ip, default_port)));
    }
    if let Some((host, port)) = token.rsplit_once(':') {
        if host.contains(':') {
            return None;
        }
        let port: u16 = port.parse().ok()?;
        if port == 0 || !is_valid_host(host) {
            return None;
        }
        return Some(TxtTarget::Host {
            host: host.to_string(),
            port,
        });
    }
    if is_valid_host(token) {
        return Some(TxtTarget::Host {
            host: token.to_string(),
            port: default_port,
        });
    }
    None
}

fn is_valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn normalize(candidates: Vec<SocketAddr>, max_endpoints: usize) -> Vec<Endpoint> {
    super::normalize_endpoints(candidates, Source::DnsSeed, max_endpoints, false)
}

#[derive(Debug, Clone, Default)]
pub struct RefreshBackoff {
    failures: u32,
}

impl RefreshBackoff {
    pub fn failures(&self) -> u32 {
        self.failures
    }

    pub fn on_success(&mut self, ttl: Duration, refresh_secs: u64) -> Duration {
        self.failures = 0;
        next_refresh(ttl, refresh_secs)
    }

    pub fn on_failure(&mut self) -> Duration {
        let exponent = self.failures.min(5);
        let secs = INITIAL_BACKOFF
            .as_secs()
            .saturating_mul(1u64 << exponent)
            .min(MAX_BACKOFF.as_secs());
        self.failures = self.failures.saturating_add(1);
        Duration::from_secs(secs)
    }
}

pub fn next_refresh(ttl: Duration, refresh_secs: u64) -> Duration {
    ttl.max(Duration::from_secs(refresh_secs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_resolver::proto::op::{Message, Query};
    use hickory_resolver::proto::rr::rdata::{A, AAAA, TXT};
    use hickory_resolver::proto::rr::{Name, RData, Record, RecordType};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    struct FixtureZone {
        name: Name,
        a: Vec<(Ipv4Addr, u32)>,
        aaaa: Vec<(Ipv6Addr, u32)>,
        txt: Vec<(String, u32)>,
    }

    impl FixtureZone {
        fn new() -> Self {
            Self {
                name: Name::from_ascii("seed.test.").expect("fixture name"),
                a: Vec::new(),
                aaaa: Vec::new(),
                txt: Vec::new(),
            }
        }
    }

    async fn spawn_dns_fixture(zone: Arc<Mutex<FixtureZone>>) -> SocketAddr {
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind fixture DNS socket");
        let addr = socket.local_addr().expect("fixture DNS address");
        tokio::spawn(async move {
            let mut buffer = [0u8; 1500];
            loop {
                let Ok((len, peer)) = socket.recv_from(&mut buffer).await else {
                    break;
                };
                let Ok(request) = Message::from_vec(&buffer[..len]) else {
                    continue;
                };
                let Some(query) = request.queries.first() else {
                    continue;
                };
                let response = {
                    let zone = zone.lock().expect("fixture zone lock");
                    build_dns_response(&request, query, &zone)
                };
                let Ok(bytes) = response.to_vec() else {
                    continue;
                };
                if socket.send_to(&bytes, peer).await.is_err() {
                    break;
                }
            }
        });
        addr
    }

    fn build_dns_response(request: &Message, query: &Query, zone: &FixtureZone) -> Message {
        let mut response = Message::response(request.metadata.id, request.metadata.op_code);
        response.metadata.authoritative = true;
        response.metadata.recursion_available = true;
        response.metadata.recursion_desired = request.metadata.recursion_desired;
        response.add_query(query.clone());
        if &zone.name != query.name() {
            return response;
        }
        let owner = query.name().clone();
        match query.query_type() {
            RecordType::A => {
                for (ip, ttl) in &zone.a {
                    response.add_answer(Record::from_rdata(owner.clone(), *ttl, RData::A(A(*ip))));
                }
            }
            RecordType::AAAA => {
                for (ip, ttl) in &zone.aaaa {
                    response.add_answer(Record::from_rdata(
                        owner.clone(),
                        *ttl,
                        RData::AAAA(AAAA(*ip)),
                    ));
                }
            }
            RecordType::TXT => {
                for (text, ttl) in &zone.txt {
                    let txt = TXT::try_new(std::iter::once(text.clone().into_bytes()))
                        .expect("fixture TXT record");
                    response.add_answer(Record::from_rdata(owner.clone(), *ttl, RData::TXT(txt)));
                }
            }
            _ => {}
        }
        response
    }

    fn fixture_config(addr: SocketAddr, record: &str) -> DnsSeedConfig {
        DnsSeedConfig {
            server: addr.to_string(),
            host: "seed.test".to_string(),
            record: record.to_string(),
            ..DnsSeedConfig::default()
        }
    }

    async fn resolve_fixture(cfg: &DnsSeedConfig) -> SeedResolution {
        let resolver = HickorySeedResolver::from_config(cfg).expect("configured resolver");
        tokio::time::timeout(Duration::from_secs(10), resolve_seed(cfg, &resolver))
            .await
            .expect("fixture DNS resolution timed out")
            .expect("fixture DNS resolution failed")
    }

    #[derive(Clone)]
    enum Answer<T> {
        Values(Vec<ResolvedRecord<T>>),
        Fail,
    }

    struct FakeResolver {
        a: Answer<Ipv4Addr>,
        aaaa: Answer<Ipv6Addr>,
        txt: Answer<String>,
        hosts: Vec<(String, Vec<IpAddr>)>,
        calls: AtomicUsize,
    }

    impl FakeResolver {
        fn empty() -> Self {
            Self {
                a: Answer::Values(Vec::new()),
                aaaa: Answer::Values(Vec::new()),
                txt: Answer::Values(Vec::new()),
                hosts: Vec::new(),
                calls: AtomicUsize::new(0),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        fn host_ips(&self, host: &str) -> Option<Vec<IpAddr>> {
            self.hosts
                .iter()
                .find(|(name, _)| name == host)
                .map(|(_, ips)| ips.clone())
        }
    }

    #[async_trait]
    impl SeedResolver for FakeResolver {
        async fn lookup_a(&self, host: &str) -> Result<Vec<ResolvedRecord<Ipv4Addr>>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(ips) = self.host_ips(host) {
                return Ok(ips
                    .into_iter()
                    .filter_map(|ip| match ip {
                        IpAddr::V4(ip) => Some(ResolvedRecord {
                            value: ip,
                            ttl: Duration::from_secs(60),
                        }),
                        IpAddr::V6(_) => None,
                    })
                    .collect());
            }
            match &self.a {
                Answer::Values(records) => Ok(records.clone()),
                Answer::Fail => anyhow::bail!("A lookup failed"),
            }
        }

        async fn lookup_aaaa(&self, host: &str) -> Result<Vec<ResolvedRecord<Ipv6Addr>>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(ips) = self.host_ips(host) {
                return Ok(ips
                    .into_iter()
                    .filter_map(|ip| match ip {
                        IpAddr::V6(ip) => Some(ResolvedRecord {
                            value: ip,
                            ttl: Duration::from_secs(60),
                        }),
                        IpAddr::V4(_) => None,
                    })
                    .collect());
            }
            match &self.aaaa {
                Answer::Values(records) => Ok(records.clone()),
                Answer::Fail => anyhow::bail!("AAAA lookup failed"),
            }
        }

        async fn lookup_txt(&self, _host: &str) -> Result<Vec<ResolvedRecord<String>>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.txt {
                Answer::Values(records) => Ok(records.clone()),
                Answer::Fail => anyhow::bail!("TXT lookup failed"),
            }
        }
    }

    fn record<T>(value: T, ttl: u64) -> ResolvedRecord<T> {
        ResolvedRecord {
            value,
            ttl: Duration::from_secs(ttl),
        }
    }

    fn seed_cfg(host: &str, record: &str) -> DnsSeedConfig {
        DnsSeedConfig {
            host: host.to_string(),
            record: record.to_string(),
            ..DnsSeedConfig::default()
        }
    }

    #[tokio::test]
    async fn applies_default_port_to_a_and_aaaa() {
        let mut fake = FakeResolver::empty();
        fake.a = Answer::Values(vec![record(Ipv4Addr::new(203, 0, 113, 10), 40)]);
        fake.aaaa = Answer::Values(vec![record(
            Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1),
            50,
        )]);

        let result = resolve_seed(&seed_cfg("seed.example", "auto"), &fake)
            .await
            .unwrap();
        assert_eq!(result.status, SeedStatus::Resolved);
        assert_eq!(result.ttl, Duration::from_secs(40));
        assert_eq!(result.endpoints.len(), 2);
        assert_eq!(
            result.endpoints[0].addr,
            "203.0.113.10:6881".parse().unwrap()
        );
        assert_eq!(
            result.endpoints[1].addr,
            "[2001:db8::1]:6881".parse().unwrap()
        );
        assert_eq!(result.endpoints[0].source, Source::DnsSeed);
    }

    #[tokio::test]
    async fn record_choice_restricts_answers() {
        let mut fake = FakeResolver::empty();
        fake.a = Answer::Values(vec![record(Ipv4Addr::new(203, 0, 113, 10), 40)]);
        fake.aaaa = Answer::Values(vec![record(
            Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 2),
            40,
        )]);
        fake.txt = Answer::Values(vec![record("203.0.113.11:7000".to_string(), 40)]);

        let result = resolve_seed(&seed_cfg("seed.example", "a"), &fake)
            .await
            .unwrap();
        assert_eq!(result.endpoints.len(), 1);
        assert_eq!(
            result.endpoints[0].addr,
            "203.0.113.10:6881".parse().unwrap()
        );
        assert_eq!(fake.calls(), 1);
    }

    #[tokio::test]
    async fn parses_v1_txt_and_ignores_unknown_keys() {
        let mut fake = FakeResolver::empty();
        fake.txt = Answer::Values(vec![record(
            "v1\nname=ignored\nendpoint=203.0.113.20:7000\nunknown=1".to_string(),
            120,
        )]);

        let result = resolve_seed(&seed_cfg("seed.example", "txt"), &fake)
            .await
            .unwrap();
        assert_eq!(result.ttl, Duration::from_secs(120));
        assert_eq!(result.endpoints.len(), 1);
        assert_eq!(
            result.endpoints[0].addr,
            "203.0.113.20:7000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn parses_bare_txt_list_and_portless_tokens() {
        let mut fake = FakeResolver::empty();
        fake.txt = Answer::Values(vec![record(
            "203.0.113.30\n203.0.113.31:7002, peer.example".to_string(),
            30,
        )]);
        fake.hosts = vec![(
            "peer.example".to_string(),
            vec!["203.0.113.32".parse().unwrap()],
        )];

        let result = resolve_seed(&seed_cfg("seed.example", "txt"), &fake)
            .await
            .unwrap();
        let addrs: Vec<SocketAddr> = result.endpoints.iter().map(|item| item.addr).collect();
        assert_eq!(
            addrs,
            vec![
                "203.0.113.30:6881".parse().unwrap(),
                "203.0.113.31:7002".parse().unwrap(),
                "203.0.113.32:6881".parse().unwrap(),
            ]
        );
    }

    #[tokio::test]
    async fn resolves_txt_hostnames_through_the_same_resolver() {
        let mut fake = FakeResolver::empty();
        fake.txt = Answer::Values(vec![record(
            "v1\nendpoint=peer.example:7001".to_string(),
            90,
        )]);
        fake.hosts = vec![(
            "peer.example".to_string(),
            vec![
                "203.0.113.40".parse().unwrap(),
                "2001:db8::40".parse().unwrap(),
            ],
        )];

        let mut cfg = seed_cfg("seed.example", "txt");
        cfg.default_port = 7000;
        let result = resolve_seed(&cfg, &fake).await.unwrap();
        let addrs: Vec<SocketAddr> = result.endpoints.iter().map(|item| item.addr).collect();
        assert_eq!(
            addrs,
            vec![
                "203.0.113.40:7001".parse().unwrap(),
                "[2001:db8::40]:7001".parse().unwrap(),
            ]
        );
        assert_eq!(result.ttl, Duration::from_secs(60));
    }

    #[tokio::test]
    async fn rejects_forbidden_addresses_and_malformed_tokens() {
        let mut fake = FakeResolver::empty();
        fake.a = Answer::Values(vec![
            record(Ipv4Addr::LOCALHOST, 30),
            record(Ipv4Addr::UNSPECIFIED, 30),
            record(Ipv4Addr::new(224, 0, 0, 1), 30),
            record(Ipv4Addr::BROADCAST, 30),
            record(Ipv4Addr::new(203, 0, 113, 50), 30),
        ]);
        fake.txt = Answer::Values(vec![record(
            "203.0.113.51:0\nbad host\n[::1]:6881\n[::]:6881".to_string(),
            30,
        )]);

        let result = resolve_seed(&seed_cfg("seed.example", "auto"), &fake)
            .await
            .unwrap();
        assert_eq!(result.endpoints.len(), 1);
        assert_eq!(
            result.endpoints[0].addr,
            "203.0.113.50:6881".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn deduplicates_and_truncates_deterministically() {
        let mut fake = FakeResolver::empty();
        fake.a = Answer::Values(vec![
            record(Ipv4Addr::new(203, 0, 113, 60), 40),
            record(Ipv4Addr::new(203, 0, 113, 60), 40),
            record(Ipv4Addr::new(203, 0, 113, 61), 40),
        ]);
        fake.aaaa = Answer::Values(vec![record(
            Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x60),
            40,
        )]);
        fake.txt = Answer::Values(vec![record(
            "203.0.113.61:6881\n203.0.113.62".to_string(),
            40,
        )]);

        let mut cfg = seed_cfg("seed.example", "auto");
        cfg.max_endpoints = 3;
        let result = resolve_seed(&cfg, &fake).await.unwrap();
        let addrs: Vec<SocketAddr> = result.endpoints.iter().map(|item| item.addr).collect();
        assert_eq!(
            addrs,
            vec![
                "203.0.113.60:6881".parse().unwrap(),
                "203.0.113.61:6881".parse().unwrap(),
                "[2001:db8::60]:6881".parse().unwrap(),
            ]
        );
    }

    #[tokio::test]
    async fn empty_answer_is_a_valid_result() {
        let fake = FakeResolver::empty();
        let result = resolve_seed(&seed_cfg("seed.example", "auto"), &fake)
            .await
            .unwrap();
        assert_eq!(result.status, SeedStatus::Resolved);
        assert!(result.endpoints.is_empty());
        assert_eq!(result.ttl, Duration::ZERO);
    }

    #[tokio::test]
    async fn all_answers_failing_is_an_error() {
        let mut fake = FakeResolver::empty();
        fake.a = Answer::Fail;
        fake.aaaa = Answer::Fail;
        fake.txt = Answer::Fail;
        assert!(resolve_seed(&seed_cfg("seed.example", "auto"), &fake)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn disabled_sharing_makes_no_resolver_call() {
        let fake = FakeResolver::empty();
        let sharing = SharingConfig {
            enabled: false,
            ..SharingConfig::default()
        };

        let result = resolve_seed_with_resolver(&sharing, &fake).await.unwrap();
        assert_eq!(result.status, SeedStatus::Disabled);
        assert!(result.endpoints.is_empty());
        assert_eq!(fake.calls(), 0);
    }

    #[tokio::test]
    async fn disabled_seed_makes_no_resolver_call() {
        let fake = FakeResolver::empty();
        let sharing = SharingConfig {
            enabled: true,
            discovery: crate::config::DiscoveryConfig {
                dns_seed: DnsSeedConfig {
                    enabled: false,
                    ..DnsSeedConfig::default()
                },
                ..Default::default()
            },
            ..SharingConfig::default()
        };

        let result = resolve_seed_with_resolver(&sharing, &fake).await.unwrap();
        assert_eq!(result.status, SeedStatus::SeedDisabled);
        assert_eq!(fake.calls(), 0);
    }

    #[test]
    fn builds_explicit_nameserver_without_network() {
        let cfg = DnsSeedConfig {
            server: "127.0.0.1:5399".to_string(),
            ..DnsSeedConfig::default()
        };
        assert!(HickorySeedResolver::from_config(&cfg).is_ok());
    }

    #[test]
    fn builds_system_resolver_without_network() {
        let cfg = DnsSeedConfig::default();
        assert!(HickorySeedResolver::from_config(&cfg).is_ok());
    }

    #[tokio::test]
    async fn resolve_from_config_is_inert_when_disabled() {
        let sharing = SharingConfig::default();
        let result = resolve_from_config(&sharing).await.unwrap();
        assert_eq!(result.status, SeedStatus::Disabled);
    }

    #[tokio::test]
    async fn fixture_serves_a_and_aaaa_with_default_port() {
        let zone = Arc::new(Mutex::new(FixtureZone::new()));
        {
            let mut zone = zone.lock().unwrap();
            zone.a.push((Ipv4Addr::new(192, 0, 2, 10), 120));
            zone.aaaa
                .push((Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x10), 90));
        }
        let addr = spawn_dns_fixture(zone).await;
        let result = resolve_fixture(&fixture_config(addr, "auto")).await;

        assert_eq!(result.status, SeedStatus::Resolved);
        assert_eq!(result.ttl, Duration::from_secs(90));
        let addrs: Vec<SocketAddr> = result.endpoints.iter().map(|item| item.addr).collect();
        assert_eq!(
            addrs,
            vec![
                "192.0.2.10:6881".parse().unwrap(),
                "[2001:db8::10]:6881".parse().unwrap(),
            ]
        );
        assert!(result
            .endpoints
            .iter()
            .all(|item| item.source == Source::DnsSeed));
    }

    #[tokio::test]
    async fn fixture_ttl_is_used_for_next_refresh() {
        let zone = Arc::new(Mutex::new(FixtureZone::new()));
        zone.lock()
            .unwrap()
            .a
            .push((Ipv4Addr::new(192, 0, 2, 11), 120));
        let addr = spawn_dns_fixture(zone).await;
        let result = resolve_fixture(&fixture_config(addr, "a")).await;

        assert_eq!(result.ttl, Duration::from_secs(120));
        assert_eq!(
            next_refresh(result.ttl, 60),
            Duration::from_secs(120),
            "the larger TTL wins"
        );
        assert_eq!(
            next_refresh(result.ttl, 300),
            Duration::from_secs(300),
            "the larger refresh interval wins"
        );
    }

    #[tokio::test]
    async fn fixture_serves_v1_txt_with_unknown_keys_ignored() {
        let zone = Arc::new(Mutex::new(FixtureZone::new()));
        zone.lock().unwrap().txt.push((
            "v1\nname=ignored\nendpoint=198.51.100.20:7100\ncomment=ignored".to_string(),
            60,
        ));
        let addr = spawn_dns_fixture(zone).await;
        let result = resolve_fixture(&fixture_config(addr, "txt")).await;

        assert_eq!(result.ttl, Duration::from_secs(60));
        let addrs: Vec<SocketAddr> = result.endpoints.iter().map(|item| item.addr).collect();
        assert_eq!(addrs, vec!["198.51.100.20:7100".parse().unwrap()]);
    }

    #[tokio::test]
    async fn fixture_serves_bare_txt_list() {
        let zone = Arc::new(Mutex::new(FixtureZone::new()));
        zone.lock().unwrap().txt.push((
            "198.51.100.30 198.51.100.31:7200, 198.51.100.32".to_string(),
            45,
        ));
        let addr = spawn_dns_fixture(zone).await;
        let result = resolve_fixture(&fixture_config(addr, "txt")).await;

        assert_eq!(result.ttl, Duration::from_secs(45));
        let addrs: Vec<SocketAddr> = result.endpoints.iter().map(|item| item.addr).collect();
        assert_eq!(
            addrs,
            vec![
                "198.51.100.30:6881".parse().unwrap(),
                "198.51.100.31:7200".parse().unwrap(),
                "198.51.100.32:6881".parse().unwrap(),
            ]
        );
    }

    #[tokio::test]
    async fn fixture_rotation_yields_updated_endpoints() {
        let zone = Arc::new(Mutex::new(FixtureZone::new()));
        zone.lock()
            .unwrap()
            .a
            .push((Ipv4Addr::new(192, 0, 2, 40), 30));
        let addr = spawn_dns_fixture(zone.clone()).await;
        let cfg = fixture_config(addr, "a");

        let first = resolve_fixture(&cfg).await;
        zone.lock().unwrap().a = vec![(Ipv4Addr::new(192, 0, 2, 41), 30)];
        let second = resolve_fixture(&cfg).await;

        let first_addrs: Vec<SocketAddr> = first.endpoints.iter().map(|item| item.addr).collect();
        let second_addrs: Vec<SocketAddr> = second.endpoints.iter().map(|item| item.addr).collect();
        assert_eq!(first_addrs, vec!["192.0.2.40:6881".parse().unwrap()]);
        assert_eq!(second_addrs, vec!["192.0.2.41:6881".parse().unwrap()]);
        assert_ne!(first_addrs, second_addrs);
    }

    #[test]
    fn refresh_is_not_earlier_than_ttl_or_interval() {
        assert_eq!(
            next_refresh(Duration::from_secs(10), 300),
            Duration::from_secs(300)
        );
        assert_eq!(
            next_refresh(Duration::from_secs(600), 300),
            Duration::from_secs(600)
        );
        let mut backoff = RefreshBackoff::default();
        assert_eq!(
            backoff.on_success(Duration::ZERO, 300),
            Duration::from_secs(300)
        );
        assert_eq!(backoff.failures(), 0);
    }

    #[test]
    fn failure_backoff_grows_and_is_capped() {
        let mut backoff = RefreshBackoff::default();
        let expected = [30, 60, 120, 240, 480, 900, 900];
        for secs in expected {
            assert_eq!(backoff.on_failure(), Duration::from_secs(secs));
        }
        assert_eq!(backoff.failures(), 7);
        assert_eq!(
            backoff.on_success(Duration::ZERO, 300),
            Duration::from_secs(300)
        );
        assert_eq!(backoff.failures(), 0);
        assert_eq!(backoff.on_failure(), Duration::from_secs(30));
    }
}
