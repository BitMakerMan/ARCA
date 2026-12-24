use crate::sharing::session::SessionConfig;
use anyhow::{bail, Result};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct RuntimeLimits {
    pub max_sessions: usize,
    pub max_connections: usize,
    pub upload_slots: usize,
    pub global_max_connections: usize,
    pub global_connection_rate_per_sec: u64,
    pub download_rate_bytes: Option<u64>,
    pub upload_rate_bytes: Option<u64>,
    pub disk_budget_bytes: Option<u64>,
    pub tick_interval: Duration,
    pub discovery_refresh: Duration,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            max_sessions: 4,
            max_connections: 64,
            upload_slots: 8,
            global_max_connections: 128,
            global_connection_rate_per_sec: 64,
            download_rate_bytes: None,
            upload_rate_bytes: None,
            disk_budget_bytes: None,
            tick_interval: Duration::from_millis(250),
            discovery_refresh: Duration::from_secs(60),
        }
    }
}

impl RuntimeLimits {
    pub fn max_sessions(&self) -> usize {
        self.max_sessions.max(1)
    }

    pub fn max_connections(&self) -> usize {
        self.max_connections.max(1)
    }

    pub fn upload_slots(&self) -> usize {
        self.upload_slots.max(1)
    }

    pub fn global_max_connections(&self) -> usize {
        self.global_max_connections.max(1)
    }

    pub fn global_connection_rate_per_sec(&self) -> u64 {
        self.global_connection_rate_per_sec.max(1)
    }

    pub fn tick_interval(&self) -> Duration {
        if self.tick_interval.is_zero() {
            Duration::from_millis(250)
        } else {
            self.tick_interval
        }
    }

    pub fn discovery_refresh(&self) -> Duration {
        if self.discovery_refresh.is_zero() {
            Duration::from_secs(60)
        } else {
            self.discovery_refresh
        }
    }

    pub fn bounded_session(&self, config: SessionConfig) -> SessionConfig {
        SessionConfig {
            max_peers: config.max_peers.min(self.max_connections()).max(1),
            upload_slots: config.upload_slots.min(self.upload_slots()).max(1),
            ..config
        }
    }

    pub fn check_disk(&self, root: &Path, required: u64) -> Result<()> {
        if let Some(budget) = self.disk_budget_bytes {
            if required > budget {
                bail!("item requires {required} bytes, above the sharing disk budget of {budget}");
            }
        }
        if let Ok(free) = fs2::available_space(root) {
            if required > free {
                bail!("item requires {required} bytes, but only {free} bytes are free");
            }
        }
        Ok(())
    }
}
