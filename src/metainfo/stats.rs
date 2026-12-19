use super::persist::PROTOCOL_V1;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tracing::debug;

#[derive(Debug, Default)]
pub struct MetainfoStats {
    prepare_attempts: AtomicU64,
    eligibility_rejections: AtomicU64,
    derivations: AtomicU64,
    reuses: AtomicU64,
    conflicts: AtomicU64,
    verification_failures: AtomicU64,
    errors: AtomicU64,
    bytes_hashed: AtomicU64,
    pieces_hashed: AtomicU64,
    last_derivation_micros: AtomicU64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetainfoStatsSnapshot {
    pub prepare_attempts: u64,
    pub eligibility_rejections: u64,
    pub derivations: u64,
    pub reuses: u64,
    pub conflicts: u64,
    pub verification_failures: u64,
    pub errors: u64,
    pub bytes_hashed: u64,
    pub pieces_hashed: u64,
    pub adapter: &'static str,
    pub last_derivation: Duration,
}

impl MetainfoStats {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_prepare_attempt(&self) {
        self.prepare_attempts.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_eligibility_rejection(&self) {
        self.eligibility_rejections.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_derivation(&self, bytes: u64, pieces: u64, elapsed: Duration) {
        self.derivations.fetch_add(1, Ordering::Relaxed);
        self.bytes_hashed.fetch_add(bytes, Ordering::Relaxed);
        self.pieces_hashed.fetch_add(pieces, Ordering::Relaxed);
        let micros = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        self.last_derivation_micros.store(micros, Ordering::Relaxed);
    }

    pub fn record_reuse(&self) {
        self.reuses.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_conflict(&self) {
        self.conflicts.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_verification_failure(&self) {
        self.verification_failures.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_error(&self) {
        self.errors.fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> MetainfoStatsSnapshot {
        MetainfoStatsSnapshot {
            prepare_attempts: self.prepare_attempts.load(Ordering::Relaxed),
            eligibility_rejections: self.eligibility_rejections.load(Ordering::Relaxed),
            derivations: self.derivations.load(Ordering::Relaxed),
            reuses: self.reuses.load(Ordering::Relaxed),
            conflicts: self.conflicts.load(Ordering::Relaxed),
            verification_failures: self.verification_failures.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            bytes_hashed: self.bytes_hashed.load(Ordering::Relaxed),
            pieces_hashed: self.pieces_hashed.load(Ordering::Relaxed),
            adapter: PROTOCOL_V1,
            last_derivation: Duration::from_micros(
                self.last_derivation_micros.load(Ordering::Relaxed),
            ),
        }
    }

    pub fn log(&self) {
        let snapshot = self.snapshot();
        debug!(
            target: "arcad::metainfo",
            prepare_attempts = snapshot.prepare_attempts,
            eligibility_rejections = snapshot.eligibility_rejections,
            derivations = snapshot.derivations,
            reuses = snapshot.reuses,
            conflicts = snapshot.conflicts,
            verification_failures = snapshot.verification_failures,
            errors = snapshot.errors,
            bytes_hashed = snapshot.bytes_hashed,
            pieces_hashed = snapshot.pieces_hashed,
            adapter = snapshot.adapter,
            last_derivation_ms = snapshot.last_derivation.as_millis() as u64,
            "metainfo stats"
        );
    }
}
