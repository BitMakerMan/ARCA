use crate::archive::{FileEntry, Lock, Manifest, ManifestItem};
use crate::config::{Config, VolumeConfig};
use crate::discovery::stats::{DiscoveryStats, DiscoveryStatsSnapshot};
use crate::discovery::{Endpoint, Source};
use crate::metainfo::{lock_status, normalize_path, MetainfoStats, MetainfoStatus};
use crate::sharing::metadata::{
    fetch_metadata_from_endpoints, parse_info_dict, parse_info_hash, MetadataStats,
    MetadataStatsSnapshot,
};
use crate::sharing::policy::{self, Decision, LicenseAckRequired, PolicyCheck, SharingBlocked};
use crate::sharing::reachability::{
    MappingBuilder, MappingMetrics, MappingMetricsSnapshot, ReachabilityHandle, ReachabilityPolicy,
    ReachabilityStats, ReachabilityStatsSnapshot, ReachabilityTargets, ReachabilityView,
    SystemMappingBuilder,
};
use crate::sharing::runtime::{
    CombinedEndpoints, GlobalLimitStatsSnapshot, LiveEndpoints, ProvisionalSessionRequest,
    RuntimeLimits, RuntimeStatsSnapshot, SessionAnnounce, SessionHandle, SessionOutcome,
    SessionProgressSnapshot, SessionRequest, ShareMode, SharingRuntime, StaticEndpoints,
};
use crate::sharing::session::SessionConfig;
use crate::sharing::state::{ItemMode, SharingState};
use crate::sharing::transport::{
    utp::UtpTransport, Connector, EncryptionMode, Listeners, Protocol, TransportConfig,
};
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct ShareStart {
    pub id: String,
    pub mode: String,
    pub started: bool,
    pub error: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShareSessionStatus {
    pub id: String,
    pub mode: String,
    pub finished: bool,
    pub progress: SessionProgressSnapshot,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShareItemStatus {
    pub id: String,
    pub enabled: bool,
    pub mode: String,
    pub active: bool,
    pub paused: bool,
    pub license: String,
    pub license_source: String,
    pub license_files: Vec<String>,
    pub gated: bool,
    pub redistributable: String,
    pub license_ack: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SharingStatus {
    /// Effective master switch. Kept as `enabled` for API compatibility.
    pub enabled: bool,
    pub master_enabled: bool,
    /// Whether live DNS/DHT/PEX discovery is enabled in the configuration.
    pub config_enabled: bool,
    pub sessions_active: usize,
    pub state_path: String,
    pub items: Vec<ShareItemStatus>,
    pub sessions: Vec<ShareSessionStatus>,
    pub stats: RuntimeStatsSnapshot,
    pub metadata: MetadataStatsSnapshot,
    pub reachability: ReachabilityReport,
    pub discovery: DiscoveryStatsSnapshot,
    pub global_limits: GlobalLimitStatsSnapshot,
    pub exposure: ExposureReport,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExposureReport {
    pub listen_loopback: bool,
    pub reverse_proxy_or_firewall_required: bool,
    pub wide: bool,
    pub reachability_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReachabilityReport {
    pub enabled: bool,
    pub wide: bool,
    pub ipv6: String,
    pub reason: Option<String>,
    pub sessions: Vec<SessionReachabilityStatus>,
    pub stats: ReachabilityStatsSnapshot,
    pub mapping: MappingMetricsSnapshot,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionReachabilityStatus {
    pub id: String,
    #[serde(flatten)]
    pub view: ReachabilityView,
}

#[derive(Debug, Clone, Serialize)]
pub struct MetadataDownloadReport {
    pub id: String,
    pub target: String,
    pub volume: String,
    pub info_hash: String,
    pub metadata_bytes: u64,
    pub pieces: u64,
    pub endpoints: usize,
}

/// Owns the persisted opt-in policy and the Session 005 runtime. Job/CLI
/// surfaces call into this type instead of implementing policy, drivers or
/// limits themselves.
pub struct SharingManager {
    config: Arc<Config>,
    state_dir: PathBuf,
    runtime: Arc<SharingRuntime>,
    state: Mutex<SharingState>,
    handles: Mutex<HashMap<String, SessionHandle>>,
    /// Fresh metadata downloads reserve their item id and target while the
    /// bounded network fetch runs, before a session exists. Without this,
    /// a download job or another metadata fetch could start on the same
    /// target during the fetch window.
    pending_downloads: Mutex<HashMap<String, String>>,
    metadata_stats: MetadataStats,
    discovery_stats: DiscoveryStats,
    reachability_policy: ReachabilityPolicy,
    reachability_builder: Arc<dyn MappingBuilder>,
    reachability_stats: Arc<ReachabilityStats>,
    mapping_metrics: Arc<MappingMetrics>,
}

/// Removes a metadata-download reservation on every exit path, including
/// early errors and cancellation of the bounded fetch.
struct PendingDownload<'a> {
    pending: &'a Mutex<HashMap<String, String>>,
    id: String,
}

impl Drop for PendingDownload<'_> {
    fn drop(&mut self) {
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&self.id);
    }
}

/// Outcome of a bounded shutdown wait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StopReport {
    /// Sessions that were asked to stop.
    pub requested: usize,
    /// Sessions still running when the wait deadline expired.
    pub timed_out: Vec<String>,
}

impl SharingManager {
    pub fn new(config: Arc<Config>) -> Result<Arc<Self>> {
        Self::new_with_builder(config, Arc::new(SystemMappingBuilder::default()))
    }

    pub(crate) fn new_with_builder(
        config: Arc<Config>,
        reachability_builder: Arc<dyn MappingBuilder>,
    ) -> Result<Arc<Self>> {
        let state_dir = config.state_dir().to_path_buf();
        let state = SharingState::load(&state_dir)?;
        let runtime = SharingRuntime::new(limits_from_config(&config));
        for item in state.enabled_items() {
            runtime.opt_in(item.id);
        }
        let reachability_policy = policy_from_config(&config);
        Ok(Arc::new(Self {
            config,
            state_dir,
            runtime: Arc::new(runtime),
            state: Mutex::new(state),
            handles: Mutex::new(HashMap::new()),
            pending_downloads: Mutex::new(HashMap::new()),
            metadata_stats: MetadataStats::new(),
            discovery_stats: DiscoveryStats::default(),
            reachability_policy,
            reachability_builder,
            reachability_stats: Arc::new(ReachabilityStats::default()),
            mapping_metrics: Arc::new(MappingMetrics::default()),
        }))
    }

    /// Used by the server so a corrupt sharing state file cannot prevent the
    /// whole instance from starting. Sharing stays inert until it is fixed.
    pub fn new_or_disabled(config: Arc<Config>) -> Arc<Self> {
        match Self::new(config.clone()) {
            Ok(manager) => manager,
            Err(error) => {
                tracing::warn!("sharing disabled: cannot load state: {error:#}");
                let state_dir = config.state_dir().to_path_buf();
                let runtime = SharingRuntime::new(limits_from_config(&config));
                let reachability_policy = policy_from_config(&config);
                Arc::new(Self {
                    config,
                    state_dir,
                    runtime: Arc::new(runtime),
                    state: Mutex::new(SharingState::default()),
                    handles: Mutex::new(HashMap::new()),
                    pending_downloads: Mutex::new(HashMap::new()),
                    metadata_stats: MetadataStats::new(),
                    discovery_stats: DiscoveryStats::default(),
                    reachability_policy,
                    reachability_builder: Arc::new(SystemMappingBuilder::default()),
                    reachability_stats: Arc::new(ReachabilityStats::default()),
                    mapping_metrics: Arc::new(MappingMetrics::default()),
                })
            }
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SharingState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn handles(&self) -> std::sync::MutexGuard<'_, HashMap<String, SessionHandle>> {
        self.handles
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn state_snapshot(&self) -> SharingState {
        self.state().clone()
    }

    pub fn master_enabled(&self) -> bool {
        self.state().master_enabled
    }

    /// Global kill switch. Turning it off is persisted first, then any live
    /// session is asked to stop. Turning it on is only a permission: it never
    /// starts a session or opts an item in by itself.
    pub async fn set_master(&self, enabled: bool, timeout: Duration) -> Result<StopReport> {
        {
            let mut state = self.state();
            state.set_master(enabled);
            state.save(&self.state_dir)?;
        }
        if enabled {
            return Ok(StopReport::default());
        }
        self.stop_and_wait(None, timeout).await
    }

    fn require_master(&self) -> Result<()> {
        if self.master_enabled() {
            Ok(())
        } else {
            anyhow::bail!(
                "global sharing is off: turn it on in the Sharing tab or run `arcad share on`"
            )
        }
    }

    pub fn state_dir_path(&self) -> &std::path::Path {
        &self.state_dir
    }

    pub fn runtime(&self) -> &Arc<SharingRuntime> {
        &self.runtime
    }

    pub fn status(&self) -> SharingStatus {
        let state = self.state().clone();
        let mut handles = self.handles();
        handles.retain(|_, handle| !handle.is_finished());
        let sessions: Vec<ShareSessionStatus> = handles
            .iter()
            .map(|(id, handle)| ShareSessionStatus {
                id: id.clone(),
                mode: mode_name(handle.mode()).to_string(),
                finished: handle.is_finished(),
                progress: handle.progress(),
            })
            .collect();
        let mut manifests = HashMap::new();
        let items = state
            .items
            .iter()
            .map(|item| {
                let check = item
                    .enabled
                    .then(|| self.policy_check_cached(&item.id, &state, &mut manifests));
                ShareItemStatus {
                    id: item.id.clone(),
                    enabled: item.enabled,
                    mode: item.mode.clone(),
                    active: handles.contains_key(&item.id),
                    paused: item.paused,
                    license: check
                        .as_ref()
                        .map(|check| check.facts.license.clone())
                        .unwrap_or_default(),
                    license_source: check
                        .as_ref()
                        .map(|check| check.facts.license_source.clone())
                        .unwrap_or_default(),
                    license_files: check
                        .as_ref()
                        .map(|check| check.facts.license_files.clone())
                        .unwrap_or_default(),
                    gated: check.as_ref().is_some_and(|check| check.facts.gated),
                    redistributable: check
                        .as_ref()
                        .map(|check| check.facts.redistribution.as_str().to_string())
                        .unwrap_or_else(|| policy::Redistribution::Unknown.as_str().to_string()),
                    license_ack: check.as_ref().is_some_and(|check| {
                        item.license_ack
                            .as_ref()
                            .is_some_and(|ack| policy::ack_covers(ack, &check.facts))
                    }),
                    warnings: check.map(|check| check.warnings).unwrap_or_default(),
                }
            })
            .collect();
        let reachability_sessions = handles
            .iter()
            .filter_map(|(id, handle)| {
                handle
                    .reachability()
                    .map(|reachability| SessionReachabilityStatus {
                        id: id.clone(),
                        view: reachability.view(),
                    })
            })
            .collect();
        let reachability = ReachabilityReport {
            enabled: self.reachability_policy.enabled,
            wide: self.reachability_policy.wide,
            ipv6: self.reachability_policy.ipv6.as_str().to_string(),
            reason: self
                .reachability_policy
                .reason_without_targets()
                .map(|reason| reason.as_str().to_string()),
            sessions: reachability_sessions,
            stats: self.reachability_stats.snapshot(),
            mapping: self.mapping_metrics.snapshot(),
        };
        let sessions_active = sessions.iter().filter(|session| !session.finished).count();
        SharingStatus {
            enabled: state.master_enabled,
            master_enabled: state.master_enabled,
            config_enabled: self.config.sharing.enabled,
            sessions_active,
            state_path: SharingState::path(&self.state_dir).display().to_string(),
            items,
            sessions,
            stats: self.runtime.stats(),
            metadata: self.metadata_stats.snapshot(),
            reachability,
            discovery: self.discovery_stats.snapshot(),
            global_limits: self.runtime.global_limits(),
            exposure: ExposureReport {
                listen_loopback: self.config.sharing.listen_is_loopback(),
                reverse_proxy_or_firewall_required: self
                    .config
                    .sharing
                    .requires_reverse_proxy_or_firewall(),
                wide: self.wide(),
                reachability_enabled: self.reachability_policy.enabled,
            },
        }
    }

    pub fn reachability_policy(&self) -> &ReachabilityPolicy {
        &self.reachability_policy
    }

    pub fn reprobe_reachability(&self, requested: Option<Vec<String>>) -> usize {
        if !self.master_enabled() {
            return 0;
        }
        self.reachability_action(requested, |handle| handle.reprobe())
    }

    pub fn cleanup_reachability(&self, requested: Option<Vec<String>>) -> usize {
        self.reachability_action(requested, |handle| handle.cleanup())
    }

    fn reachability_action<F>(&self, requested: Option<Vec<String>>, action: F) -> usize
    where
        F: Fn(&ReachabilityHandle) -> bool,
    {
        let mut handles = self.handles();
        handles.retain(|_, handle| !handle.is_finished());
        let mut count = 0;
        for (id, handle) in handles.iter() {
            let selected = requested
                .as_ref()
                .map(|ids| ids.iter().any(|wanted| wanted == id))
                .unwrap_or(true);
            if !selected {
                continue;
            }
            if let Some(reachability) = handle.reachability() {
                if action(reachability) {
                    count += 1;
                }
            }
        }
        count
    }

    /// Opt an item in. Returns true when a licence acknowledgement was recorded.
    /// The policy gate applies only when the opt-in may seed now: a download-only
    /// opt-in stays allowed, and the policy is re-checked before every seed.
    pub fn enable(&self, id: &str, mode: ItemMode, accept_license_risk: bool) -> Result<bool> {
        let id = id.trim();
        if id.is_empty() {
            bail!("an item id is required");
        }
        let mut state = self.state();
        let mut ack = None;
        if self.mode_may_seed(id, mode) {
            let check = self.policy_check_cached(id, &state, &mut HashMap::new());
            match check.decision {
                Decision::Block => {
                    return Err(SharingBlocked {
                        reason: check
                            .reason
                            .unwrap_or_else(|| "the current policy forbids this item".to_string()),
                        facts: check.facts,
                        warnings: check.warnings,
                    }
                    .into())
                }
                Decision::AckRequired if !accept_license_risk => {
                    return Err(LicenseAckRequired {
                        reason: check
                            .reason
                            .unwrap_or_else(|| "the licence terms are not verified".to_string()),
                        facts: check.facts,
                        warnings: check.warnings,
                    }
                    .into())
                }
                Decision::AckRequired => {
                    ack = Some(policy::acknowledgement(&check.facts, self.wide()));
                }
                Decision::Allow => {}
            }
        }
        let recorded = ack.is_some();
        state.enable(id, mode)?;
        if let Some(ack) = ack {
            state.set_license_ack(id, ack);
        }
        state.save(&self.state_dir)?;
        drop(state);
        self.runtime.opt_in(id);
        Ok(recorded)
    }

    fn mode_may_seed(&self, id: &str, mode: ItemMode) -> bool {
        match mode {
            ItemMode::Seed => true,
            ItemMode::Download => false,
            ItemMode::Auto => self
                .find_lock(id)
                .is_some_and(|(volume, lock)| files_present(&volume, &lock)),
        }
    }

    fn wide(&self) -> bool {
        self.config.sharing.mode.eq_ignore_ascii_case("wide")
    }

    fn policy_check_cached(
        &self,
        id: &str,
        state: &SharingState,
        manifests: &mut HashMap<PathBuf, Option<Manifest>>,
    ) -> PolicyCheck {
        let found = self.find_lock(id);
        let files: &[FileEntry] = found
            .as_ref()
            .map(|(_, lock)| lock.files.as_slice())
            .unwrap_or(&[]);
        let repo_meta = found.as_ref().and_then(|(_, lock)| lock.repo_meta.as_ref());
        let mut item = found
            .as_ref()
            .and_then(|(volume, _)| self.manifest_item_cached(volume, id, manifests));
        if item.is_none() {
            for volume in &self.config.volumes {
                item = self.manifest_item_cached(volume, id, manifests);
                if item.is_some() {
                    break;
                }
            }
        }
        let ack = state.item(id).and_then(|item| item.license_ack.as_ref());
        policy::evaluate(item.as_ref(), repo_meta, files, self.wide(), ack)
    }

    fn manifest_item_cached(
        &self,
        volume: &VolumeConfig,
        id: &str,
        manifests: &mut HashMap<PathBuf, Option<Manifest>>,
    ) -> Option<ManifestItem> {
        manifests
            .entry(volume.root.clone())
            .or_insert_with(|| Manifest::load(&volume.root).ok())
            .as_ref()
            .and_then(|manifest| manifest.items.iter().find(|item| item.id == id))
            .cloned()
    }

    pub fn disable(&self, id: &str) -> Result<bool> {
        let mut state = self.state();
        let removed = state.disable(id);
        state.save(&self.state_dir)?;
        self.runtime.opt_out(id);
        let mut handles = self.handles();
        if let Some(handle) = handles.get(id) {
            let _ = handle.stop();
        }
        handles.remove(id);
        Ok(removed)
    }

    pub fn conflicting_item(&self, ids: &[String]) -> Option<String> {
        let mut handles = self.handles();
        handles.retain(|_, handle| !handle.is_finished());
        let pending = self
            .pending_downloads
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        ids.iter()
            .find(|id| handles.contains_key(id.as_str()) || pending.contains_key(id.as_str()))
            .cloned()
    }

    pub fn active_item_ids(&self) -> Vec<String> {
        let mut handles = self.handles();
        handles.retain(|_, handle| !handle.is_finished());
        handles.keys().cloned().collect()
    }

    pub fn target_for(&self, id: &str) -> Option<String> {
        self.find_lock(id).map(|(_, lock)| lock.target)
    }

    pub fn active_target_conflict(&self, target: &str) -> Option<String> {
        if let Some(id) = self
            .active_item_ids()
            .into_iter()
            .find(|id| self.target_for(id).as_deref() == Some(target))
        {
            return Some(id);
        }
        self.pending_downloads
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .find(|(_, pending_target)| pending_target.as_str() == target)
            .map(|(id, _)| id.clone())
    }

    pub async fn start(&self, requested: Option<Vec<String>>) -> Result<Vec<ShareStart>> {
        let state = self.state_snapshot();
        if !state.master_enabled {
            anyhow::bail!(
                "global sharing is off: turn it on in the Sharing tab or run `arcad share on`"
            );
        }
        let ids: Vec<String> = match requested {
            Some(ids) if !ids.is_empty() => ids,
            _ => state
                .enabled_items()
                .into_iter()
                .map(|item| item.id)
                .collect(),
        };
        if ids.is_empty() {
            anyhow::bail!("no opted-in items to start");
        }

        let mut results = Vec::new();
        for id in ids {
            if !state.is_enabled(&id) {
                results.push(ShareStart {
                    id,
                    mode: String::new(),
                    started: false,
                    error: "item is not opted in for sharing".to_string(),
                    warnings: Vec::new(),
                });
                continue;
            }
            let already_active = {
                let mut handles = self.handles();
                handles.retain(|_, handle| !handle.is_finished());
                handles.contains_key(&id)
            };
            if already_active {
                results.push(ShareStart {
                    id,
                    mode: String::new(),
                    started: false,
                    error: "a sharing session for this item is already active".to_string(),
                    warnings: Vec::new(),
                });
                continue;
            }
            match self.start_one(&id, &state).await {
                Ok((mode, warnings)) => results.push(ShareStart {
                    id,
                    mode,
                    started: true,
                    error: String::new(),
                    warnings,
                }),
                Err(error) => {
                    let warnings = error
                        .downcast_ref::<LicenseAckRequired>()
                        .map(|error| error.warnings.clone())
                        .or_else(|| {
                            error
                                .downcast_ref::<SharingBlocked>()
                                .map(|error| error.warnings.clone())
                        })
                        .unwrap_or_default();
                    results.push(ShareStart {
                        id,
                        mode: String::new(),
                        started: false,
                        error: format!("{error:#}"),
                        warnings,
                    });
                }
            }
        }
        let started: Vec<String> = results
            .iter()
            .filter(|result| result.started)
            .map(|result| result.id.clone())
            .collect();
        self.set_paused(&started, false)?;
        Ok(results)
    }

    async fn start_one(&self, id: &str, state: &SharingState) -> Result<(String, Vec<String>)> {
        self.require_master()?;
        self.config.enforce_runtime_launch_gate()?;
        let item = state
            .item(id)
            .ok_or_else(|| anyhow!("item {id} is not in the sharing state"))?;
        let (volume, lock) = self.find_lock(id).with_context(|| {
            format!("item {id} has no lock; import or download it before sharing")
        })?;
        let mode = match ItemMode::parse(&item.mode)? {
            ItemMode::Auto => {
                if files_present(&volume, &lock) {
                    ShareMode::Seed
                } else {
                    ShareMode::Download
                }
            }
            ItemMode::Download => ShareMode::Download,
            ItemMode::Seed => ShareMode::Seed,
        };
        if mode == ShareMode::Download {
            if volume.read_only {
                anyhow::bail!(
                    "volume {} is read-only and cannot receive a download",
                    volume.id
                );
            }
            if !matches!(lock_status(&lock)?, MetainfoStatus::Complete(_))
                && !files_present(&volume, &lock)
            {
                anyhow::bail!(
                    "item {id} needs an existing lock with piece metainfo before a swarm download"
                );
            }
        }

        let manifest_item = Manifest::load(&volume.root)
            .ok()
            .and_then(|manifest| manifest.items.into_iter().find(|item| item.id == id));
        let store = crate::trust::TrustStore::load(&self.state_dir)?;
        let trust_verified = if mode == ShareMode::Seed {
            let outcome = crate::trust::enforce_lock(
                &self.config,
                &volume.root,
                Some(&volume.id),
                volume.read_only,
                &lock,
                manifest_item.as_ref(),
                crate::trust::TrustScope::Seeding,
                true,
            )?;
            outcome.allowed && outcome.verified && !outcome.blocked
        } else {
            if let Some(blocked) = store.get(id) {
                let policy = crate::trust::TrustPolicy::from_config(&self.config)
                    .map_err(|error| anyhow::anyhow!("cannot load trust policy: {error}"))?;
                let outcome = policy.evaluate_lock_at(
                    &volume.root,
                    &lock,
                    manifest_item.as_ref(),
                    crate::trust::TrustScope::Serving,
                    Some(blocked),
                    false,
                );
                return Err(crate::trust::TrustDenied { outcome }.into());
            }
            false
        };
        let trust = Some(crate::trust::TrustContext::from_config(
            &self.config,
            volume.read_only,
        )?);

        let check = self.policy_check_cached(id, state, &mut HashMap::new());
        let warnings = check.warnings.clone();
        if mode == ShareMode::Seed {
            match check.decision {
                Decision::Block => {
                    return Err(SharingBlocked {
                        reason: check
                            .reason
                            .unwrap_or_else(|| "the current policy forbids this item".to_string()),
                        facts: check.facts,
                        warnings: check.warnings,
                    }
                    .into())
                }
                Decision::AckRequired => {
                    return Err(LicenseAckRequired {
                        reason: check
                            .reason
                            .unwrap_or_else(|| "the licence terms are not verified".to_string()),
                        facts: check.facts,
                        warnings: check.warnings,
                    }
                    .into())
                }
                Decision::Allow => {}
            }
        }

        let sharing = &self.config.sharing;
        let transport = transport_config(sharing)?;
        let utp = if transport.protocol.includes_utp() {
            Some(
                UtpTransport::bind("0.0.0.0:0".parse().expect("valid wildcard address"))
                    .await
                    .context("cannot bind the outbound uTP socket")?,
            )
        } else {
            None
        };
        let connector = Connector::new(transport.clone(), utp);
        let listener = self.bind_listener(&transport).await?;
        let announce = self.session_announce(
            mode,
            trust_verified,
            listener.as_ref().and_then(Listeners::effective_port),
        );
        let reachability_targets =
            ReachabilityTargets::resolve(&self.reachability_policy, listener.as_ref());
        let reachability = Arc::new(ReachabilityHandle::new(
            self.reachability_policy.clone(),
            reachability_targets,
            Arc::clone(&self.reachability_builder),
            Arc::clone(&self.reachability_stats),
            Arc::clone(&self.mapping_metrics),
        ));
        let endpoints = self.endpoints_with_session(announce)?;
        let session = SessionConfig {
            max_peers: sharing.max_connections,
            upload_slots: sharing.upload_slots,
            ..SessionConfig::default()
        };
        let request = SessionRequest {
            root: volume.root.clone(),
            lock,
            state_dir: self.state_dir.clone(),
            trust,
            connector,
            listener,
            local_peer_id: local_peer_id(),
            endpoints,
            session,
            read_only: volume.read_only,
        };
        let handle = match mode {
            ShareMode::Download => self
                .runtime
                .start_download_with_reachability(request, Some(reachability))?,
            ShareMode::Seed => self
                .runtime
                .start_seed_with_reachability(request, Some(reachability))?,
        };
        let mut handles = self.handles();
        if handles.contains_key(id) {
            let _ = handle.stop();
            anyhow::bail!("a sharing session for {id} is already active");
        }
        if !self.master_enabled() {
            let _ = handle.stop();
            anyhow::bail!("global sharing was turned off while the session was starting");
        }
        handles.insert(id.to_string(), handle);
        Ok((mode_name(mode).to_string(), warnings))
    }

    pub async fn download_metadata(
        &self,
        input: &str,
        id: &str,
        target: &str,
    ) -> Result<MetadataDownloadReport> {
        self.require_master()?;
        self.config.enforce_runtime_launch_gate()?;
        let info_hash = parse_info_hash(input)?;
        let id = id.trim();
        if id.is_empty() {
            bail!("an item id is required");
        }
        if !crate::archive::safe_id(id) {
            bail!("unsafe item id: {id:?}");
        }
        let target = target.trim();
        if target.is_empty() {
            bail!("a target is required");
        }
        if let Some((_, lock)) = self.find_lock(id) {
            bail!("item id {id} already exists with target {}", lock.target);
        }
        if self.active_item_ids().iter().any(|active| active == id) {
            bail!("a sharing session for {id} is already active");
        }
        if let Some(owner) = self.lock_target_owner(target) {
            bail!("target {target} is already used by item {owner}");
        }
        if let Some(owner) = self.active_target_conflict(target) {
            bail!("target {target} is already used by an active session or metadata download ({owner})");
        }
        let volume = self
            .config
            .volumes
            .iter()
            .find(|volume| !volume.read_only)
            .cloned()
            .ok_or_else(|| anyhow!("no writable volume is configured for a metadata download"))?;
        crate::engine::safe_join(&volume.root, target)
            .with_context(|| format!("unsafe target {target:?}"))?;

        // Reserve the id and target for the fetch window. `registry.register`
        // protects the session once it starts, but the network fetch happens
        // before that and must not race a job or another metadata download.
        {
            let mut pending = self
                .pending_downloads
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if pending.contains_key(id) {
                bail!("a metadata download for {id} is already in progress");
            }
            if let Some((owner, _)) = pending
                .iter()
                .find(|(_, pending_target)| pending_target.as_str() == target)
            {
                bail!("target {target} is already used by pending metadata download {owner}");
            }
            pending.insert(id.to_string(), target.to_string());
        }
        let _pending = PendingDownload {
            pending: &self.pending_downloads,
            id: id.to_string(),
        };

        let source = self.endpoints()?;
        let endpoints = source
            .endpoints(&info_hash)
            .await
            .context("cannot discover peers for the metadata fetch")?;
        let endpoint_count = endpoints.len();
        let sharing = &self.config.sharing;
        let transport = transport_config(sharing)?;
        let local_peer_id = local_peer_id();

        self.metadata_stats.fetch_started();
        let metadata = match fetch_metadata_from_endpoints(
            &endpoints,
            info_hash,
            local_peer_id,
            transport.clone(),
        )
        .await
        {
            Ok(bytes) => {
                self.metadata_stats.fetch_succeeded(bytes.len() as u64);
                bytes
            }
            Err(error) => {
                self.metadata_stats.fetch_failed();
                return Err(error.context("metadata fetch failed"));
            }
        };
        let metadata_bytes = metadata.len() as u64;
        let item = match parse_info_dict(&metadata, info_hash) {
            Ok(item) => {
                self.metadata_stats.parsed(item.pieces.len() as u64);
                item
            }
            Err(error) => {
                self.metadata_stats.parse_rejected();
                return Err(error.context("fetched metadata cannot be used"));
            }
        };
        let pieces = item.pieces.len() as u64;

        {
            let mut state = self.state();
            state.enable(id, ItemMode::Download)?;
            state.save(&self.state_dir)?;
        }
        self.runtime.opt_in(id);

        // From here on the item is opted in on disk. Any failure before the
        // session is registered must roll the opt-in back, otherwise the UI
        // would show a paused-looking item that cannot start and has no lock.
        let setup: Result<()> = async {
            let utp = if transport.protocol.includes_utp() {
                Some(
                    UtpTransport::bind("0.0.0.0:0".parse().expect("valid wildcard address"))
                        .await
                        .context("cannot bind the outbound uTP socket")?,
                )
            } else {
                None
            };
            let connector = Connector::new(transport.clone(), utp);
            let listener = self.bind_listener(&transport).await?;
            let session = SessionConfig {
                max_peers: sharing.max_connections,
                upload_slots: sharing.upload_slots,
                ..SessionConfig::default()
            };
            let request = ProvisionalSessionRequest {
                root: volume.root.clone(),
                state_dir: self.state_dir.clone(),
                trust: Some(crate::trust::TrustContext::from_config(
                    &self.config,
                    volume.read_only,
                )?),
                connector,
                listener,
                local_peer_id,
                endpoints: Box::new(StaticEndpoints::new(endpoints)),
                session,
                read_only: volume.read_only,
                id: id.to_string(),
                target: target.to_string(),
                item,
            };
            let handle = self.runtime.start_metadata_download(request)?;
            let mut handles = self.handles();
            if handles.contains_key(id) {
                let _ = handle.stop();
                bail!("a sharing session for {id} is already active");
            }
            handles.insert(id.to_string(), handle);
            Ok(())
        }
        .await;
        if let Err(error) = setup {
            let _ = self.disable(id);
            return Err(error);
        }
        Ok(MetadataDownloadReport {
            id: id.to_string(),
            target: target.to_string(),
            volume: volume.id.clone(),
            info_hash: hex::encode(info_hash),
            metadata_bytes,
            pieces,
            endpoints: endpoint_count,
        })
    }

    fn lock_target_owner(&self, target: &str) -> Option<String> {
        for volume in &self.config.volumes {
            let Ok(locks) = Lock::load_all(&volume.root) else {
                continue;
            };
            if let Some((id, _)) = locks.iter().find(|(_, lock)| lock.target == target) {
                return Some(id.clone());
            }
        }
        None
    }

    fn find_lock(&self, id: &str) -> Option<(VolumeConfig, Lock)> {
        for volume in &self.config.volumes {
            if let Ok(Some(lock)) = Lock::load(&volume.root, id) {
                return Some((volume.clone(), lock));
            }
        }
        None
    }

    fn session_announce(
        &self,
        mode: ShareMode,
        verified: bool,
        listener_port: Option<u16>,
    ) -> SessionAnnounce {
        let mode_allows = self.config.sharing.mode.trim().eq_ignore_ascii_case("wide")
            && crate::trust::TrustMode::parse(self.config.trust.mode.trim())
                .map(|mode| mode == crate::trust::TrustMode::Strict)
                .unwrap_or(false);
        SessionAnnounce::new(
            mode == ShareMode::Seed,
            verified,
            mode_allows,
            listener_port,
            self.config.sharing.discovery.dht.announce_interval(),
        )
    }

    fn endpoints(&self) -> Result<Box<dyn crate::sharing::runtime::EndpointSource>> {
        let announce =
            SessionAnnounce::lookup(self.config.sharing.discovery.dht.announce_interval());
        self.endpoints_with_session(announce)
    }

    fn endpoints_with_session(
        &self,
        announce: SessionAnnounce,
    ) -> Result<Box<dyn crate::sharing::runtime::EndpointSource>> {
        self.require_master()?;
        self.config.enforce_runtime_launch_gate()?;
        let mut static_peers = Vec::new();
        for peer in &self.config.sharing.peers {
            let addr = peer
                .parse::<SocketAddr>()
                .with_context(|| format!("invalid sharing peer {peer:?}"))?;
            static_peers.push(Endpoint::new(addr, Source::Static));
        }
        let live = if self.trust_gate_open() {
            LiveEndpoints::from_config_with_stats_and_session(
                &self.config.sharing,
                self.discovery_stats.clone(),
                announce,
            )?
        } else {
            None
        };
        Ok(Box::new(CombinedEndpoints::new(
            StaticEndpoints::new(static_peers),
            live,
        )))
    }

    fn trust_gate_open(&self) -> bool {
        crate::trust::TrustMode::parse(&self.config.trust.mode)
            .map(|mode| mode.requires_signatures())
            .unwrap_or(false)
    }

    async fn bind_listener(&self, transport: &TransportConfig) -> Result<Option<Listeners>> {
        let listen = self.config.sharing.listen.trim();
        if listen.is_empty() {
            return Ok(None);
        }
        let configured: SocketAddr = listen
            .parse()
            .with_context(|| format!("invalid sharing.listen {listen:?}"))?;
        let tcp_addr = transport.protocol.includes_tcp().then_some(configured);
        let utp_addr = transport.protocol.includes_utp().then_some(configured);
        match Listeners::bind(transport, tcp_addr, utp_addr).await {
            Ok(listeners) => Ok(Some(listeners)),
            Err(error) => Err(error).with_context(|| {
                format!(
                    "cannot bind sharing.listen {listen}: only one live session can own a listen \
                     address; stop the active session or run another instance on a different port"
                )
            }),
        }
    }

    pub fn stop(&self, requested: Option<Vec<String>>) -> Result<usize> {
        let ids = self.control(requested.clone(), |handle| handle.stop())?;
        self.clear_paused(requested.as_deref().unwrap_or(&ids))?;
        Ok(ids.len())
    }

    pub async fn stop_and_wait(
        &self,
        requested: Option<Vec<String>>,
        timeout: Duration,
    ) -> Result<StopReport> {
        let requested = self.stop(requested)?;
        let deadline = tokio::time::Instant::now() + timeout;
        let mut timed_out = Vec::new();
        loop {
            let pending: Vec<String> = {
                let mut handles = self.handles();
                handles.retain(|_, handle| !handle.is_finished());
                handles.keys().cloned().collect()
            };
            if pending.is_empty() {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                timed_out = pending;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok(StopReport {
            requested,
            timed_out,
        })
    }

    pub fn pause(&self, requested: Option<Vec<String>>) -> Result<usize> {
        let ids = self.control(requested, |handle| handle.pause())?;
        if !ids.is_empty() {
            self.set_paused(&ids, true)?;
        }
        Ok(ids.len())
    }

    pub fn cancel(&self, requested: Option<Vec<String>>) -> Result<usize> {
        let ids = self.control(requested.clone(), |handle| handle.cancel())?;
        self.clear_paused(requested.as_deref().unwrap_or(&ids))?;
        Ok(ids.len())
    }

    fn control<F>(&self, requested: Option<Vec<String>>, action: F) -> Result<Vec<String>>
    where
        F: Fn(&SessionHandle) -> Result<()>,
    {
        let mut handles = self.handles();
        handles.retain(|_, handle| !handle.is_finished());
        let mut controlled = Vec::new();
        for (id, handle) in handles.iter() {
            let selected = requested
                .as_ref()
                .map(|ids| ids.iter().any(|wanted| wanted == id))
                .unwrap_or(true);
            if selected {
                action(handle)?;
                controlled.push(id.clone());
            }
        }
        Ok(controlled)
    }

    fn set_paused(&self, ids: &[String], paused: bool) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut state = self.state();
        let mut changed = false;
        for id in ids {
            changed |= state.set_paused(id, paused);
        }
        if changed {
            state.save(&self.state_dir)?;
        }
        Ok(())
    }

    fn clear_paused(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            let mut state = self.state();
            let paused: Vec<String> = state
                .items
                .iter()
                .filter(|item| item.paused)
                .map(|item| item.id.clone())
                .collect();
            for id in &paused {
                state.set_paused(id, false);
            }
            if !paused.is_empty() {
                state.save(&self.state_dir)?;
            }
            return Ok(());
        }
        self.set_paused(ids, false)
    }

    pub async fn wait(&self, id: &str) -> Option<SessionOutcome> {
        let handle = {
            let mut handles = self.handles();
            handles.remove(id)
        };
        match handle {
            Some(handle) => handle.wait().await.ok(),
            None => None,
        }
    }

    pub fn backfill(&self, requested: Option<Vec<String>>) -> Result<BackfillSummary> {
        let wanted = requested.unwrap_or_default();
        let mut summary = BackfillSummary::default();
        for volume in &self.config.volumes {
            let stats = MetainfoStats::new();
            let report = crate::metainfo::backfill_locks(
                &volume.root,
                |lock| wanted.is_empty() || wanted.iter().any(|id| id == &lock.id),
                &crate::metainfo::BackfillOptions {
                    persist: true,
                    ..crate::metainfo::BackfillOptions::default()
                },
                &stats,
            )?;
            summary.volume = volume.id.clone();
            summary.processed += report.processed;
            summary.derived += report.derived;
            summary.reused += report.reused;
            summary.conflicts += report.conflicts;
            summary.errors += report.errors;
            summary.skipped += report.skipped;
            summary.bytes_hashed += report.bytes_hashed;
            summary.failures.extend(
                report
                    .failures
                    .into_iter()
                    .map(|failure| format!("{}: {}", failure.id, failure.error)),
            );
        }
        Ok(summary)
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BackfillSummary {
    pub volume: String,
    pub processed: u64,
    pub derived: u64,
    pub reused: u64,
    pub conflicts: u64,
    pub errors: u64,
    pub skipped: u64,
    pub bytes_hashed: u64,
    pub failures: Vec<String>,
}

fn policy_from_config(config: &Config) -> ReachabilityPolicy {
    ReachabilityPolicy::from_config(&config.sharing).unwrap_or_default()
}

fn limits_from_config(config: &Config) -> RuntimeLimits {
    let sharing = &config.sharing;
    RuntimeLimits {
        max_sessions: sharing.max_sessions,
        max_connections: sharing.max_connections,
        upload_slots: sharing.upload_slots,
        global_max_connections: sharing.global_max_connections,
        global_connection_rate_per_sec: sharing.global_connection_rate_per_sec,
        download_rate_bytes: sharing.download_rate_bytes,
        upload_rate_bytes: sharing.upload_rate_bytes,
        ..RuntimeLimits::default()
    }
}

fn transport_config(sharing: &crate::config::SharingConfig) -> Result<TransportConfig> {
    let protocol = Protocol::parse(sharing.protocol.trim())?;
    let encryption = EncryptionMode::parse(sharing.encryption.trim())?;
    Ok(TransportConfig {
        protocol,
        encryption,
        ..TransportConfig::default()
    })
}

fn files_present(volume: &VolumeConfig, lock: &Lock) -> bool {
    if lock.files.is_empty() {
        return false;
    }
    for file in &lock.files {
        let Ok(path) = normalize_path(&file.path) else {
            return false;
        };
        let target = volume.root.join(&lock.target).join(path);
        match std::fs::metadata(&target) {
            Ok(meta) if meta.is_file() && meta.len() == file.size => {}
            _ => return false,
        }
    }
    true
}

fn local_peer_id() -> [u8; 20] {
    let mut id = [0u8; 20];
    if getrandom::fill(&mut id).is_err() {
        id = [7u8; 20];
    }
    let prefix = b"-AR0001-";
    id[..prefix.len()].copy_from_slice(prefix);
    id
}

fn mode_name(mode: ShareMode) -> &'static str {
    match mode {
        ShareMode::Download => "download",
        ShareMode::Seed => "seed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::FileEntry;
    use crate::discovery::pex;
    use crate::sharing::metadata::{
        decode_message, encode_data, MetadataMessage, METADATA_PIECE_SIZE,
    };
    use crate::sharing::piece::PieceBitmap;
    use crate::sharing::reachability::{
        MappingBuilder, NatPmpAdapter, ProtocolAdapter, ReachabilityPolicy,
    };
    use crate::sharing::session::encode_bitfield;
    use crate::sharing::transport::connection::{Connection, Limits};
    use crate::sharing::transport::wire::Message;
    use async_trait::async_trait;
    use sha1::Sha1;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::net::{TcpListener, UdpSocket};
    use tokio::task::JoinHandle;

    fn master_on(manager: &SharingManager) {
        let mut state = manager.state();
        state.master_enabled = true;
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "arca-sharing-manager-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn toml_string(value: &str) -> String {
        let mut escaped = String::with_capacity(value.len());
        for ch in value.chars() {
            match ch {
                '\\' => escaped.push_str("\\\\"),
                '"' => escaped.push_str("\\\""),
                '\n' => escaped.push_str("\\n"),
                '\r' => escaped.push_str("\\r"),
                '\t' => escaped.push_str("\\t"),
                c if (c as u32) < 0x20 => {
                    escaped.push_str(&format!("\\u{:04X}", c as u32));
                }
                c => escaped.push(c),
            }
        }
        escaped
    }

    fn config(root: &std::path::Path) -> Config {
        let path = root.join("arca.toml");
        let archive = toml_string(&root.join("archive").display().to_string());
        let body = format!(
            "[[volumes]]\nid = \"main\"\nroot = \"{archive}\"\n[sharing]\nenabled = true\nlisten = \"127.0.0.1:0\"\npeers = []\n\n[sharing.discovery.dns_seed]\nenabled = false\n\n[sharing.discovery.dht]\nenabled = false\n",
        );
        std::fs::write(&path, body).unwrap();
        Config::load(&path).unwrap()
    }

    #[test]
    fn enable_and_disable_persist_per_item_state_without_starting() {
        let root = temp_dir("state");
        let manager = SharingManager::new(Arc::new(config(&root))).unwrap();
        manager.enable("demo", ItemMode::Seed, true).unwrap();
        assert!(SharingState::load(&root.join("state"))
            .unwrap()
            .is_enabled("demo"));
        assert!(manager.active_item_ids().is_empty());
        assert!(manager.disable("demo").unwrap());
        assert!(!SharingState::load(&root.join("state"))
            .unwrap()
            .is_enabled("demo"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enable_enforces_license_policy_and_records_ack() {
        let root = temp_dir("policy-enable");
        let archive = root.join("archive");
        let mut manifest = Manifest::empty(&archive, "Test");
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "gated-item",
                "target": "01_modelli/gated",
                "license": "mit",
                "gated": true,
                "redistributable": true,
            }))
            .unwrap(),
        );
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "forbidden",
                "target": "01_modelli/forbidden",
                "license": "mit",
                "gated": false,
                "redistributable": false,
            }))
            .unwrap(),
        );
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "clear",
                "target": "01_modelli/clear",
                "license": "apache-2.0",
                "gated": false,
                "redistributable": true,
            }))
            .unwrap(),
        );
        manifest.save(&archive).unwrap();
        let manager = SharingManager::new(Arc::new(config_for(&root, false, &[]))).unwrap();

        let error = manager
            .enable("gated-item", ItemMode::Seed, false)
            .unwrap_err();
        assert!(error.downcast_ref::<LicenseAckRequired>().is_some());
        let error = manager
            .enable("forbidden", ItemMode::Seed, true)
            .unwrap_err();
        assert!(error.downcast_ref::<SharingBlocked>().is_some());

        assert!(!manager.enable("clear", ItemMode::Seed, false).unwrap());
        manager
            .enable("gated-item", ItemMode::Seed, false)
            .unwrap_err();
        assert!(manager.enable("gated-item", ItemMode::Seed, true).unwrap());
        let state = SharingState::load(&root.join("state")).unwrap();
        assert!(state.item("gated-item").unwrap().license_ack.is_some());
        assert!(!manager.enable("gated-item", ItemMode::Seed, false).unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn download_opt_in_stays_allowed_without_a_manifest_entry() {
        let root = temp_dir("policy-download");
        let manager = SharingManager::new(Arc::new(config(&root))).unwrap();
        assert!(!manager.enable("demo", ItemMode::Download, false).unwrap());
        let state = SharingState::load(&root.join("state")).unwrap();
        assert!(state.item("demo").unwrap().license_ack.is_none());
        assert!(!manager.enable("later", ItemMode::Auto, false).unwrap());
        assert!(manager
            .enable("later", ItemMode::Seed, false)
            .unwrap_err()
            .downcast_ref::<LicenseAckRequired>()
            .is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn auto_opt_in_with_present_files_requires_the_ack() {
        let root = temp_dir("policy-auto");
        let archive = root.join("archive");
        write_lock_for(&archive, "demo", "01_modelli/demo");
        std::fs::create_dir_all(archive.join("01_modelli/demo")).unwrap();
        std::fs::write(archive.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        let manager = SharingManager::new(Arc::new(config(&root))).unwrap();
        assert!(manager
            .enable("demo", ItemMode::Auto, false)
            .unwrap_err()
            .downcast_ref::<LicenseAckRequired>()
            .is_some());
        assert!(manager.enable("demo", ItemMode::Auto, true).unwrap());
        let state = SharingState::load(&root.join("state")).unwrap();
        assert!(state.item("demo").unwrap().license_ack.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn start_refuses_to_seed_without_a_matching_ack() {
        let root = temp_dir("policy-start");
        let config = config_for(&root, false, &[]);
        let archive = root.join("archive");
        write_lock_for(&archive, "demo", "01_modelli/demo");
        std::fs::create_dir_all(archive.join("01_modelli/demo")).unwrap();
        std::fs::write(archive.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        let mut state = SharingState::default();
        state.enable("demo", ItemMode::Seed).unwrap();
        state.save(&root.join("state")).unwrap();
        let manager = SharingManager::new(Arc::new(config)).unwrap();
        master_on(&manager);

        let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
        assert_eq!(results.len(), 1);
        assert!(!results[0].started);
        assert!(
            results[0]
                .error
                .contains("license acknowledgement required"),
            "{}",
            results[0].error
        );
        assert!(!results[0].warnings.is_empty());
        assert!(manager.active_item_ids().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn master_switch_gates_start_and_metadata_download() {
        let root = temp_dir("master-gate");
        let manager = SharingManager::new(Arc::new(config(&root))).unwrap();
        manager.enable("demo", ItemMode::Auto, true).unwrap();

        let error = manager
            .start(Some(vec!["demo".to_string()]))
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("global sharing is off"),
            "{error}"
        );
        let error = manager
            .download_metadata("", "fresh", "01_modelli/fresh")
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("global sharing is off"),
            "{error}"
        );

        assert!(manager.active_item_ids().is_empty());
        assert!(!manager.master_enabled());
        let persisted = SharingState::load(&root.join("state")).unwrap();
        assert!(persisted.is_enabled("demo"));
        assert!(!persisted.master_enabled);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn turning_the_master_switch_off_stops_a_live_session() {
        let root = temp_dir("master-stop");
        let config = config_for(&root, false, &[]);
        let archive = root.join("archive");
        write_lock_for(&archive, "demo", "01_modelli/demo");
        std::fs::create_dir_all(archive.join("01_modelli/demo")).unwrap();
        std::fs::write(archive.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        let manager = SharingManager::new(Arc::new(config)).unwrap();
        manager.enable("demo", ItemMode::Seed, true).unwrap();
        manager.set_master(true, Duration::ZERO).await.unwrap();

        let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].started, "{}", results[0].error);

        let report = manager
            .set_master(false, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(report.requested, 1);
        assert!(report.timed_out.is_empty());
        assert!(manager.active_item_ids().is_empty());
        assert!(!manager.master_enabled());
        let persisted = SharingState::load(&root.join("state")).unwrap();
        assert!(!persisted.master_enabled);
        assert!(persisted.is_enabled("demo"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn start_without_a_lock_fails_cleanly() {
        let root = temp_dir("no-lock");
        let manager = SharingManager::new(Arc::new(config(&root))).unwrap();
        master_on(&manager);
        manager.enable("demo", ItemMode::Auto, true).unwrap();
        let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
        assert_eq!(results.len(), 1);
        assert!(!results[0].started);
        assert!(results[0].error.contains("no lock"));
        assert!(manager.active_item_ids().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn files_present_checks_sizes_and_paths() {
        let root = temp_dir("present");
        let volume = VolumeConfig {
            id: "main".to_string(),
            root: root.clone(),
            read_only: false,
        };
        let lock = Lock {
            id: "demo".to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/demo".to_string(),
            total_bytes: 3,
            files: vec![FileEntry {
                path: "a.txt".to_string(),
                size: 3,
                sha256: format!("{:x}", Sha256::digest(b"abc")),
            }],
            selection: None,
            repo_meta: None,
            piece_size: Some(262_144),
            pieces: Some(vec!["a9993e364706816aba3e25717850c26c9cd0d89d".to_string()]),
            piece_protocol: Some("v1".to_string()),
            info_dict: None,
        };
        assert!(!files_present(&volume, &lock));
        std::fs::create_dir_all(root.join("01_modelli/demo")).unwrap();
        std::fs::write(root.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        assert!(files_present(&volume, &lock));
        std::fs::write(root.join("01_modelli/demo/a.txt"), b"abcd").unwrap();
        assert!(!files_present(&volume, &lock));
        let _ = std::fs::remove_dir_all(&root);
    }

    const VALID_HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    fn config_for(root: &std::path::Path, read_only: bool, peers: &[String]) -> Config {
        let path = root.join("arca.toml");
        std::fs::create_dir_all(root.join("archive")).unwrap();
        let archive = toml_string(&root.join("archive").display().to_string());
        let peers_toml = peers
            .iter()
            .map(|peer| format!("\"{}\"", toml_string(peer)))
            .collect::<Vec<_>>()
            .join(", ");
        let body = format!(
            "[[volumes]]\nid = \"main\"\nroot = \"{archive}\"\nread_only = {read_only}\n[sharing]\nenabled = false\nprotocol = \"tcp\"\nencryption = \"disable\"\nlisten = \"127.0.0.1:0\"\npeers = [{peers_toml}]\n\n[sharing.discovery.dns_seed]\nenabled = false\n",
        );
        std::fs::write(&path, body).unwrap();
        Config::load(&path).unwrap()
    }

    fn config_with_reachability(root: &std::path::Path) -> Config {
        let path = root.join("arca.toml");
        std::fs::create_dir_all(root.join("archive")).unwrap();
        let archive = toml_string(&root.join("archive").display().to_string());
        let body = format!(
            "[[volumes]]\nid = \"main\"\nroot = \"{archive}\"\n[sharing]\nenabled = true\nmode = \"wide\"\nprotocol = \"tcp\"\nencryption = \"disable\"\nlisten = \"127.0.0.1:0\"\npeers = []\n\n[sharing.discovery.dns_seed]\nenabled = false\n\n[sharing.reachability]\nenabled = true\nprotocols = [\"natpmp\"]\nlease_secs = 3600\nrenew_secs = 1800\nrefresh_secs = 600\n\n[trust]\nmode = \"strict\"\n",
        );
        std::fs::write(&path, body).unwrap();
        crate::trust::test_support::write_keys_file(
            &root.join("trust-keys.toml"),
            &["seeding", "runner", "import"],
        );
        Config::load(&path).unwrap()
    }

    fn config_strict(root: &std::path::Path) -> Config {
        let path = root.join("arca.toml");
        std::fs::create_dir_all(root.join("archive")).unwrap();
        let archive = toml_string(&root.join("archive").display().to_string());
        let body = format!(
            "[[volumes]]\nid = \"main\"\nroot = \"{archive}\"\n[sharing]\nenabled = true\nprotocol = \"tcp\"\nencryption = \"disable\"\nlisten = \"127.0.0.1:0\"\npeers = []\n\n[sharing.discovery.dns_seed]\nenabled = false\n\n[sharing.discovery.dht]\nenabled = false\n\n[trust]\nmode = \"strict\"\n",
        );
        std::fs::write(&path, body).unwrap();
        crate::trust::test_support::write_keys_file(
            &root.join("trust-keys.toml"),
            &["seeding", "runner", "import"],
        );
        Config::load(&path).unwrap()
    }

    fn seed_item(root: &std::path::Path, signed: bool) -> (Manifest, Lock) {
        let archive = root.join("archive");
        let mut manifest = Manifest::empty(&archive, "Test");
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "demo",
                "target": "01_modelli/demo",
                "repo": "demo/tiny",
                "kind": "model",
                "license": "mit",
                "gated": false,
                "redistributable": true,
            }))
            .unwrap(),
        );
        manifest.save(&archive).unwrap();
        let lock = write_lock_for(&archive, "demo", "01_modelli/demo");
        std::fs::create_dir_all(archive.join("01_modelli/demo")).unwrap();
        std::fs::write(archive.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        if signed {
            crate::trust::sign_item(
                &archive,
                true,
                &lock,
                crate::trust::test_support::test_key(),
                None,
                "2026-12-24T00:00:00Z",
            )
            .unwrap();
        }
        (manifest, lock)
    }

    #[tokio::test]
    async fn strict_seeding_requires_a_trusted_signature_and_quarantines_tampering() {
        let root = temp_dir("strict-seed");
        let config = config_strict(&root);
        let (_manifest, lock) = seed_item(&root, true);
        let manager = SharingManager::new(Arc::new(config.clone())).unwrap();
        manager.enable("demo", ItemMode::Seed, false).unwrap();
        master_on(&manager);
        let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
        assert!(results[0].started, "{}", results[0].error);
        manager
            .stop_and_wait(Some(vec!["demo".to_string()]), Duration::from_secs(5))
            .await
            .unwrap();

        let archive = root.join("archive");
        let lock_path = archive.join("00_meta/locks/demo.json");
        let lock_before = std::fs::read(&lock_path).unwrap();
        std::fs::write(archive.join("01_modelli/demo/a.txt"), b"tampered").unwrap();
        let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
        assert!(!results[0].started);
        assert!(
            results[0].error.contains("trust policy denied seeding"),
            "{}",
            results[0].error
        );
        assert!(
            results[0].error.contains("content_mismatch"),
            "{}",
            results[0].error
        );
        assert_eq!(std::fs::read(&lock_path).unwrap(), lock_before);
        let entries: Vec<_> = std::fs::read_dir(archive.join("01_modelli"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            entries
                .iter()
                .any(|name| name.starts_with("demo.trust-bad-")),
            "{entries:?}"
        );
        let store = crate::trust::TrustStore::load(config.state_dir()).unwrap();
        assert!(store.is_blocked("demo"));
        let events = crate::trust::audit_events(config.state_dir()).unwrap();
        assert!(events.iter().any(|event| {
            event.action == "quarantine"
                && event.destination.is_some()
                && event.key_id.as_deref() == Some(crate::trust::test_support::test_key().key_id())
                && event.content_root.is_some()
        }));
        let _ = lock;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn strict_seeding_denies_unsigned_items_and_quarantine_persists_across_restarts() {
        let root = temp_dir("strict-unsigned-seed");
        let config = config_strict(&root);
        let (_manifest, _lock) = seed_item(&root, false);
        let manager = SharingManager::new(Arc::new(config.clone())).unwrap();
        manager.enable("demo", ItemMode::Seed, false).unwrap();
        master_on(&manager);
        let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
        assert!(!results[0].started);
        assert!(
            results[0].error.contains("unsigned"),
            "{}",
            results[0].error
        );
        assert!(root.join("archive/01_modelli/demo/a.txt").exists());
        assert!(!crate::trust::TrustStore::load(config.state_dir())
            .unwrap()
            .is_blocked("demo"));

        let mut store = crate::trust::TrustStore::load(config.state_dir()).unwrap();
        store
            .insert(crate::trust::BlockedItem {
                item_id: "demo".to_string(),
                reason: "content_mismatch".to_string(),
                key_id: None,
                content_root: None,
                recorded_at: "2026-12-24T00:00:00Z".to_string(),
                target: Some("01_modelli/demo".to_string()),
                destination: None,
                volume: Some("main".to_string()),
                volume_root: None,
                detail: Some("tampered".to_string()),
            })
            .unwrap();
        let restarted = SharingManager::new(Arc::new(config)).unwrap();
        master_on(&restarted);
        let results = restarted
            .start(Some(vec!["demo".to_string()]))
            .await
            .unwrap();
        assert!(!results[0].started);
        assert!(
            results[0].error.contains("quarantined"),
            "{}",
            results[0].error
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn launch_gate_blocks_wide_start_while_trust_mode_is_local_only() {
        let root = temp_dir("launch-gate");
        let mut config = config_for(&root, false, &[]);
        config.sharing.mode = "wide".to_string();
        let archive = root.join("archive");
        let mut manifest = Manifest::empty(&archive, "Test");
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "demo",
                "target": "01_modelli/demo",
                "license": "mit",
                "redistributable": true,
            }))
            .unwrap(),
        );
        manifest.save(&archive).unwrap();
        write_lock_for(&archive, "demo", "01_modelli/demo");
        std::fs::create_dir_all(archive.join("01_modelli/demo")).unwrap();
        std::fs::write(archive.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        let manager = SharingManager::new(Arc::new(config)).unwrap();
        manager.enable("demo", ItemMode::Download, false).unwrap();
        master_on(&manager);
        let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
        assert!(!results[0].started);
        assert!(
            results[0].error.contains("launch gate"),
            "{}",
            results[0].error
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    struct NatPmpFixtureBuilder {
        gateway: SocketAddr,
    }

    #[async_trait]
    impl MappingBuilder for NatPmpFixtureBuilder {
        async fn build(&self, _policy: &ReachabilityPolicy) -> Vec<Arc<dyn ProtocolAdapter>> {
            let adapter = NatPmpAdapter::new(self.gateway, Duration::from_millis(500), 2).unwrap();
            vec![Arc::new(adapter)]
        }
    }

    fn natpmp_map_response(opcode: u8, internal: u16, external: u16, lifetime: u32) -> Vec<u8> {
        let mut response = vec![0u8; 16];
        response[1] = 0x80 | opcode;
        response[8..10].copy_from_slice(&internal.to_be_bytes());
        response[10..12].copy_from_slice(&external.to_be_bytes());
        response[12..16].copy_from_slice(&lifetime.to_be_bytes());
        response
    }

    fn natpmp_address_response(address: &str) -> Vec<u8> {
        let mut response = vec![0u8; 12];
        response[1] = 0x80;
        response[8..12].copy_from_slice(&address.parse::<std::net::Ipv4Addr>().unwrap().octets());
        response
    }

    async fn natpmp_fixture(deletes: Arc<AtomicUsize>) -> (SocketAddr, JoinHandle<()>) {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut buffer = [0u8; 1500];
            loop {
                let Ok(Ok((size, peer))) =
                    tokio::time::timeout(Duration::from_secs(3), socket.recv_from(&mut buffer))
                        .await
                else {
                    break;
                };
                let request = &buffer[..size];
                if request.len() < 2 {
                    continue;
                }
                let opcode = request[1];
                let response = if opcode == 0 {
                    natpmp_address_response("203.0.113.5")
                } else if opcode == 2 {
                    if request.len() < 12 {
                        continue;
                    }
                    let internal = u16::from_be_bytes([request[4], request[5]]);
                    let external = u16::from_be_bytes([request[6], request[7]]);
                    let lifetime =
                        u32::from_be_bytes([request[8], request[9], request[10], request[11]]);
                    if lifetime == 0 {
                        deletes.fetch_add(1, Ordering::SeqCst);
                    }
                    natpmp_map_response(opcode, internal, external, lifetime)
                } else {
                    continue;
                };
                let _ = socket.send_to(&response, peer).await;
            }
        });
        (address, task)
    }

    fn write_lock_for(root: &std::path::Path, id: &str, target: &str) -> Lock {
        let lock = Lock {
            id: id.to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: target.to_string(),
            total_bytes: 3,
            files: vec![FileEntry {
                path: "a.txt".to_string(),
                size: 3,
                sha256: format!("{:x}", Sha256::digest(b"abc")),
            }],
            selection: None,
            repo_meta: None,
            piece_size: Some(262_144),
            pieces: Some(vec!["a9993e364706816aba3e25717850c26c9cd0d89d".to_string()]),
            piece_protocol: Some("v1".to_string()),
            info_dict: None,
        };
        lock.write_lock_only(root).unwrap();
        lock
    }

    #[derive(serde::Serialize)]
    struct FixtureInfo {
        name: String,
        #[serde(rename = "piece length")]
        piece_length: u32,
        #[serde(serialize_with = "fixture_binary")]
        pieces: Vec<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        length: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        files: Option<Vec<FixtureFile>>,
    }

    #[derive(serde::Serialize)]
    struct FixtureFile {
        length: u64,
        path: Vec<String>,
    }

    fn fixture_binary<S>(value: &[u8], serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_bytes(value)
    }

    fn fixture_single_metadata(name: &str, data: &[u8], piece_size: u32) -> Vec<u8> {
        let pieces = data
            .chunks(piece_size as usize)
            .flat_map(|chunk| Sha1::digest(chunk).to_vec())
            .collect();
        serde_bencode::to_bytes(&FixtureInfo {
            name: name.to_string(),
            piece_length: piece_size,
            pieces,
            length: Some(data.len() as u64),
            files: None,
        })
        .unwrap()
    }

    fn fixture_multi_metadata(name: &str, files: &[(&str, &[u8])], piece_size: u32) -> Vec<u8> {
        let mut stream = Vec::new();
        for (_, data) in files {
            stream.extend_from_slice(data);
        }
        let pieces = stream
            .chunks(piece_size as usize)
            .flat_map(|chunk| Sha1::digest(chunk).to_vec())
            .collect();
        serde_bencode::to_bytes(&FixtureInfo {
            name: name.to_string(),
            piece_length: piece_size,
            pieces,
            length: None,
            files: Some(
                files
                    .iter()
                    .map(|(path, data)| FixtureFile {
                        length: data.len() as u64,
                        path: path.split('/').map(str::to_string).collect(),
                    })
                    .collect(),
            ),
        })
        .unwrap()
    }

    async fn read_our_handshake(connection: &mut Connection) -> Option<u8> {
        loop {
            match connection.recv().await {
                Ok(Message::Extended {
                    extended_id,
                    payload,
                }) if extended_id == pex::EXTENSION_HANDSHAKE_ID => {
                    return pex::decode_extension_handshake(&payload)
                        .ok()
                        .and_then(|handshake| handshake.ut_metadata);
                }
                Ok(_) => continue,
                Err(_) => return None,
            }
        }
    }

    async fn serve_metadata(connection: &mut Connection, our_id: u8, peer_id: u8, metadata: &[u8]) {
        let chunks: Vec<&[u8]> = metadata.chunks(METADATA_PIECE_SIZE).collect();
        loop {
            match connection.recv().await {
                Ok(Message::Extended {
                    extended_id,
                    payload,
                }) if extended_id == peer_id => {
                    let Ok(MetadataMessage::Request { piece }) = decode_message(&payload) else {
                        continue;
                    };
                    let Some(chunk) = chunks.get(piece as usize) else {
                        continue;
                    };
                    let Ok(encoded) = encode_data(piece, metadata.len(), chunk) else {
                        break;
                    };
                    if connection
                        .send(&Message::Extended {
                            extended_id: our_id,
                            payload: encoded,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    async fn serve_pieces(connection: &mut Connection, data: &[u8], piece_size: u32) {
        let pieces = crate::metainfo::piece_count(data.len() as u64, piece_size);
        let mut bitmap = PieceBitmap::new(pieces).unwrap();
        for index in 0..pieces {
            bitmap.set(index).unwrap();
        }
        if connection
            .send(&Message::Bitfield {
                bits: encode_bitfield(&bitmap),
            })
            .await
            .is_err()
        {
            return;
        }
        if connection.send(&Message::Unchoke).await.is_err() {
            return;
        }
        loop {
            match connection.recv().await {
                Ok(Message::Request {
                    index,
                    begin,
                    length,
                }) => {
                    let start = index as usize * piece_size as usize + begin as usize;
                    let end = start + length as usize;
                    if end > data.len() {
                        break;
                    }
                    let block = data[start..end].to_vec();
                    if connection
                        .send(&Message::Piece {
                            index,
                            begin,
                            block,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    async fn spawn_metadata_peer(
        metadata: Vec<u8>,
        info_hash: [u8; 20],
        advertise: bool,
    ) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let Ok(mut connection) = Connection::inbound_plain(
                Box::new(stream),
                &[info_hash],
                [9u8; 20],
                Limits::default(),
            )
            .await
            else {
                return;
            };
            let Some(our_id) = read_our_handshake(&mut connection).await else {
                let _ = connection.close().await;
                return;
            };
            let ut_metadata = advertise.then_some(4u8);
            let size = advertise.then_some(metadata.len() as u64);
            let Ok(payload) = pex::encode_extension_handshake_full(None, ut_metadata, size) else {
                let _ = connection.close().await;
                return;
            };
            if connection
                .send(&Message::Extended {
                    extended_id: pex::EXTENSION_HANDSHAKE_ID,
                    payload,
                })
                .await
                .is_err()
            {
                let _ = connection.close().await;
                return;
            }
            if advertise {
                serve_metadata(&mut connection, our_id, 4, &metadata).await;
            } else {
                while connection.recv().await.is_ok() {}
            }
            let _ = connection.close().await;
        });
        (addr, handle)
    }

    async fn spawn_metadata_then_pieces(
        metadata: Vec<u8>,
        data: Vec<u8>,
        piece_size: u32,
    ) -> (SocketAddr, JoinHandle<()>) {
        let info_hash: [u8; 20] = Sha1::digest(&metadata).into();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await {
                if let Ok(mut connection) = Connection::inbound_plain(
                    Box::new(stream),
                    &[info_hash],
                    [9u8; 20],
                    Limits::default(),
                )
                .await
                {
                    if let Some(our_id) = read_our_handshake(&mut connection).await {
                        if let Ok(payload) = pex::encode_extension_handshake_full(
                            None,
                            Some(4),
                            Some(metadata.len() as u64),
                        ) {
                            let _ = connection
                                .send(&Message::Extended {
                                    extended_id: pex::EXTENSION_HANDSHAKE_ID,
                                    payload,
                                })
                                .await;
                            serve_metadata(&mut connection, our_id, 4, &metadata).await;
                        }
                    }
                    let _ = connection.close().await;
                }
            }
            if let Ok((stream, _)) = listener.accept().await {
                if let Ok(mut connection) = Connection::inbound_plain(
                    Box::new(stream),
                    &[info_hash],
                    [9u8; 20],
                    Limits::default(),
                )
                .await
                {
                    serve_pieces(&mut connection, &data, piece_size).await;
                    let _ = connection.close().await;
                }
            }
        });
        (addr, handle)
    }

    #[tokio::test]
    async fn metadata_download_rejects_duplicate_id_and_target() {
        let root = temp_dir("download-duplicate");
        let manager = SharingManager::new(Arc::new(config_for(&root, false, &[]))).unwrap();
        master_on(&manager);
        write_lock_for(&root.join("archive"), "existing", "01_modelli/existing");
        assert!(manager
            .download_metadata(VALID_HASH, "existing", "01_modelli/new")
            .await
            .is_err());
        assert!(manager
            .download_metadata(VALID_HASH, "fresh", "01_modelli/existing")
            .await
            .is_err());
        assert!(!root.join("state").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn pending_metadata_downloads_reserve_the_id_and_target() {
        let root = temp_dir("download-reservation");
        let manager = SharingManager::new(Arc::new(config_for(&root, false, &[]))).unwrap();
        master_on(&manager);
        manager
            .pending_downloads
            .lock()
            .unwrap()
            .insert("demo".to_string(), "01_modelli/demo".to_string());
        let same_id = manager
            .download_metadata(VALID_HASH, "demo", "01_modelli/other")
            .await
            .unwrap_err();
        assert!(same_id.to_string().contains("already in progress"));
        let same_target = manager
            .download_metadata(VALID_HASH, "other", "01_modelli/demo")
            .await
            .unwrap_err();
        assert!(same_target.to_string().contains("already used"));
        assert_eq!(
            manager.conflicting_item(&["demo".to_string()]),
            Some("demo".to_string())
        );
        assert_eq!(
            manager.active_target_conflict("01_modelli/demo"),
            Some("demo".to_string())
        );
        manager.pending_downloads.lock().unwrap().clear();
        assert_eq!(manager.conflicting_item(&["demo".to_string()]), None);
        assert_eq!(manager.active_target_conflict("01_modelli/demo"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn metadata_download_rejects_unsafe_input_before_writing() {
        let root = temp_dir("download-unsafe");
        let manager = SharingManager::new(Arc::new(config_for(&root, false, &[]))).unwrap();
        master_on(&manager);
        assert!(manager
            .download_metadata("not-an-info-hash", "demo", "01_modelli/demo")
            .await
            .is_err());
        assert!(manager
            .download_metadata(VALID_HASH, "../escape", "01_modelli/demo")
            .await
            .is_err());
        assert!(manager
            .download_metadata(VALID_HASH, "demo", "../escape")
            .await
            .is_err());
        assert!(manager
            .download_metadata(VALID_HASH, "", "01_modelli/demo")
            .await
            .is_err());
        assert!(manager
            .download_metadata(VALID_HASH, "demo", "")
            .await
            .is_err());
        assert!(!root.join("state").exists());
        assert!(!root.join("archive").join("00_meta").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn metadata_download_requires_a_writable_volume() {
        let root = temp_dir("download-read-only");
        let manager = SharingManager::new(Arc::new(config_for(&root, true, &[]))).unwrap();
        master_on(&manager);
        assert!(manager
            .download_metadata(VALID_HASH, "demo", "01_modelli/demo")
            .await
            .is_err());
        assert!(!root.join("state").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn manager_construction_stays_inert_with_persisted_opt_ins() {
        let root = temp_dir("inert");
        std::fs::create_dir_all(root.join("state")).unwrap();
        std::fs::write(
            root.join("state").join("sharing.json"),
            r#"{"schema":1,"enabled":true,"items":[{"id":"demo","enabled":true,"mode":"download","added_at":"2026-01-01T00:00:00+01:00"}]}"#,
        )
        .unwrap();
        let manager = SharingManager::new(Arc::new(config_for(&root, false, &[]))).unwrap();
        assert_eq!(manager.runtime().active_sessions(), 0);
        let status = manager.status();
        assert!(status.sessions.is_empty());
        assert!(status.reachability.sessions.is_empty());
        assert_eq!(status.reachability.stats.sessions_started, 0);
        assert_eq!(status.reachability.mapping.add_succeeded, 0);
        assert!(manager.runtime().is_opted_in("demo"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn startup_with_enabled_sharing_binds_no_listener_and_runs_no_discovery() {
        let root = temp_dir("inert-listener");
        let mut config = config(&root);
        config.sharing.global_max_connections = 7;
        config.sharing.global_connection_rate_per_sec = 3;
        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listen = probe.local_addr().unwrap();
        drop(probe);
        config.sharing.listen = listen.to_string();
        let manager = SharingManager::new(Arc::new(config)).unwrap();
        let status = manager.status();
        assert!(status.config_enabled);
        assert!(!status.master_enabled);
        assert!(status.sessions.is_empty());
        assert_eq!(
            status.discovery,
            crate::discovery::stats::DiscoveryStatsSnapshot::default()
        );
        assert_eq!(status.global_limits.active_connections, 0);
        assert_eq!(status.global_limits.max_connections, 7);
        assert_eq!(status.global_limits.connection_rate_per_sec, 3);
        assert_eq!(status.global_limits.connection_attempts, 0);
        assert!(status.exposure.listen_loopback);
        assert!(!status.exposure.reverse_proxy_or_firewall_required);
        let rebound = TcpListener::bind(listen).await;
        assert!(
            rebound.is_ok(),
            "sharing must not bind its listener during manager construction"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn launch_gate_runtime_rejects_public_discovery_while_local_only() {
        for case in ["dns", "dht"] {
            let root = temp_dir(&format!("launch-gate-{case}"));
            let mut config = config(&root);
            config.sharing.mode = "lan".to_string();
            config.trust.mode = "local_only".to_string();
            if case == "dns" {
                config.sharing.discovery.dns_seed.enabled = true;
                config.sharing.discovery.dns_seed.host = "seed.example".to_string();
            } else {
                config.sharing.discovery.dht.enabled = true;
            }
            let manager = SharingManager::new(Arc::new(config)).unwrap();
            master_on(&manager);
            let err = manager
                .download_metadata(VALID_HASH, "demo", "01_modelli/demo")
                .await
                .unwrap_err()
                .to_string();
            assert!(err.contains("launch gate"), "{case}: {err}");
            if case == "dns" {
                assert!(err.contains("DNS seed"), "{case}: {err}");
            } else {
                assert!(err.contains("DHT"), "{case}: {err}");
            }

            manager.enable("demo", ItemMode::Download, false).unwrap();
            let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
            assert!(!results[0].started, "{case}");
            assert!(
                results[0].error.contains("launch gate"),
                "{}",
                results[0].error
            );
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[tokio::test]
    async fn live_discovery_stats_are_shared_accumulated_and_serialized() {
        let root = temp_dir("discovery-stats");
        let mut config = config(&root);
        config.trust.mode = "lan_trusted".to_string();
        config.sharing.discovery.pex.enabled = false;
        let manager = SharingManager::new(Arc::new(config)).unwrap();
        master_on(&manager);
        let before = manager.status();
        assert_eq!(before.discovery.lookups, 0);
        let source = manager.endpoints().unwrap();
        let found = source.endpoints(&[7u8; 20]).await.unwrap();
        assert!(found.is_empty());
        let after = manager.status();
        assert_eq!(after.discovery.lookups, 1);
        assert_eq!(after.global_limits.connection_attempts, 0);
        let json = serde_json::to_value(&after).unwrap();
        assert_eq!(json["discovery"]["lookups"], 1);
        assert_eq!(json["global_limits"]["max_connections"], 128);
        assert_eq!(json["global_limits"]["connection_rate_per_sec"], 64);
        assert_eq!(json["exposure"]["wide"], false);
        assert_eq!(json["exposure"]["reachability_enabled"], false);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn announce_gate_requires_seed_verified_wide_strict_and_bound_port() {
        let root = temp_dir("announce-gates");
        let mut wide = config_strict(&root);
        wide.sharing.mode = "wide".to_string();
        let manager = SharingManager::new(Arc::new(wide)).unwrap();
        assert_eq!(
            manager
                .session_announce(ShareMode::Seed, true, Some(6881))
                .input()
                .announce_port(),
            Some(6881)
        );
        for (mode, verified, port) in [
            (ShareMode::Download, true, Some(6881)),
            (ShareMode::Seed, false, Some(6881)),
            (ShareMode::Seed, true, None),
            (ShareMode::Seed, true, Some(0)),
        ] {
            assert_eq!(
                manager
                    .session_announce(mode, verified, port)
                    .input()
                    .announce_port(),
                None,
                "mode={mode:?} verified={verified} port={port:?}"
            );
        }

        let lan_root = temp_dir("announce-gates-lan");
        let lan = config_strict(&lan_root);
        let lan_manager = SharingManager::new(Arc::new(lan)).unwrap();
        assert_eq!(
            lan_manager
                .session_announce(ShareMode::Seed, true, Some(6881))
                .input()
                .announce_port(),
            None
        );

        let lan_trusted_root = temp_dir("announce-gates-lan-trusted");
        let mut lan_trusted = config_strict(&lan_trusted_root);
        lan_trusted.sharing.mode = "wide".to_string();
        lan_trusted.trust.mode = "lan_trusted".to_string();
        let lan_trusted_manager = SharingManager::new(Arc::new(lan_trusted)).unwrap();
        assert_eq!(
            lan_trusted_manager
                .session_announce(ShareMode::Seed, true, Some(6881))
                .input()
                .announce_port(),
            None
        );

        let local_root = temp_dir("announce-gates-local");
        let local = config_for(&local_root, false, &[]);
        let local_manager = SharingManager::new(Arc::new(local)).unwrap();
        assert_eq!(
            local_manager
                .session_announce(ShareMode::Seed, true, Some(6881))
                .input()
                .announce_port(),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&lan_root);
        let _ = std::fs::remove_dir_all(&lan_trusted_root);
        let _ = std::fs::remove_dir_all(&local_root);
    }

    #[test]
    fn announce_gate_follows_trust_verification_and_denial() {
        let signed_root = temp_dir("announce-trust-signed");
        let mut signed_config = config_strict(&signed_root);
        signed_config.sharing.mode = "wide".to_string();
        let (_manifest, signed_lock) = seed_item(&signed_root, true);
        let verified = crate::trust::enforce_lock(
            &signed_config,
            &signed_root.join("archive"),
            Some("main"),
            false,
            &signed_lock,
            None,
            crate::trust::TrustScope::Seeding,
            true,
        )
        .unwrap();
        assert!(verified.allowed && verified.verified && !verified.blocked);
        let manager = SharingManager::new(Arc::new(signed_config)).unwrap();
        assert_eq!(
            manager
                .session_announce(ShareMode::Seed, verified.verified, Some(6881))
                .input()
                .announce_port(),
            Some(6881)
        );

        let unsigned_root = temp_dir("announce-trust-local-unsigned");
        let local_config = config_for(&unsigned_root, false, &[]);
        let (_manifest, unsigned_lock) = seed_item(&unsigned_root, false);
        let legacy = crate::trust::enforce_lock(
            &local_config,
            &unsigned_root.join("archive"),
            Some("main"),
            false,
            &unsigned_lock,
            None,
            crate::trust::TrustScope::Seeding,
            true,
        )
        .unwrap();
        assert!(legacy.allowed && !legacy.verified);
        let local_manager = SharingManager::new(Arc::new(local_config)).unwrap();
        assert_eq!(
            local_manager
                .session_announce(ShareMode::Seed, legacy.verified, Some(6881))
                .input()
                .announce_port(),
            None
        );

        let strict_root = temp_dir("announce-trust-strict-unsigned");
        let strict_config = config_strict(&strict_root);
        let (_manifest, strict_unsigned) = seed_item(&strict_root, false);
        let denied = crate::trust::enforce_lock(
            &strict_config,
            &strict_root.join("archive"),
            Some("main"),
            false,
            &strict_unsigned,
            None,
            crate::trust::TrustScope::Seeding,
            true,
        )
        .unwrap_err();
        assert!(denied.to_string().contains("unsigned"), "{denied}");
        let strict_manager = SharingManager::new(Arc::new(strict_config)).unwrap();
        assert_eq!(
            strict_manager
                .session_announce(ShareMode::Seed, false, Some(6881))
                .input()
                .announce_port(),
            None
        );

        let untrusted_root = temp_dir("announce-trust-local-unknown-key");
        let untrusted_config = config_for(&untrusted_root, false, &[]);
        let (_manifest, untrusted_lock) = seed_item(&untrusted_root, true);
        let untrusted = crate::trust::enforce_lock(
            &untrusted_config,
            &untrusted_root.join("archive"),
            Some("main"),
            false,
            &untrusted_lock,
            None,
            crate::trust::TrustScope::Seeding,
            true,
        )
        .unwrap();
        assert!(untrusted.allowed && !untrusted.verified);
        let untrusted_manager = SharingManager::new(Arc::new(untrusted_config)).unwrap();
        assert_eq!(
            untrusted_manager
                .session_announce(ShareMode::Seed, untrusted.verified, Some(6881))
                .input()
                .announce_port(),
            None
        );

        let tampered_root = temp_dir("announce-trust-tampered");
        let tampered_config = config_strict(&tampered_root);
        let (_manifest, tampered_lock) = seed_item(&tampered_root, true);
        std::fs::write(
            tampered_root.join("archive/01_modelli/demo/a.txt"),
            b"tampered",
        )
        .unwrap();
        let tampered = crate::trust::enforce_lock(
            &tampered_config,
            &tampered_root.join("archive"),
            Some("main"),
            false,
            &tampered_lock,
            None,
            crate::trust::TrustScope::Seeding,
            true,
        )
        .unwrap_err();
        assert!(
            tampered.to_string().contains("content_mismatch"),
            "{tampered}"
        );
        let tampered_manager = SharingManager::new(Arc::new(tampered_config)).unwrap();
        assert_eq!(
            tampered_manager
                .session_announce(ShareMode::Seed, false, Some(6881))
                .input()
                .announce_port(),
            None
        );

        let _ = std::fs::remove_dir_all(&signed_root);
        let _ = std::fs::remove_dir_all(&unsigned_root);
        let _ = std::fs::remove_dir_all(&strict_root);
        let _ = std::fs::remove_dir_all(&untrusted_root);
        let _ = std::fs::remove_dir_all(&tampered_root);
    }

    #[tokio::test]
    async fn startup_remains_inert_with_wide_strict_dht_configured() {
        let root = temp_dir("announce-startup-inert");
        let mut config = config_strict(&root);
        config.sharing.mode = "wide".to_string();
        config.sharing.discovery.dht.enabled = true;
        let manager = SharingManager::new(Arc::new(config)).unwrap();
        let status = manager.status();
        assert!(status.config_enabled);
        assert!(!status.master_enabled);
        assert!(status.sessions.is_empty());
        assert_eq!(
            status.discovery,
            crate::discovery::stats::DiscoveryStatsSnapshot::default()
        );
        assert_eq!(manager.runtime().active_sessions(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn reachability_maps_a_real_listener_and_stops() {
        let root = temp_dir("reachability-e2e");
        let deletes = Arc::new(AtomicUsize::new(0));
        let (gateway, fixture) = natpmp_fixture(deletes.clone()).await;
        let manager = SharingManager::new_with_builder(
            Arc::new(config_with_reachability(&root)),
            Arc::new(NatPmpFixtureBuilder { gateway }),
        )
        .unwrap();
        let archive = root.join("archive");
        let mut manifest = Manifest::empty(&archive, "Test");
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id": "demo",
                "target": "01_modelli/demo",
                "license": "mit",
                "gated": false,
                "redistributable": true,
            }))
            .unwrap(),
        );
        manifest.save(&archive).unwrap();
        let mut lock = write_lock_for(&archive, "demo", "01_modelli/demo");
        lock.repo_meta = Some(crate::archive::RepoMetadata {
            license: "mit".to_string(),
            license_source: "huggingface-card".to_string(),
            documentation: vec!["README.md".to_string()],
            ..Default::default()
        });
        lock.write_lock_only(&archive).unwrap();
        std::fs::create_dir_all(archive.join("01_modelli/demo")).unwrap();
        std::fs::write(archive.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        std::fs::write(archive.join("01_modelli/demo/README.md"), b"demo").unwrap();
        crate::trust::sign_item(
            &archive,
            true,
            &lock,
            crate::trust::test_support::test_key(),
            None,
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        manager.enable("demo", ItemMode::Seed, true).unwrap();
        master_on(&manager);

        let results = manager.start(Some(vec!["demo".to_string()])).await.unwrap();
        assert!(results[0].started, "{}", results[0].error);

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let status = manager.status();
            if status
                .reachability
                .sessions
                .iter()
                .any(|session| session.id == "demo" && session.view.ipv4.state == "mapped")
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "reachability did not become mapped: {:?}",
                status.reachability
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let report = manager
            .stop_and_wait(Some(vec!["demo".to_string()]), Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(report.requested, 1);
        assert!(report.timed_out.is_empty());
        assert!(deletes.load(Ordering::SeqCst) >= 1);
        let status = manager.status();
        assert_eq!(status.reachability.stats.sessions_started, 1);
        assert_eq!(status.reachability.stats.sessions_stopped, 1);
        assert!(status.reachability.mapping.add_succeeded >= 1);
        assert!(status.reachability.mapping.delete_succeeded >= 1);
        fixture.abort();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn metadata_download_reports_a_failed_fetch_without_a_lock() {
        let root = temp_dir("download-fetch-fail");
        let data = b"abcdef".to_vec();
        let metadata = fixture_single_metadata("f", &data, 2);
        let info_hash: [u8; 20] = Sha1::digest(&metadata).into();
        let (addr, fixture) = spawn_metadata_peer(metadata, info_hash, false).await;
        let manager =
            SharingManager::new(Arc::new(config_for(&root, false, &[addr.to_string()]))).unwrap();
        master_on(&manager);
        assert!(manager
            .download_metadata(&hex::encode(info_hash), "demo", "01_modelli/demo")
            .await
            .is_err());
        assert!(!root.join("archive/00_meta/locks/demo.json").exists());
        assert!(!root.join("archive/01_modelli/demo").exists());
        assert_eq!(manager.status().metadata.fetches_failed, 1);
        let _ = fixture.await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn metadata_download_runs_end_to_end_and_writes_the_lock_last() {
        let root = temp_dir("download-e2e");
        let data = b"0123456789abcdef".to_vec();
        let metadata = fixture_single_metadata("f", &data, 2);
        let info_hash: [u8; 20] = Sha1::digest(&metadata).into();
        let (addr, fixture) = spawn_metadata_then_pieces(metadata.clone(), data.clone(), 2).await;
        let manager =
            SharingManager::new(Arc::new(config_for(&root, false, &[addr.to_string()]))).unwrap();
        master_on(&manager);
        let report = manager
            .download_metadata(&hex::encode(info_hash), "demo", "01_modelli/demo")
            .await
            .unwrap();
        assert_eq!(report.id, "demo");
        assert_eq!(report.target, "01_modelli/demo");
        assert_eq!(report.info_hash, hex::encode(info_hash));
        assert_eq!(report.metadata_bytes, metadata.len() as u64);
        assert_eq!(report.pieces, 8);
        assert_eq!(report.endpoints, 1);

        let outcome = tokio::time::timeout(Duration::from_secs(5), manager.wait("demo"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            outcome,
            SessionOutcome::Completed {
                pieces: 8,
                bytes: 16,
                lock_written: true,
            }
        );
        let item_root = root.join("archive/01_modelli/demo");
        assert_eq!(std::fs::read(item_root.join("f")).unwrap(), data);
        assert!(!item_root.join(".incomplete").exists());

        let lock = Lock::load(&root.join("archive"), "demo").unwrap().unwrap();
        assert_eq!(lock.piece_size, Some(2));
        assert_eq!(lock.piece_protocol.as_deref(), Some("v1"));
        assert_eq!(lock.pieces.as_ref().unwrap().len(), 8);
        assert_eq!(lock.files.len(), 1);
        assert_eq!(lock.files[0].sha256, format!("{:x}", Sha256::digest(&data)));

        let status = manager.status();
        assert_eq!(status.metadata.fetches_started, 1);
        assert_eq!(status.metadata.fetches_succeeded, 1);
        assert_eq!(status.metadata.fetches_failed, 0);
        assert_eq!(status.metadata.metadata_bytes, metadata.len() as u64);
        assert_eq!(status.metadata.parsed_pieces, 8);
        assert_eq!(status.metadata.parse_rejections, 0);

        fixture.await.unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn metadata_download_fails_without_peers_and_writes_nothing() {
        let root = temp_dir("download-no-peers");
        let manager = SharingManager::new(Arc::new(config_for(&root, false, &[]))).unwrap();
        master_on(&manager);
        let error = manager
            .download_metadata(VALID_HASH, "demo", "01_modelli/demo")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("metadata fetch"));
        assert!(!root.join("archive/00_meta/locks/demo.json").exists());
        assert!(!root.join("archive/01_modelli/demo").exists());
        assert_eq!(manager.status().metadata.fetches_failed, 1);
        assert_eq!(manager.conflicting_item(&["demo".to_string()]), None);
        assert_eq!(manager.active_target_conflict("01_modelli/demo"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn metadata_download_rejects_unsafe_metadata_without_writing() {
        let root = temp_dir("download-unsafe-metadata");
        let metadata = fixture_multi_metadata("demo", &[("../escape", b"abc")], 3);
        let info_hash: [u8; 20] = Sha1::digest(&metadata).into();
        let (addr, fixture) = spawn_metadata_peer(metadata, info_hash, true).await;
        let manager =
            SharingManager::new(Arc::new(config_for(&root, false, &[addr.to_string()]))).unwrap();
        master_on(&manager);
        let error = manager
            .download_metadata(&hex::encode(info_hash), "demo", "01_modelli/demo")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("fetched metadata"));
        assert!(!root.join("archive/00_meta/locks/demo.json").exists());
        assert!(!root.join("archive/01_modelli/demo").exists());
        assert_eq!(manager.status().metadata.parse_rejections, 1);
        let _ = fixture.await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
