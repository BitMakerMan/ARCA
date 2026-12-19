use super::{normalize_addr, Endpoint, Source};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub const PEER_INITIAL_BACKOFF: Duration = Duration::from_secs(30);
pub const PEER_MAX_BACKOFF: Duration = Duration::from_secs(15 * 60);
pub const DNS_SEED_TTL: Duration = Duration::from_secs(15 * 60);
pub const DHT_TTL: Duration = Duration::from_secs(30 * 60);
pub const PEX_TTL: Duration = Duration::from_secs(10 * 60);
pub const STATIC_TTL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PeerState {
    Candidate,
    Connecting,
    Connected,
    Failed,
}

#[derive(Debug, Clone)]
pub struct PeerEntry {
    pub addr: SocketAddr,
    pub sources: BTreeSet<Source>,
    pub first_seen: Instant,
    pub last_seen: Instant,
    pub expires_at: Instant,
    pub state: PeerState,
    pub attempts: u32,
    pub next_attempt: Instant,
}

impl PeerEntry {
    pub fn best_source(&self) -> Option<Source> {
        self.sources
            .iter()
            .copied()
            .max_by_key(|source| source.priority())
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now >= self.expires_at
    }

    pub fn is_failed(&self) -> bool {
        self.state == PeerState::Failed
    }

    pub fn is_ready(&self, now: Instant) -> bool {
        if self.is_expired(now) {
            return false;
        }
        match self.state {
            PeerState::Connecting | PeerState::Failed => now >= self.next_attempt,
            PeerState::Candidate | PeerState::Connected => true,
        }
    }
}

pub fn source_ttl(source: Source) -> Duration {
    match source {
        Source::DnsSeed => DNS_SEED_TTL,
        Source::Dht => DHT_TTL,
        Source::Pex => PEX_TTL,
        Source::Static => STATIC_TTL,
    }
}

pub fn attempt_backoff(attempts: u32) -> Duration {
    let exponent = attempts.saturating_sub(1).min(5);
    let secs = PEER_INITIAL_BACKOFF
        .as_secs()
        .saturating_mul(1u64 << exponent)
        .min(PEER_MAX_BACKOFF.as_secs());
    Duration::from_secs(secs)
}

#[derive(Debug, Clone)]
pub struct PeerSet {
    entries: HashMap<SocketAddr, PeerEntry>,
    cap: usize,
}

impl PeerSet {
    pub fn new(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            cap: cap.max(1),
        }
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, addr: &SocketAddr) -> bool {
        self.entries.contains_key(addr)
    }

    pub fn get(&self, addr: &SocketAddr) -> Option<&PeerEntry> {
        self.entries.get(addr)
    }

    pub fn entries(&self) -> impl Iterator<Item = &PeerEntry> {
        self.entries.values()
    }

    pub fn provenance(&self, addr: &SocketAddr) -> Option<&BTreeSet<Source>> {
        self.entries.get(addr).map(|entry| &entry.sources)
    }

    pub fn insert(&mut self, now: Instant, endpoint: Endpoint) -> bool {
        self.insert_with_ttl(
            now,
            endpoint.addr,
            endpoint.source,
            source_ttl(endpoint.source),
        )
    }

    pub fn insert_with_ttl(
        &mut self,
        now: Instant,
        addr: SocketAddr,
        source: Source,
        ttl: Duration,
    ) -> bool {
        let Some(addr) = normalize_addr(addr, true) else {
            return false;
        };
        let expiry = now + ttl;
        match self.entries.get_mut(&addr) {
            Some(entry) => {
                entry.sources.insert(source);
                entry.last_seen = now;
                entry.expires_at = entry.expires_at.max(expiry);
            }
            None => {
                let mut sources = BTreeSet::new();
                sources.insert(source);
                self.entries.insert(
                    addr,
                    PeerEntry {
                        addr,
                        sources,
                        first_seen: now,
                        last_seen: now,
                        expires_at: expiry,
                        state: PeerState::Candidate,
                        attempts: 0,
                        next_attempt: now,
                    },
                );
            }
        }
        self.enforce_cap();
        self.entries.contains_key(&addr)
    }

    pub fn insert_endpoints(&mut self, now: Instant, endpoints: &[Endpoint]) -> usize {
        endpoints
            .iter()
            .filter(|endpoint| self.insert(now, (*endpoint).clone()))
            .count()
    }

    pub fn prune(&mut self, now: Instant) -> usize {
        let before = self.entries.len();
        self.entries.retain(|_, entry| !entry.is_expired(now));
        before - self.entries.len()
    }

    pub fn record_attempt(&mut self, now: Instant, addr: &SocketAddr) -> bool {
        let Some(entry) = self.entries.get_mut(addr) else {
            return false;
        };
        entry.attempts = entry.attempts.saturating_add(1);
        entry.state = PeerState::Connecting;
        entry.next_attempt = now + attempt_backoff(entry.attempts);
        true
    }

    pub fn record_failure(&mut self, now: Instant, addr: &SocketAddr) -> bool {
        let Some(entry) = self.entries.get_mut(addr) else {
            return false;
        };
        entry.state = PeerState::Failed;
        let attempts = entry.attempts.max(1);
        entry.next_attempt = now + attempt_backoff(attempts);
        true
    }

    pub fn record_success(&mut self, now: Instant, addr: &SocketAddr) -> bool {
        let Some(entry) = self.entries.get_mut(addr) else {
            return false;
        };
        entry.state = PeerState::Connected;
        entry.attempts = 0;
        entry.last_seen = now;
        entry.next_attempt = now;
        let ttl = entry.best_source().map(source_ttl).unwrap_or(DNS_SEED_TTL);
        entry.expires_at = entry.expires_at.max(now + ttl);
        true
    }

    pub fn endpoints(&self) -> Vec<Endpoint> {
        let mut endpoints: Vec<Endpoint> = self
            .entries
            .values()
            .map(|entry| Endpoint::new(entry.addr, entry.best_source().unwrap_or(Source::Static)))
            .collect();
        endpoints.sort_by(|left, right| {
            right
                .source
                .priority()
                .cmp(&left.source.priority())
                .then_with(|| left.addr.cmp(&right.addr))
        });
        endpoints
    }

    pub fn ready(&self, now: Instant) -> Vec<Endpoint> {
        let mut endpoints: Vec<Endpoint> = self
            .entries
            .values()
            .filter(|entry| entry.is_ready(now))
            .map(|entry| Endpoint::new(entry.addr, entry.best_source().unwrap_or(Source::Static)))
            .collect();
        endpoints.sort_by(|left, right| {
            right
                .source
                .priority()
                .cmp(&left.source.priority())
                .then_with(|| left.addr.cmp(&right.addr))
        });
        endpoints
    }

    fn enforce_cap(&mut self) {
        if self.entries.len() <= self.cap {
            return;
        }
        let mut ranked: Vec<(u8, std::cmp::Reverse<u8>, Instant, SocketAddr)> = self
            .entries
            .values()
            .map(|entry| {
                (
                    u8::from(entry.is_failed()),
                    std::cmp::Reverse(
                        entry
                            .sources
                            .iter()
                            .map(|s| s.priority())
                            .max()
                            .unwrap_or(0),
                    ),
                    entry.first_seen,
                    entry.addr,
                )
            })
            .collect();
        ranked.sort_unstable();
        let keep: HashSet<SocketAddr> = ranked
            .into_iter()
            .take(self.cap)
            .map(|(_, _, _, addr)| addr)
            .collect();
        self.entries.retain(|addr, _| keep.contains(addr));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    fn addr(value: &str) -> SocketAddr {
        value.parse().unwrap()
    }

    fn endpoint(value: &str, source: Source) -> Endpoint {
        Endpoint::new(addr(value), source)
    }

    #[test]
    fn dedupes_across_sources_and_unions_provenance() {
        let base = Instant::now();
        let mut set = PeerSet::new(8);
        assert!(set.insert(base, endpoint("203.0.113.10:6881", Source::DnsSeed)));
        assert!(set.insert(
            base + Duration::from_secs(5),
            endpoint("203.0.113.10:6881", Source::Dht)
        ));
        assert!(set.insert(
            base + Duration::from_secs(10),
            endpoint("203.0.113.10:6881", Source::Pex)
        ));

        assert_eq!(set.len(), 1);
        let entry = set.get(&addr("203.0.113.10:6881")).unwrap();
        assert_eq!(
            entry.sources,
            BTreeSet::from([Source::DnsSeed, Source::Dht, Source::Pex])
        );
        assert_eq!(entry.best_source(), Some(Source::DnsSeed));
        assert_eq!(entry.first_seen, base);
        assert_eq!(entry.last_seen, base + Duration::from_secs(10));
    }

    #[test]
    fn normalizes_ipv4_mapped_addresses() {
        let base = Instant::now();
        let mut set = PeerSet::new(8);
        assert!(set.insert(
            base,
            Endpoint::new(
                SocketAddr::new(IpAddr::V6("::ffff:203.0.113.11".parse().unwrap()), 6881),
                Source::Dht
            )
        ));
        assert!(set.contains(&addr("203.0.113.11:6881")));
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn rejects_unusable_addresses() {
        let base = Instant::now();
        let mut set = PeerSet::new(8);
        for candidate in [
            SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 6881),
            SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), 6881),
            addr("203.0.113.12:0"),
            addr("224.0.0.1:6881"),
        ] {
            assert!(!set.insert(base, Endpoint::new(candidate, Source::Dht)));
        }
        assert!(set.is_empty());
    }

    #[test]
    fn cap_prefers_high_priority_and_evicts_failed_entries() {
        let base = Instant::now();
        let mut set = PeerSet::new(2);
        assert!(set.insert(base, endpoint("203.0.113.20:6881", Source::Static)));
        assert!(set.insert(base, endpoint("203.0.113.21:6881", Source::DnsSeed)));
        // Peer-supplied endpoints must not evict operator-provided ones.
        assert!(!set.insert(base, endpoint("203.0.113.22:6881", Source::Pex)));
        assert_eq!(set.len(), 2);
        assert!(set.contains(&addr("203.0.113.21:6881")));
        assert!(!set.contains(&addr("203.0.113.22:6881")));

        assert!(set.insert(base, endpoint("203.0.113.23:6881", Source::Static)));
        assert_eq!(set.len(), 2);
        assert!(set.contains(&addr("203.0.113.20:6881")));
        assert!(set.contains(&addr("203.0.113.23:6881")));
        assert!(!set.contains(&addr("203.0.113.21:6881")));
        assert!(!set.contains(&addr("203.0.113.22:6881")));

        let mut set = PeerSet::new(1);
        assert!(set.insert(base, endpoint("203.0.113.30:6881", Source::DnsSeed)));
        set.record_failure(base, &addr("203.0.113.30:6881"));
        assert!(set.insert(base, endpoint("203.0.113.31:6881", Source::Dht)));
        assert_eq!(set.len(), 1);
        assert!(set.contains(&addr("203.0.113.31:6881")));
    }

    #[test]
    fn prunes_expired_entries_lazily() {
        let base = Instant::now();
        let mut set = PeerSet::new(8);
        assert!(set.insert_with_ttl(
            base,
            addr("203.0.113.40:6881"),
            Source::Pex,
            Duration::from_secs(10)
        ));
        assert!(set.insert_with_ttl(
            base,
            addr("203.0.113.41:6881"),
            Source::Static,
            Duration::from_secs(60)
        ));
        assert_eq!(set.prune(base + Duration::from_secs(9)), 0);
        assert_eq!(set.prune(base + Duration::from_secs(11)), 1);
        assert_eq!(set.len(), 1);
        assert!(set.contains(&addr("203.0.113.41:6881")));
    }

    #[test]
    fn record_failure_applies_exponential_backoff() {
        let base = Instant::now();
        let mut set = PeerSet::new(8);
        let peer = addr("203.0.113.50:6881");
        assert!(set.insert(base, endpoint("203.0.113.50:6881", Source::Dht)));
        assert!(set.record_attempt(base, &peer));
        assert_eq!(set.get(&peer).unwrap().attempts, 1);
        assert_eq!(set.get(&peer).unwrap().state, PeerState::Connecting);
        assert!(!set.get(&peer).unwrap().is_ready(base));

        assert!(set.record_failure(base, &peer));
        let entry = set.get(&peer).unwrap();
        assert_eq!(entry.state, PeerState::Failed);
        assert_eq!(entry.next_attempt, base + Duration::from_secs(30));
        assert!(!entry.is_ready(base + Duration::from_secs(29)));
        assert!(entry.is_ready(base + Duration::from_secs(30)));

        assert!(set.record_attempt(base + Duration::from_secs(30), &peer));
        assert!(set.record_failure(base + Duration::from_secs(30), &peer));
        assert_eq!(
            set.get(&peer).unwrap().next_attempt,
            base + Duration::from_secs(90)
        );

        assert!(set.record_success(base + Duration::from_secs(100), &peer));
        let entry = set.get(&peer).unwrap();
        assert_eq!(entry.state, PeerState::Connected);
        assert_eq!(entry.attempts, 0);
        assert_eq!(entry.next_attempt, base + Duration::from_secs(100));
    }

    #[test]
    fn failed_entries_stay_until_backoff_elapses() {
        let base = Instant::now();
        let mut set = PeerSet::new(8);
        assert!(set.insert(base, endpoint("203.0.113.60:6881", Source::Pex)));
        set.record_failure(base, &addr("203.0.113.60:6881"));
        assert!(set.ready(base).is_empty());
        assert_eq!(set.ready(base + Duration::from_secs(30)).len(), 1);
    }

    #[test]
    fn source_expiry_budgets_are_ordered() {
        assert!(PEX_TTL < DHT_TTL);
        assert!(DHT_TTL > DNS_SEED_TTL);
        assert!(STATIC_TTL > DHT_TTL);
        assert_eq!(attempt_backoff(1), Duration::from_secs(30));
        assert_eq!(attempt_backoff(2), Duration::from_secs(60));
        assert_eq!(attempt_backoff(10), PEER_MAX_BACKOFF);
    }
}
