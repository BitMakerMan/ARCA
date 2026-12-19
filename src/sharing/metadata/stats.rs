use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct MetadataStats {
    fetches_started: AtomicU64,
    fetches_succeeded: AtomicU64,
    fetches_failed: AtomicU64,
    metadata_bytes: AtomicU64,
    parsed_pieces: AtomicU64,
    parse_rejections: AtomicU64,
}

impl MetadataStats {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(counter: &AtomicU64, value: u64) {
        counter.fetch_add(value, Ordering::Relaxed);
    }

    pub fn fetch_started(&self) {
        Self::add(&self.fetches_started, 1);
    }

    pub fn fetch_succeeded(&self, bytes: u64) {
        Self::add(&self.fetches_succeeded, 1);
        Self::add(&self.metadata_bytes, bytes);
    }

    pub fn fetch_failed(&self) {
        Self::add(&self.fetches_failed, 1);
    }

    pub fn parsed(&self, pieces: u64) {
        Self::add(&self.parsed_pieces, pieces);
    }

    pub fn parse_rejected(&self) {
        Self::add(&self.parse_rejections, 1);
    }

    pub fn snapshot(&self) -> MetadataStatsSnapshot {
        MetadataStatsSnapshot {
            fetches_started: self.fetches_started.load(Ordering::Relaxed),
            fetches_succeeded: self.fetches_succeeded.load(Ordering::Relaxed),
            fetches_failed: self.fetches_failed.load(Ordering::Relaxed),
            metadata_bytes: self.metadata_bytes.load(Ordering::Relaxed),
            parsed_pieces: self.parsed_pieces.load(Ordering::Relaxed),
            parse_rejections: self.parse_rejections.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MetadataStatsSnapshot {
    pub fetches_started: u64,
    pub fetches_succeeded: u64,
    pub fetches_failed: u64,
    pub metadata_bytes: u64,
    pub parsed_pieces: u64,
    pub parse_rejections: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_additive_and_counts_only() {
        let stats = MetadataStats::new();
        stats.fetch_started();
        stats.fetch_succeeded(512);
        stats.parsed(4);
        stats.fetch_started();
        stats.fetch_failed();
        stats.parse_rejected();
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.fetches_started, 2);
        assert_eq!(snapshot.fetches_succeeded, 1);
        assert_eq!(snapshot.fetches_failed, 1);
        assert_eq!(snapshot.metadata_bytes, 512);
        assert_eq!(snapshot.parsed_pieces, 4);
        assert_eq!(snapshot.parse_rejections, 1);
    }
}
