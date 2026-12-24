use super::driver::{self, DownloadFinalizer, DriverSetup};
use super::global::{GlobalConnectionGate, GlobalLimitStatsSnapshot};
use super::limits::RuntimeLimits;
use super::policy::{PolicyDecision, ShareMode, SharingPolicy};
use super::stats::{RuntimeStats, RuntimeStatsSnapshot, SessionProgress, SessionProgressSnapshot};
use super::{SessionRequest, CONTROL_CANCEL, CONTROL_PAUSE, CONTROL_RUNNING, CONTROL_STOP};
use crate::metainfo::{
    canonical_layout, derive_swarm_key, info_dict_bytes, prepare_for_sharing, verify_item,
    Metainfo, MetainfoStats, PrepareOptions, PrepareResult,
};
use crate::sharing::piece::{resolve_item_root, PieceMap, ResumeBitmap};
use crate::sharing::reachability::ReachabilityHandle;
use crate::sharing::session::{SessionConfig, SessionKey, SwarmSession};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionOutcome {
    Completed {
        pieces: u64,
        bytes: u64,
        lock_written: bool,
    },
    Paused,
    Cancelled,
    Stopped,
    Failed {
        reason: String,
    },
}

pub struct SessionHandle {
    item_id: String,
    mode: ShareMode,
    control: Arc<AtomicU8>,
    notify: Arc<Notify>,
    progress: Arc<SessionProgress>,
    reachability: Option<Arc<ReachabilityHandle>>,
    join: JoinHandle<SessionOutcome>,
}

impl SessionHandle {
    pub fn item_id(&self) -> &str {
        &self.item_id
    }

    pub fn mode(&self) -> ShareMode {
        self.mode
    }

    pub fn is_finished(&self) -> bool {
        self.join.is_finished()
    }

    pub fn progress(&self) -> SessionProgressSnapshot {
        self.progress.snapshot()
    }

    pub fn reachability(&self) -> Option<&ReachabilityHandle> {
        self.reachability.as_deref()
    }

    pub fn pause(&self) -> Result<()> {
        self.request(CONTROL_PAUSE)
    }

    pub fn cancel(&self) -> Result<()> {
        self.request(CONTROL_CANCEL)
    }

    pub fn stop(&self) -> Result<()> {
        self.request(CONTROL_STOP)
    }

    pub async fn wait(self) -> Result<SessionOutcome> {
        self.join
            .await
            .map_err(|error| anyhow!("sharing session task failed: {error}"))
    }

    fn request(&self, command: u8) -> Result<()> {
        if self.join.is_finished() {
            bail!("sharing session has already finished");
        }
        self.control.store(command, Ordering::SeqCst);
        self.notify.notify_one();
        Ok(())
    }
}

struct ActiveSession {
    mode: ShareMode,
    target: String,
    control: Arc<AtomicU8>,
}

#[derive(Default)]
struct Registry {
    sessions: Mutex<HashMap<String, ActiveSession>>,
}

impl Registry {
    fn register(
        &self,
        item_id: &str,
        target: &str,
        mode: ShareMode,
        control: Arc<AtomicU8>,
        max_sessions: usize,
    ) -> Result<()> {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if sessions.contains_key(item_id) {
            bail!("a sharing session for {item_id} is already active");
        }
        if sessions.values().any(|session| session.target == target) {
            bail!("another sharing session already uses target {target}");
        }
        if sessions.len() >= max_sessions.max(1) {
            bail!("maximum number of sharing sessions reached");
        }
        sessions.insert(
            item_id.to_string(),
            ActiveSession {
                mode,
                target: target.to_string(),
                control,
            },
        );
        Ok(())
    }

    fn release(&self, item_id: &str) {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        sessions.remove(item_id);
    }

    fn len(&self) -> usize {
        self.sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .len()
    }

    fn control(&self, item_id: &str) -> Option<Arc<AtomicU8>> {
        self.sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(item_id)
            .map(|session| session.control.clone())
    }
}

struct RegistryGuard {
    registry: Arc<Registry>,
    item_id: String,
}

impl Drop for RegistryGuard {
    fn drop(&mut self) {
        self.registry.release(&self.item_id);
    }
}

struct Prepared {
    key: [u8; 20],
    metainfo: Metainfo,
    map: PieceMap,
    item_root: PathBuf,
}

pub struct SharingRuntime {
    limits: RuntimeLimits,
    policy: Mutex<SharingPolicy>,
    registry: Arc<Registry>,
    stats: Arc<RuntimeStats>,
    global_gate: Arc<GlobalConnectionGate>,
}

impl SharingRuntime {
    pub fn new(limits: RuntimeLimits) -> Self {
        let global_gate = Arc::new(GlobalConnectionGate::new(
            limits.global_max_connections(),
            limits.global_connection_rate_per_sec(),
        ));
        Self {
            limits,
            policy: Mutex::new(SharingPolicy::new()),
            registry: Arc::new(Registry::default()),
            stats: Arc::new(RuntimeStats::new()),
            global_gate,
        }
    }

    pub fn limits(&self) -> &RuntimeLimits {
        &self.limits
    }

    pub fn stats(&self) -> RuntimeStatsSnapshot {
        self.stats.snapshot()
    }

    pub fn global_limits(&self) -> GlobalLimitStatsSnapshot {
        self.global_gate.snapshot()
    }

    pub fn opt_in(&self, item_id: impl Into<String>) {
        self.policy
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .opt_in(item_id);
    }

    pub fn opt_out(&self, item_id: &str) {
        self.policy
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .opt_out(item_id);
    }

    pub fn is_opted_in(&self, item_id: &str) -> bool {
        self.policy
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_opted_in(item_id)
    }

    pub fn active_sessions(&self) -> usize {
        self.registry.len()
    }

    pub fn session_control(&self, item_id: &str) -> Option<Arc<AtomicU8>> {
        self.registry.control(item_id)
    }

    pub fn start_download(&self, request: SessionRequest) -> Result<SessionHandle> {
        self.start(request, ShareMode::Download, None)
    }

    pub fn start_download_with_reachability(
        &self,
        request: SessionRequest,
        reachability: Option<Arc<ReachabilityHandle>>,
    ) -> Result<SessionHandle> {
        self.start(request, ShareMode::Download, reachability)
    }

    pub fn start_seed(&self, request: SessionRequest) -> Result<SessionHandle> {
        self.start(request, ShareMode::Seed, None)
    }

    pub fn start_seed_with_reachability(
        &self,
        request: SessionRequest,
        reachability: Option<Arc<ReachabilityHandle>>,
    ) -> Result<SessionHandle> {
        self.start(request, ShareMode::Seed, reachability)
    }

    pub fn start_metadata_download(
        &self,
        request: super::ProvisionalSessionRequest,
    ) -> Result<SessionHandle> {
        let super::ProvisionalSessionRequest {
            root,
            state_dir,
            trust,
            connector,
            listener,
            local_peer_id,
            endpoints,
            session,
            read_only,
            id,
            target,
            item,
        } = request;
        let mode = ShareMode::Download;
        match self
            .policy
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .decide(&id, mode, read_only, false)
        {
            PolicyDecision::Allow(_) => {}
            PolicyDecision::Deny(denial) => bail!("{denial}"),
        }

        let control = Arc::new(AtomicU8::new(CONTROL_RUNNING));
        let notify = Arc::new(Notify::new());
        self.registry.register(
            &id,
            &target,
            mode,
            control.clone(),
            self.limits.max_sessions(),
        )?;

        let metainfo = item.metainfo();
        let map = match PieceMap::new(item.layout.clone(), &metainfo)
            .context("cannot map pieces for the provisional item")
        {
            Ok(map) => map,
            Err(error) => {
                self.registry.release(&id);
                return Err(error);
            }
        };
        let item_root = match resolve_item_root(&root, &target)
            .context("cannot resolve the provisional item target")
        {
            Ok(item_root) => item_root,
            Err(error) => {
                self.registry.release(&id);
                return Err(error);
            }
        };
        if let Err(error) = self.limits.check_disk(&root, map.total_bytes()) {
            self.registry.release(&id);
            return Err(error);
        }
        let resume = match ResumeBitmap::load_or_reset(
            &state_dir,
            &id,
            &item.info_hash,
            item.piece_size,
            map.piece_count(),
        ) {
            Ok((resume, _)) => resume,
            Err(error) => {
                self.registry.release(&id);
                return Err(error).context("cannot load the provisional resume bitmap");
            }
        };
        if let Err(error) = resume.save(&state_dir) {
            self.registry.release(&id);
            return Err(error).context("cannot persist the provisional resume bitmap");
        }

        let lock = item.provisional_lock(id.clone(), target.clone());
        let prepared = Prepared {
            key: item.info_hash,
            metainfo,
            map,
            item_root,
        };
        self.launch(
            root,
            id,
            mode,
            lock,
            state_dir,
            connector,
            listener,
            local_peer_id,
            endpoints,
            session,
            control,
            notify,
            prepared,
            None,
            true,
            trust,
        )
    }

    fn start(
        &self,
        request: SessionRequest,
        mode: ShareMode,
        reachability: Option<Arc<ReachabilityHandle>>,
    ) -> Result<SessionHandle> {
        let SessionRequest {
            root,
            lock,
            state_dir,
            trust,
            connector,
            listener,
            local_peer_id,
            endpoints,
            session,
            read_only,
        } = request;
        let item_id = lock.id.clone();
        let target = lock.target.clone();
        let verified_for_seed = mode == ShareMode::Seed;
        match self
            .policy
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .decide(&item_id, mode, read_only, verified_for_seed)
        {
            PolicyDecision::Allow(_) => {}
            PolicyDecision::Deny(denial) => bail!("{denial}"),
        }

        let control = Arc::new(AtomicU8::new(CONTROL_RUNNING));
        let notify = Arc::new(Notify::new());
        self.registry.register(
            &item_id,
            &target,
            mode,
            control.clone(),
            self.limits.max_sessions(),
        )?;

        let prepared = self.prepare(&root, &lock, mode);
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.registry.release(&item_id);
                return Err(error);
            }
        };
        self.launch(
            root,
            item_id,
            mode,
            lock,
            state_dir,
            connector,
            listener,
            local_peer_id,
            endpoints,
            session,
            control,
            notify,
            prepared,
            reachability,
            false,
            trust,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn launch(
        &self,
        root: PathBuf,
        item_id: String,
        mode: ShareMode,
        lock: crate::archive::Lock,
        state_dir: PathBuf,
        connector: crate::sharing::transport::Connector,
        listener: Option<crate::sharing::transport::Listeners>,
        local_peer_id: [u8; 20],
        endpoints: Box<dyn super::EndpointSource>,
        session: SessionConfig,
        control: Arc<AtomicU8>,
        notify: Arc<Notify>,
        prepared: Prepared,
        reachability: Option<Arc<ReachabilityHandle>>,
        provisional: bool,
        trust: Option<crate::trust::TrustContext>,
    ) -> Result<SessionHandle> {
        let session_config = self.limits.bounded_session(session);
        let built = self.build(&lock, &state_dir, &prepared, session_config, mode);
        let mut swarm = match built {
            Ok(swarm) => swarm,
            Err(error) => {
                self.registry.release(&item_id);
                return Err(error);
            }
        };
        if mode == ShareMode::Seed {
            let mut serving_lock = lock.clone();
            serving_lock.piece_size = Some(prepared.metainfo.piece_size);
            serving_lock.pieces = Some(prepared.metainfo.pieces.clone());
            serving_lock.piece_protocol = Some(prepared.metainfo.protocol.clone());
            let serving = (|| -> Result<()> {
                let serving_key = derive_swarm_key(&serving_lock)?;
                if *serving_key.as_bytes() != prepared.key {
                    bail!("serving metadata does not match the prepared swarm key");
                }
                let bytes = info_dict_bytes(&serving_lock)?;
                swarm
                    .set_serving_metadata(bytes)
                    .map_err(|error| anyhow!(error.to_string()))
            })();
            if let Err(error) = serving {
                self.registry.release(&item_id);
                return Err(error).context("cannot prepare the served metadata");
            }
        }
        if mode == ShareMode::Seed {
            self.stats.bitmap_saved();
        }
        let progress = Arc::new(SessionProgress::default());
        progress.update(|value| value.state = "starting".to_string());
        let finalizer = match mode {
            ShareMode::Download => {
                if let Err(error) = swarm
                    .store()
                    .mark_incomplete()
                    .context("cannot mark the download as incomplete")
                {
                    self.registry.release(&item_id);
                    return Err(error);
                }
                let finalizer = if provisional {
                    DownloadFinalizer::new_provisional(
                        root.clone(),
                        lock.clone(),
                        prepared.metainfo.clone(),
                    )
                } else {
                    DownloadFinalizer::new(root.clone(), lock.clone(), prepared.metainfo.clone())
                }
                .with_trust(trust);
                Some(finalizer)
            }
            ShareMode::Seed => None,
        };

        let setup = DriverSetup {
            connector,
            listener,
            local_peer_id,
            endpoints,
            mode,
            finalizer,
            tick: self.limits.tick_interval(),
            discovery_refresh: self.limits.discovery_refresh(),
            max_connections: self.limits.max_connections(),
            upload_rate: self.limits.upload_rate_bytes,
            download_rate: self.limits.download_rate_bytes,
            stats: self.stats.clone(),
            progress: progress.clone(),
            reachability: reachability.clone(),
            global_gate: self.global_gate.clone(),
        };
        let guard = RegistryGuard {
            registry: self.registry.clone(),
            item_id: item_id.clone(),
        };
        let task_control = control.clone();
        let task_notify = notify.clone();
        self.stats.session_started();
        let join = tokio::spawn(async move {
            let outcome = driver::run(swarm, setup, task_control, task_notify).await;
            drop(guard);
            outcome
        });
        Ok(SessionHandle {
            item_id,
            mode,
            control,
            notify,
            progress,
            reachability,
            join,
        })
    }

    fn prepare(
        &self,
        root: &Path,
        lock: &crate::archive::Lock,
        mode: ShareMode,
    ) -> Result<Prepared> {
        let mut candidate = lock.clone();
        let stats = MetainfoStats::new();
        let result = prepare_for_sharing(
            root,
            &mut candidate,
            &PrepareOptions {
                opted_in: true,
                ..PrepareOptions::default()
            },
            &stats,
        )
        .context("cannot prepare item metainfo for sharing")?;
        let (key, metainfo) = match result {
            PrepareResult::Ready { key, metainfo, .. } => (*key.as_bytes(), metainfo),
            PrepareResult::NotEligible => bail!("item is not eligible for sharing"),
            PrepareResult::Conflict { .. } => bail!("stored metainfo conflicts with the item"),
        };
        let layout = canonical_layout(&candidate.files)
            .context("cannot build the canonical layout for sharing")?;
        let map = PieceMap::new(layout, &metainfo)
            .context("cannot map pieces for the sharing session")?;
        let item_root = resolve_item_root(root, &lock.target)
            .context("cannot resolve the item target for sharing")?;
        if mode == ShareMode::Seed {
            let mut verified = lock.clone();
            verified.piece_size = Some(metainfo.piece_size);
            verified.pieces = Some(metainfo.pieces.clone());
            verified.piece_protocol = Some(metainfo.protocol.clone());
            verify_item(root, &verified)
                .context("item is not complete and verified for seeding")?;
        } else {
            self.limits.check_disk(root, map.total_bytes())?;
        }
        Ok(Prepared {
            key,
            metainfo,
            map,
            item_root,
        })
    }

    fn build(
        &self,
        lock: &crate::archive::Lock,
        state_dir: &Path,
        prepared: &Prepared,
        config: SessionConfig,
        mode: ShareMode,
    ) -> Result<SwarmSession> {
        if mode == ShareMode::Seed {
            let mut resume = ResumeBitmap::new(
                lock.id.clone(),
                prepared.key,
                prepared.metainfo.piece_size,
                prepared.map.piece_count(),
            )?;
            for index in 0..prepared.map.piece_count() {
                resume.set_present(index)?;
            }
            resume.save(state_dir)?;
        }
        let key = SessionKey::new(lock.id.clone(), prepared.key);
        SwarmSession::new(
            key,
            prepared.item_root.clone(),
            state_dir.to_path_buf(),
            prepared.map.clone(),
            config,
            Instant::now(),
        )
        .context("cannot create the swarm session")
    }
}
