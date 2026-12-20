use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// Counts and bounded admin detail for the sharing runtime. Counts are
/// complete; peer and endpoint lists are capped at 32 entries and are never
/// written to normal logs. Runtime stats do not store item ids or file contents.
#[derive(Debug)]
pub struct RuntimeStats {
    started: Instant,
    sessions_started: AtomicU64,
    sessions_stopped: AtomicU64,
    peers_connected: AtomicU64,
    peers_disconnected: AtomicU64,
    pieces_verified: AtomicU64,
    pieces_failed: AtomicU64,
    blocks_downloaded: AtomicU64,
    blocks_uploaded: AtomicU64,
    bytes_downloaded: AtomicU64,
    bytes_uploaded: AtomicU64,
    timeouts: AtomicU64,
    cancellations: AtomicU64,
    verification_failures: AtomicU64,
    bitmap_saves: AtomicU64,
    backoff_events: AtomicU64,
    connect_failures: AtomicU64,
    receive_errors: AtomicU64,
    malformed_messages: AtomicU64,
    disk_errors: AtomicU64,
    lock_written: AtomicU64,
    lock_failed: AtomicU64,
    paused: AtomicU64,
    cancelled: AtomicU64,
    stopped: AtomicU64,
    failed: AtomicU64,
    completed: AtomicU64,
}

impl Default for RuntimeStats {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeStats {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            sessions_started: AtomicU64::new(0),
            sessions_stopped: AtomicU64::new(0),
            peers_connected: AtomicU64::new(0),
            peers_disconnected: AtomicU64::new(0),
            pieces_verified: AtomicU64::new(0),
            pieces_failed: AtomicU64::new(0),
            blocks_downloaded: AtomicU64::new(0),
            blocks_uploaded: AtomicU64::new(0),
            bytes_downloaded: AtomicU64::new(0),
            bytes_uploaded: AtomicU64::new(0),
            timeouts: AtomicU64::new(0),
            cancellations: AtomicU64::new(0),
            verification_failures: AtomicU64::new(0),
            bitmap_saves: AtomicU64::new(0),
            backoff_events: AtomicU64::new(0),
            connect_failures: AtomicU64::new(0),
            receive_errors: AtomicU64::new(0),
            malformed_messages: AtomicU64::new(0),
            disk_errors: AtomicU64::new(0),
            lock_written: AtomicU64::new(0),
            lock_failed: AtomicU64::new(0),
            paused: AtomicU64::new(0),
            cancelled: AtomicU64::new(0),
            stopped: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            completed: AtomicU64::new(0),
        }
    }

    fn add(counter: &AtomicU64, value: u64) {
        counter.fetch_add(value, Ordering::Relaxed);
    }

    pub fn session_started(&self) {
        Self::add(&self.sessions_started, 1);
    }
    pub fn session_stopped(&self) {
        Self::add(&self.sessions_stopped, 1);
    }
    pub fn peer_connected(&self) {
        Self::add(&self.peers_connected, 1);
    }
    pub fn peer_disconnected(&self) {
        Self::add(&self.peers_disconnected, 1);
    }
    pub fn piece_verified(&self) {
        Self::add(&self.pieces_verified, 1);
    }
    pub fn block_received(&self, bytes: u64) {
        Self::add(&self.blocks_downloaded, 1);
        Self::add(&self.bytes_downloaded, bytes);
    }
    pub fn piece_failed(&self) {
        Self::add(&self.pieces_failed, 1);
        Self::add(&self.verification_failures, 1);
    }
    pub fn block_uploaded(&self, bytes: u64) {
        Self::add(&self.blocks_uploaded, 1);
        Self::add(&self.bytes_uploaded, bytes);
    }
    pub fn timeout(&self, count: u64) {
        Self::add(&self.timeouts, count);
    }
    pub fn cancelled(&self, count: u64) {
        Self::add(&self.cancellations, count);
    }
    pub fn bitmap_saved(&self) {
        Self::add(&self.bitmap_saves, 1);
    }
    pub fn backoff(&self) {
        Self::add(&self.backoff_events, 1);
    }
    pub fn connect_failed(&self) {
        Self::add(&self.connect_failures, 1);
        Self::add(&self.backoff_events, 1);
    }
    pub fn receive_error(&self) {
        Self::add(&self.receive_errors, 1);
    }
    pub fn malformed_message(&self) {
        Self::add(&self.malformed_messages, 1);
    }
    pub fn disk_error(&self) {
        Self::add(&self.disk_errors, 1);
    }
    pub fn lock_written(&self) {
        Self::add(&self.lock_written, 1);
    }
    pub fn lock_failed(&self) {
        Self::add(&self.lock_failed, 1);
    }
    pub fn outcome_paused(&self) {
        Self::add(&self.paused, 1);
    }
    pub fn outcome_cancelled(&self) {
        Self::add(&self.cancelled, 1);
    }
    pub fn outcome_stopped(&self) {
        Self::add(&self.stopped, 1);
    }
    pub fn outcome_failed(&self) {
        Self::add(&self.failed, 1);
    }
    pub fn outcome_completed(&self) {
        Self::add(&self.completed, 1);
    }

    pub fn snapshot(&self) -> RuntimeStatsSnapshot {
        let elapsed = self.started.elapsed().as_secs_f64().max(0.001);
        let down = self.bytes_downloaded.load(Ordering::Relaxed);
        let up = self.bytes_uploaded.load(Ordering::Relaxed);
        RuntimeStatsSnapshot {
            uptime_secs: self.started.elapsed().as_secs(),
            sessions_started: self.sessions_started.load(Ordering::Relaxed),
            sessions_stopped: self.sessions_stopped.load(Ordering::Relaxed),
            peers_connected: self.peers_connected.load(Ordering::Relaxed),
            peers_disconnected: self.peers_disconnected.load(Ordering::Relaxed),
            pieces_verified: self.pieces_verified.load(Ordering::Relaxed),
            pieces_failed: self.pieces_failed.load(Ordering::Relaxed),
            blocks_downloaded: self.blocks_downloaded.load(Ordering::Relaxed),
            blocks_uploaded: self.blocks_uploaded.load(Ordering::Relaxed),
            bytes_downloaded: down,
            bytes_uploaded: up,
            download_rate_bytes: (down as f64 / elapsed) as u64,
            upload_rate_bytes: (up as f64 / elapsed) as u64,
            timeouts: self.timeouts.load(Ordering::Relaxed),
            cancellations: self.cancellations.load(Ordering::Relaxed),
            verification_failures: self.verification_failures.load(Ordering::Relaxed),
            bitmap_saves: self.bitmap_saves.load(Ordering::Relaxed),
            backoff_events: self.backoff_events.load(Ordering::Relaxed),
            connect_failures: self.connect_failures.load(Ordering::Relaxed),
            receive_errors: self.receive_errors.load(Ordering::Relaxed),
            malformed_messages: self.malformed_messages.load(Ordering::Relaxed),
            disk_errors: self.disk_errors.load(Ordering::Relaxed),
            lock_written: self.lock_written.load(Ordering::Relaxed),
            lock_failed: self.lock_failed.load(Ordering::Relaxed),
            paused: self.paused.load(Ordering::Relaxed),
            cancelled: self.cancelled.load(Ordering::Relaxed),
            stopped: self.stopped.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            completed: self.completed.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RuntimeStatsSnapshot {
    pub uptime_secs: u64,
    pub sessions_started: u64,
    pub sessions_stopped: u64,
    pub peers_connected: u64,
    pub peers_disconnected: u64,
    pub pieces_verified: u64,
    pub pieces_failed: u64,
    pub blocks_downloaded: u64,
    pub blocks_uploaded: u64,
    pub bytes_downloaded: u64,
    pub bytes_uploaded: u64,
    pub download_rate_bytes: u64,
    pub upload_rate_bytes: u64,
    pub timeouts: u64,
    pub cancellations: u64,
    pub verification_failures: u64,
    pub bitmap_saves: u64,
    pub backoff_events: u64,
    pub connect_failures: u64,
    pub receive_errors: u64,
    pub malformed_messages: u64,
    pub disk_errors: u64,
    pub lock_written: u64,
    pub lock_failed: u64,
    pub paused: u64,
    pub cancelled: u64,
    pub stopped: u64,
    pub failed: u64,
    pub completed: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PeerDetail {
    pub addr: String,
    pub state: String,
    pub quality: i64,
    pub blocks_verified: u64,
    pub timeouts: u64,
    pub am_choking: bool,
    pub peer_choking: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct EndpointDetail {
    pub addr: String,
    pub source: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SessionProgressSnapshot {
    pub state: String,
    pub pieces_present: u64,
    pub pieces_missing: u64,
    pub pieces_failed: u64,
    pub peers_connecting: u64,
    pub peers_connected: u64,
    pub peers_choked: u64,
    pub peers_interested: u64,
    pub peers_requesting: u64,
    pub peers_banned: u64,
    pub endpoints: u64,
    /// Bounded details for the admin console: counts stay complete, lists are
    /// capped so a hostile swarm cannot inflate status responses.
    pub peer_details: Vec<PeerDetail>,
    pub endpoint_details: Vec<EndpointDetail>,
}

#[derive(Debug, Default)]
pub struct SessionProgress {
    inner: Mutex<SessionProgressSnapshot>,
}

impl SessionProgress {
    pub fn snapshot(&self) -> SessionProgressSnapshot {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    pub fn update<F>(&self, change: F)
    where
        F: FnOnce(&mut SessionProgressSnapshot),
    {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        change(&mut inner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_additive_and_snapshot_is_counts_only() {
        let stats = RuntimeStats::new();
        stats.session_started();
        stats.peer_connected();
        stats.block_received(1024);
        stats.piece_verified();
        stats.piece_failed();
        stats.timeout(2);
        stats.cancelled(1);
        stats.lock_written();
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.sessions_started, 1);
        assert_eq!(snapshot.peers_connected, 1);
        assert_eq!(snapshot.pieces_verified, 1);
        assert_eq!(snapshot.blocks_downloaded, 1);
        assert_eq!(snapshot.pieces_failed, 1);
        assert_eq!(snapshot.verification_failures, 1);
        assert_eq!(snapshot.timeouts, 2);
        assert_eq!(snapshot.cancellations, 1);
        assert_eq!(snapshot.bytes_downloaded, 1024);
        assert_eq!(snapshot.lock_written, 1);
    }

    #[test]
    fn session_progress_starts_empty_and_updates() {
        let progress = SessionProgress::default();
        assert_eq!(progress.snapshot().pieces_present, 0);
        progress.update(|value| {
            value.state = "running".to_string();
            value.pieces_present = 3;
            value.peers_requesting = 2;
        });
        let snapshot = progress.snapshot();
        assert_eq!(snapshot.state, "running");
        assert_eq!(snapshot.pieces_present, 3);
        assert_eq!(snapshot.peers_requesting, 2);
    }
}
