use crate::discovery::peer_set::PeerSet;
use crate::discovery::{normalize_endpoints, Endpoint, Source};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub const DEFAULT_PEX_INTERVAL: Duration = Duration::from_secs(60);
pub const DEFAULT_MAX_PEX_PEERS: usize = 50;

pub struct DiscoveryBridge {
    peers: PeerSet,
    max_pex_peers: usize,
    pex_interval: Duration,
    pex_active: bool,
    extension_peers: usize,
    last_pex: Option<Instant>,
}

impl DiscoveryBridge {
    pub fn new(cap: usize, max_pex_peers: usize) -> Self {
        Self {
            peers: PeerSet::new(cap),
            max_pex_peers: max_pex_peers.max(1),
            pex_interval: DEFAULT_PEX_INTERVAL,
            pex_active: false,
            extension_peers: 0,
            last_pex: None,
        }
    }

    pub fn with_pex_interval(mut self, interval: Duration) -> Self {
        self.pex_interval = interval;
        self
    }

    pub fn cap(&self) -> usize {
        self.peers.cap()
    }

    pub fn len(&self) -> usize {
        self.peers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }

    pub fn contains(&self, addr: &SocketAddr) -> bool {
        self.peers.contains(addr)
    }

    pub fn peer_set(&self) -> &PeerSet {
        &self.peers
    }

    pub fn insert_endpoints(&mut self, now: Instant, endpoints: &[Endpoint]) -> usize {
        self.peers.insert_endpoints(now, endpoints)
    }

    pub fn insert_pex(&mut self, now: Instant, addrs: &[SocketAddr]) -> usize {
        let endpoints =
            normalize_endpoints(addrs.iter().copied(), Source::Pex, self.max_pex_peers, true);
        self.peers.insert_endpoints(now, &endpoints)
    }

    pub fn record_attempt(&mut self, now: Instant, addr: &SocketAddr) -> bool {
        self.peers.record_attempt(now, addr)
    }

    pub fn record_failure(&mut self, now: Instant, addr: &SocketAddr) -> bool {
        self.peers.record_failure(now, addr)
    }

    pub fn record_success(&mut self, now: Instant, addr: &SocketAddr) -> bool {
        self.peers.record_success(now, addr)
    }

    pub fn ready(&self, now: Instant) -> Vec<Endpoint> {
        self.peers.ready(now)
    }

    pub fn endpoints(&self) -> Vec<Endpoint> {
        self.peers.endpoints()
    }

    pub fn prune(&mut self, now: Instant) -> usize {
        self.peers.prune(now)
    }

    pub fn peer_connected(&mut self, now: Instant, supports_extensions: bool) {
        if !supports_extensions {
            return;
        }
        self.extension_peers = self.extension_peers.saturating_add(1);
        if self.extension_peers == 1 {
            self.pex_active = true;
            self.last_pex = Some(now);
        }
    }

    pub fn peer_disconnected(&mut self) {
        self.extension_peers = self.extension_peers.saturating_sub(1);
        if self.extension_peers == 0 {
            self.pex_active = false;
            self.last_pex = None;
        }
    }

    pub fn pex_active(&self) -> bool {
        self.pex_active
    }

    pub fn extension_peers(&self) -> usize {
        self.extension_peers
    }

    pub fn pex_due(&self, now: Instant) -> bool {
        if !self.pex_active {
            return false;
        }
        self.last_pex
            .map(|last| now.saturating_duration_since(last) >= self.pex_interval)
            .unwrap_or(true)
    }

    pub fn take_pex_due(&mut self, now: Instant) -> bool {
        if !self.pex_due(now) {
            return false;
        }
        self.last_pex = Some(now);
        true
    }

    pub fn pex_candidates(&self, now: Instant, limit: usize) -> Vec<Endpoint> {
        let mut ready = self.peers.ready(now);
        ready.truncate(limit);
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::Endpoint;

    fn addr(last: u8) -> SocketAddr {
        format!("127.0.0.1:{}", 7000 + last as u16).parse().unwrap()
    }

    fn endpoint(last: u8, source: Source) -> Endpoint {
        Endpoint::new(addr(last), source)
    }

    #[test]
    fn pex_starts_with_the_first_extension_peer_and_stops_with_the_last() {
        let now = Instant::now();
        let mut bridge = DiscoveryBridge::new(8, 8);
        assert!(!bridge.pex_active());
        bridge.peer_connected(now, false);
        assert!(!bridge.pex_active());
        bridge.peer_connected(now, true);
        assert!(bridge.pex_active());
        assert_eq!(bridge.extension_peers(), 1);
        bridge.peer_connected(now, true);
        assert_eq!(bridge.extension_peers(), 2);
        bridge.peer_disconnected();
        assert!(bridge.pex_active());
        bridge.peer_disconnected();
        assert!(!bridge.pex_active());
    }

    #[test]
    fn pex_interval_is_bounded() {
        let now = Instant::now();
        let mut bridge = DiscoveryBridge::new(8, 8).with_pex_interval(Duration::from_secs(10));
        bridge.peer_connected(now, true);
        assert!(!bridge.pex_due(now + Duration::from_secs(9)));
        assert!(bridge.pex_due(now + Duration::from_secs(10)));
        assert!(bridge.take_pex_due(now + Duration::from_secs(10)));
        assert!(!bridge.pex_due(now + Duration::from_secs(11)));
    }

    #[test]
    fn pex_endpoints_are_normalized_and_capped() {
        let now = Instant::now();
        let mut bridge = DiscoveryBridge::new(8, 3);
        let added = bridge.insert_pex(now, &[addr(1), addr(1), addr(2), addr(3), addr(4), addr(5)]);
        assert_eq!(added, 3);
        assert_eq!(bridge.len(), 3);
        assert!(bridge.contains(&addr(1)));
        assert!(bridge.contains(&addr(2)));
        assert!(bridge.contains(&addr(3)));
    }

    #[test]
    fn discovery_endpoints_and_backoff_are_reused() {
        let now = Instant::now();
        let mut bridge = DiscoveryBridge::new(4, 4);
        let inserted = bridge.insert_endpoints(
            now,
            &[
                endpoint(10, Source::DnsSeed),
                endpoint(11, Source::Dht),
                endpoint(12, Source::Pex),
            ],
        );
        assert_eq!(inserted, 3);
        assert_eq!(bridge.ready(now).len(), 3);
        assert!(bridge.record_attempt(now, &addr(10)));
        assert!(bridge.record_failure(now, &addr(10)));
        let ready = bridge.ready(now);
        assert_eq!(ready.len(), 2);
        assert!(ready.iter().all(|endpoint| endpoint.addr != addr(10)));
        assert!(bridge.record_success(now + Duration::from_secs(30), &addr(10)));
        assert_eq!(bridge.ready(now + Duration::from_secs(30)).len(), 3);
    }
}
