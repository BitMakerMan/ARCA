use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct DiscoveryStats {
    inner: Arc<StatsInner>,
}

#[derive(Debug, Default)]
struct StatsInner {
    lookups: AtomicU64,
    seed_endpoints: AtomicU64,
    seed_failures: AtomicU64,
    seed_latency_micros: AtomicU64,
    dht_endpoints: AtomicU64,
    dht_failures: AtomicU64,
    dht_latency_micros: AtomicU64,
    dht_fallbacks: AtomicU64,
    pex_accepted: AtomicU64,
    pex_dropped: AtomicU64,
    caps_hit: AtomicU64,
    announce_allowed: AtomicU64,
    announce_refused: AtomicU64,
    stage_timeouts: AtomicU64,
    total_duration_micros: AtomicU64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DiscoveryStatsSnapshot {
    pub lookups: u64,
    pub seed_endpoints: u64,
    pub seed_failures: u64,
    pub seed_latency: Duration,
    pub dht_endpoints: u64,
    pub dht_failures: u64,
    pub dht_latency: Duration,
    pub dht_fallbacks: u64,
    pub pex_accepted: u64,
    pub pex_dropped: u64,
    pub caps_hit: u64,
    pub announce_allowed: u64,
    pub announce_refused: u64,
    pub stage_timeouts: u64,
    pub total_duration: Duration,
}

impl DiscoveryStats {
    pub fn snapshot(&self) -> DiscoveryStatsSnapshot {
        let inner = &self.inner;
        DiscoveryStatsSnapshot {
            lookups: load(&inner.lookups),
            seed_endpoints: load(&inner.seed_endpoints),
            seed_failures: load(&inner.seed_failures),
            seed_latency: micros(load(&inner.seed_latency_micros)),
            dht_endpoints: load(&inner.dht_endpoints),
            dht_failures: load(&inner.dht_failures),
            dht_latency: micros(load(&inner.dht_latency_micros)),
            dht_fallbacks: load(&inner.dht_fallbacks),
            pex_accepted: load(&inner.pex_accepted),
            pex_dropped: load(&inner.pex_dropped),
            caps_hit: load(&inner.caps_hit),
            announce_allowed: load(&inner.announce_allowed),
            announce_refused: load(&inner.announce_refused),
            stage_timeouts: load(&inner.stage_timeouts),
            total_duration: micros(load(&inner.total_duration_micros)),
        }
    }

    pub fn record_lookup(&self) {
        add(&self.inner.lookups, 1);
    }

    pub fn add_seed_endpoints(&self, count: u64) {
        add(&self.inner.seed_endpoints, count);
    }

    pub fn record_seed_failure(&self) {
        add(&self.inner.seed_failures, 1);
    }

    pub fn add_seed_latency(&self, latency: Duration) {
        add(&self.inner.seed_latency_micros, duration_micros(latency));
    }

    pub fn add_dht_endpoints(&self, count: u64) {
        add(&self.inner.dht_endpoints, count);
    }

    pub fn record_dht_failure(&self) {
        add(&self.inner.dht_failures, 1);
    }

    pub fn add_dht_latency(&self, latency: Duration) {
        add(&self.inner.dht_latency_micros, duration_micros(latency));
    }

    pub fn record_dht_fallback(&self) {
        add(&self.inner.dht_fallbacks, 1);
    }

    pub fn add_pex_accepted(&self, count: u64) {
        add(&self.inner.pex_accepted, count);
    }

    pub fn add_pex_dropped(&self, count: u64) {
        add(&self.inner.pex_dropped, count);
    }

    pub fn record_cap_hit(&self) {
        add(&self.inner.caps_hit, 1);
    }

    pub fn record_announce_allowed(&self) {
        add(&self.inner.announce_allowed, 1);
    }

    pub fn record_announce_refused(&self) {
        add(&self.inner.announce_refused, 1);
    }

    pub fn record_stage_timeout(&self) {
        add(&self.inner.stage_timeouts, 1);
    }

    pub fn add_total_duration(&self, duration: Duration) {
        add(&self.inner.total_duration_micros, duration_micros(duration));
    }
}

fn load(counter: &AtomicU64) -> u64 {
    counter.load(Ordering::Relaxed)
}

fn add(counter: &AtomicU64, value: u64) {
    counter.fetch_add(value, Ordering::Relaxed);
}

fn duration_micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn micros(value: u64) -> Duration {
    Duration::from_micros(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_start_at_zero() {
        let snapshot = DiscoveryStats::default().snapshot();
        assert_eq!(snapshot, DiscoveryStatsSnapshot::default());
    }

    #[test]
    fn counters_accumulate_across_clones() {
        let stats = DiscoveryStats::default();
        let clone = stats.clone();
        clone.record_lookup();
        clone.add_seed_endpoints(2);
        clone.record_seed_failure();
        clone.add_seed_latency(Duration::from_millis(5));
        clone.add_dht_endpoints(3);
        clone.record_dht_failure();
        clone.add_dht_latency(Duration::from_millis(7));
        clone.record_dht_fallback();
        clone.add_pex_accepted(4);
        clone.add_pex_dropped(5);
        clone.record_cap_hit();
        clone.record_announce_allowed();
        clone.record_announce_refused();
        clone.record_stage_timeout();
        clone.add_total_duration(Duration::from_millis(11));

        let snapshot = stats.snapshot();
        assert_eq!(snapshot.lookups, 1);
        assert_eq!(snapshot.seed_endpoints, 2);
        assert_eq!(snapshot.seed_failures, 1);
        assert_eq!(snapshot.seed_latency, Duration::from_millis(5));
        assert_eq!(snapshot.dht_endpoints, 3);
        assert_eq!(snapshot.dht_failures, 1);
        assert_eq!(snapshot.dht_latency, Duration::from_millis(7));
        assert_eq!(snapshot.dht_fallbacks, 1);
        assert_eq!(snapshot.pex_accepted, 4);
        assert_eq!(snapshot.pex_dropped, 5);
        assert_eq!(snapshot.caps_hit, 1);
        assert_eq!(snapshot.announce_allowed, 1);
        assert_eq!(snapshot.announce_refused, 1);
        assert_eq!(snapshot.stage_timeouts, 1);
        assert_eq!(snapshot.total_duration, Duration::from_millis(11));
    }

    #[test]
    fn counters_saturate_duration_conversion() {
        let stats = DiscoveryStats::default();
        stats.add_seed_latency(Duration::from_secs(u64::MAX));
        assert_eq!(
            stats.snapshot().seed_latency,
            Duration::from_micros(u64::MAX)
        );
    }
}
