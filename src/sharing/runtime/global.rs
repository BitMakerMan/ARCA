use serde::Serialize;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Reason a new sharing connection was rejected by the process-wide gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalRejection {
    Concurrency,
    Rate,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct GlobalLimitStatsSnapshot {
    pub active_connections: u64,
    pub max_connections: u64,
    pub connection_rate_per_sec: u64,
    pub connection_attempts: u64,
    pub rejected_concurrency: u64,
    pub rejected_rate: u64,
}

#[derive(Debug)]
struct RateWindow {
    started: Option<Instant>,
    used: u64,
}

/// Process-wide connection gate shared by all sharing sessions. It bounds both
/// concurrent active peer connections and the rate of new connection attempts
/// or accepted inbound connections. Permits release their slot on drop.
#[derive(Debug)]
pub struct GlobalConnectionGate {
    max_connections: usize,
    rate_per_sec: u64,
    active: AtomicUsize,
    attempts: AtomicU64,
    rejected_concurrency: AtomicU64,
    rejected_rate: AtomicU64,
    window: Mutex<RateWindow>,
}

impl GlobalConnectionGate {
    pub fn new(max_connections: usize, rate_per_sec: u64) -> Self {
        Self {
            max_connections: max_connections.max(1),
            rate_per_sec: rate_per_sec.max(1),
            active: AtomicUsize::new(0),
            attempts: AtomicU64::new(0),
            rejected_concurrency: AtomicU64::new(0),
            rejected_rate: AtomicU64::new(0),
            window: Mutex::new(RateWindow {
                started: None,
                used: 0,
            }),
        }
    }

    pub fn try_acquire(
        self: &Arc<Self>,
        now: Instant,
    ) -> Result<GlobalConnectionPermit, GlobalRejection> {
        self.attempts.fetch_add(1, Ordering::Relaxed);
        let mut current = self.active.load(Ordering::Acquire);
        loop {
            if current >= self.max_connections {
                self.rejected_concurrency.fetch_add(1, Ordering::Relaxed);
                return Err(GlobalRejection::Concurrency);
            }
            match self.active.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }

        let allowed = {
            let mut window = self
                .window
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let elapsed = window
                .started
                .map(|started| now.saturating_duration_since(started));
            match elapsed {
                Some(elapsed) if elapsed < Duration::from_secs(1) => {
                    if window.used >= self.rate_per_sec {
                        false
                    } else {
                        window.used = window.used.saturating_add(1);
                        true
                    }
                }
                _ => {
                    window.started = Some(now);
                    window.used = 1;
                    true
                }
            }
        };
        if !allowed {
            self.active.fetch_sub(1, Ordering::AcqRel);
            self.rejected_rate.fetch_add(1, Ordering::Relaxed);
            return Err(GlobalRejection::Rate);
        }
        Ok(GlobalConnectionPermit { gate: self.clone() })
    }

    pub fn snapshot(&self) -> GlobalLimitStatsSnapshot {
        GlobalLimitStatsSnapshot {
            active_connections: self.active.load(Ordering::Relaxed) as u64,
            max_connections: self.max_connections as u64,
            connection_rate_per_sec: self.rate_per_sec,
            connection_attempts: self.attempts.load(Ordering::Relaxed),
            rejected_concurrency: self.rejected_concurrency.load(Ordering::Relaxed),
            rejected_rate: self.rejected_rate.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug)]
pub struct GlobalConnectionPermit {
    gate: Arc<GlobalConnectionGate>,
}

impl Drop for GlobalConnectionPermit {
    fn drop(&mut self) {
        self.gate.active.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrency_cap_rejects_then_recovers_after_drop() {
        let gate = Arc::new(GlobalConnectionGate::new(2, 100));
        let now = Instant::now();
        let first = gate.try_acquire(now).unwrap();
        let second = gate.try_acquire(now).unwrap();
        assert_eq!(
            gate.try_acquire(now).unwrap_err(),
            GlobalRejection::Concurrency
        );
        let snapshot = gate.snapshot();
        assert_eq!(snapshot.active_connections, 2);
        assert_eq!(snapshot.connection_attempts, 3);
        assert_eq!(snapshot.rejected_concurrency, 1);
        assert_eq!(snapshot.rejected_rate, 0);

        drop(first);
        assert_eq!(gate.snapshot().active_connections, 1);
        let third = gate.try_acquire(now).unwrap();
        assert_eq!(gate.snapshot().active_connections, 2);
        drop(second);
        drop(third);
        assert_eq!(gate.snapshot().active_connections, 0);
    }

    #[test]
    fn rate_cap_is_deterministic_with_injected_time() {
        let gate = Arc::new(GlobalConnectionGate::new(8, 2));
        let start = Instant::now();
        let first = gate.try_acquire(start).unwrap();
        let second = gate.try_acquire(start).unwrap();
        assert_eq!(
            gate.try_acquire(start + Duration::from_millis(500))
                .unwrap_err(),
            GlobalRejection::Rate
        );
        drop(first);
        drop(second);

        // A new one-second window resets the quota.
        let third = gate.try_acquire(start + Duration::from_secs(1)).unwrap();
        let fourth = gate
            .try_acquire(start + Duration::from_secs(1) + Duration::from_millis(250))
            .unwrap();
        assert_eq!(
            gate.try_acquire(start + Duration::from_secs(1) + Duration::from_millis(500))
                .unwrap_err(),
            GlobalRejection::Rate
        );
        drop(third);
        drop(fourth);

        let snapshot = gate.snapshot();
        assert_eq!(snapshot.connection_attempts, 6);
        assert_eq!(snapshot.rejected_rate, 2);
        assert_eq!(snapshot.rejected_concurrency, 0);
        assert_eq!(snapshot.active_connections, 0);
        assert_eq!(snapshot.max_connections, 8);
        assert_eq!(snapshot.connection_rate_per_sec, 2);
    }

    #[test]
    fn zero_configuration_is_clamped_to_one_and_counts_are_saturating_bounded() {
        let gate = Arc::new(GlobalConnectionGate::new(0, 0));
        let now = Instant::now();
        let permit = gate.try_acquire(now).unwrap();
        assert_eq!(
            gate.try_acquire(now).unwrap_err(),
            GlobalRejection::Concurrency
        );
        drop(permit);
        assert_eq!(gate.snapshot().active_connections, 0);
        let snapshot = gate.snapshot();
        assert_eq!(snapshot.max_connections, 1);
        assert_eq!(snapshot.connection_rate_per_sec, 1);
    }
}
