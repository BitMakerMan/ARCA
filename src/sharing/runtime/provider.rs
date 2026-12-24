use crate::config::SharingConfig;
use crate::discovery::dht::AnnounceInput;
use crate::discovery::pipeline::LiveDiscovery;
use crate::discovery::stats::DiscoveryStats;
use crate::discovery::Endpoint;
use anyhow::Result;
use async_trait::async_trait;

#[async_trait]
pub trait EndpointSource: Send + Sync {
    async fn endpoints(&self, swarm_key: &[u8; 20]) -> Result<Vec<Endpoint>>;
}

#[derive(Debug, Clone, Default)]
pub struct StaticEndpoints {
    endpoints: Vec<Endpoint>,
}

impl StaticEndpoints {
    pub fn new(endpoints: Vec<Endpoint>) -> Self {
        Self { endpoints }
    }

    pub fn empty() -> Self {
        Self::default()
    }
}

#[async_trait]
impl EndpointSource for StaticEndpoints {
    async fn endpoints(&self, _swarm_key: &[u8; 20]) -> Result<Vec<Endpoint>> {
        Ok(self.endpoints.clone())
    }
}

/// Static endpoints (usually for an explicit peer) merged with an optional
/// live discovery source. Static entries are returned first so an operator can
/// bootstrap interoperability even when live discovery is unavailable.
pub struct CombinedEndpoints {
    pub static_peers: StaticEndpoints,
    pub live: Option<LiveEndpoints>,
}

impl CombinedEndpoints {
    pub fn new(static_peers: StaticEndpoints, live: Option<LiveEndpoints>) -> Self {
        Self { static_peers, live }
    }
}

#[async_trait]
impl EndpointSource for CombinedEndpoints {
    async fn endpoints(&self, swarm_key: &[u8; 20]) -> Result<Vec<Endpoint>> {
        let mut out = self.static_peers.endpoints(swarm_key).await?;
        if let Some(live) = &self.live {
            if let Ok(mut found) = live.endpoints(swarm_key).await {
                out.append(&mut found);
            }
        }
        Ok(out)
    }
}

pub struct LiveEndpoints {
    sharing: SharingConfig,
    discovery: LiveDiscovery,
}

impl LiveEndpoints {
    pub fn from_config(sharing: &SharingConfig) -> Result<Option<Self>> {
        Self::from_config_with_stats(sharing, DiscoveryStats::default())
    }

    pub fn from_config_with_stats(
        sharing: &SharingConfig,
        stats: DiscoveryStats,
    ) -> Result<Option<Self>> {
        let discovery = match LiveDiscovery::from_config_with_stats(sharing, stats)? {
            Some(discovery) => discovery,
            None => return Ok(None),
        };
        Ok(Some(Self {
            sharing: sharing.clone(),
            discovery,
        }))
    }
}

#[async_trait]
impl EndpointSource for LiveEndpoints {
    async fn endpoints(&self, swarm_key: &[u8; 20]) -> Result<Vec<Endpoint>> {
        let result = self
            .discovery
            .lookup(&self.sharing, swarm_key, AnnounceInput::lookup())
            .await;
        Ok(result.peers.endpoints())
    }
}
