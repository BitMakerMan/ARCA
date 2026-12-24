#![allow(dead_code, unused_imports)]

pub mod driver;
pub mod global;
pub mod limits;
pub mod orchestrator;
pub mod policy;
pub mod provider;
pub mod stats;

pub use global::{
    GlobalConnectionGate, GlobalConnectionPermit, GlobalLimitStatsSnapshot, GlobalRejection,
};
pub use limits::RuntimeLimits;
pub use orchestrator::{SessionHandle, SessionOutcome, SharingRuntime};
pub use policy::{PolicyDecision, PolicyDenial, ShareMode, SharingPolicy};
pub use provider::{
    AnnounceDecision, AnnounceRefusal, CombinedEndpoints, EndpointSource, LiveEndpoints,
    SessionAnnounce, StaticEndpoints,
};
pub use stats::{RuntimeStats, RuntimeStatsSnapshot, SessionProgress, SessionProgressSnapshot};

use crate::archive::Lock;
use crate::sharing::metadata::ProvisionalItem;
use crate::sharing::session::SessionConfig;
use crate::sharing::transport::{Connector, Listeners};
use std::path::PathBuf;

pub(crate) const CONTROL_RUNNING: u8 = 0;
pub(crate) const CONTROL_PAUSE: u8 = 1;
pub(crate) const CONTROL_CANCEL: u8 = 2;
pub(crate) const CONTROL_STOP: u8 = 3;

pub struct SessionRequest {
    pub root: PathBuf,
    pub lock: Lock,
    pub state_dir: PathBuf,
    pub trust: Option<crate::trust::TrustContext>,
    pub connector: Connector,
    pub listener: Option<Listeners>,
    pub local_peer_id: [u8; 20],
    pub endpoints: Box<dyn EndpointSource>,
    pub session: SessionConfig,
    pub read_only: bool,
}

pub struct ProvisionalSessionRequest {
    pub root: PathBuf,
    pub state_dir: PathBuf,
    pub trust: Option<crate::trust::TrustContext>,
    pub connector: Connector,
    pub listener: Option<Listeners>,
    pub local_peer_id: [u8; 20],
    pub endpoints: Box<dyn EndpointSource>,
    pub session: SessionConfig,
    pub read_only: bool,
    pub id: String,
    pub target: String,
    pub item: ProvisionalItem,
}

#[cfg(test)]
mod tests;
