use crate::archive::Lock;
use crate::config::{Config, VolumeConfig};
use crate::discovery::{Endpoint, Source};
use crate::metainfo::{lock_status, normalize_path, MetainfoStats, MetainfoStatus};
use crate::sharing::runtime::{
    CombinedEndpoints, LiveEndpoints, RuntimeLimits, RuntimeStatsSnapshot, SessionHandle,
    SessionOutcome, SessionProgressSnapshot, SessionRequest, ShareMode, SharingRuntime,
    StaticEndpoints,
};
use crate::sharing::session::SessionConfig;
use crate::sharing::state::{ItemMode, SharingState};
use crate::sharing::transport::{
    utp::UtpTransport, Connector, EncryptionMode, Listeners, Protocol, TransportConfig,
};
use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize)]
pub struct ShareStart {
    pub id: String,
    pub mode: String,
    pub started: bool,
    pub error: String,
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
}

#[derive(Debug, Clone, Serialize)]
pub struct SharingStatus {
    pub enabled: bool,
    pub state_path: String,
    pub items: Vec<ShareItemStatus>,
    pub sessions: Vec<ShareSessionStatus>,
    pub stats: RuntimeStatsSnapshot,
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
}

impl SharingManager {
    pub fn new(config: Arc<Config>) -> Result<Arc<Self>> {
        let state_dir = config.state_dir().to_path_buf();
        let state = SharingState::load(&state_dir)?;
        let runtime = SharingRuntime::new(limits_from_config(&config));
        for item in state.enabled_items() {
            runtime.opt_in(item.id);
        }
        Ok(Arc::new(Self {
            config,
            state_dir,
            runtime: Arc::new(runtime),
            state: Mutex::new(state),
            handles: Mutex::new(HashMap::new()),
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
                Arc::new(Self {
                    config,
                    state_dir,
                    runtime: Arc::new(runtime),
                    state: Mutex::new(SharingState::default()),
                    handles: Mutex::new(HashMap::new()),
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
        let items = state
            .items
            .iter()
            .map(|item| ShareItemStatus {
                id: item.id.clone(),
                enabled: item.enabled,
                mode: item.mode.clone(),
                active: handles.contains_key(&item.id),
            })
            .collect();
        SharingStatus {
            enabled: state.enabled,
            state_path: SharingState::path(&self.state_dir).display().to_string(),
            items,
            sessions,
            stats: self.runtime.stats(),
        }
    }

    pub fn enable(&self, id: &str, mode: ItemMode) -> Result<()> {
        let mut state = self.state();
        state.enable(id, mode)?;
        state.save(&self.state_dir)?;
        self.runtime.opt_in(id.trim());
        Ok(())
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
        ids.iter()
            .find(|id| handles.contains_key(id.as_str()))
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
        self.active_item_ids()
            .into_iter()
            .find(|id| self.target_for(id).as_deref() == Some(target))
    }

    pub async fn start(&self, requested: Option<Vec<String>>) -> Result<Vec<ShareStart>> {
        let state = self.state_snapshot();
        if !state.enabled {
            anyhow::bail!("sharing is disabled: run `arcad share enable <id>` first");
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
                });
                continue;
            }
            match self.start_one(&id, &state).await {
                Ok(mode) => results.push(ShareStart {
                    id,
                    mode,
                    started: true,
                    error: String::new(),
                }),
                Err(error) => results.push(ShareStart {
                    id,
                    mode: String::new(),
                    started: false,
                    error: format!("{error:#}"),
                }),
            }
        }
        Ok(results)
    }

    async fn start_one(&self, id: &str, state: &SharingState) -> Result<String> {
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
        let endpoints = self.endpoints()?;
        let session = SessionConfig {
            max_peers: sharing.max_connections,
            upload_slots: sharing.upload_slots,
            ..SessionConfig::default()
        };
        let request = SessionRequest {
            root: volume.root.clone(),
            lock,
            state_dir: self.state_dir.clone(),
            connector,
            listener,
            local_peer_id: local_peer_id(),
            endpoints,
            session,
            read_only: volume.read_only,
        };
        let handle = match mode {
            ShareMode::Download => self.runtime.start_download(request)?,
            ShareMode::Seed => self.runtime.start_seed(request)?,
        };
        let mut handles = self.handles();
        if handles.contains_key(id) {
            let _ = handle.stop();
            anyhow::bail!("a sharing session for {id} is already active");
        }
        handles.insert(id.to_string(), handle);
        Ok(mode_name(mode).to_string())
    }

    fn find_lock(&self, id: &str) -> Option<(VolumeConfig, Lock)> {
        for volume in &self.config.volumes {
            if let Ok(Some(lock)) = Lock::load(&volume.root, id) {
                return Some((volume.clone(), lock));
            }
        }
        None
    }

    fn endpoints(&self) -> Result<Box<dyn crate::sharing::runtime::EndpointSource>> {
        let mut static_peers = Vec::new();
        for peer in &self.config.sharing.peers {
            let addr = peer
                .parse::<SocketAddr>()
                .with_context(|| format!("invalid sharing peer {peer:?}"))?;
            static_peers.push(Endpoint::new(addr, Source::Static));
        }
        let live = LiveEndpoints::from_config(&self.config.sharing)?;
        Ok(Box::new(CombinedEndpoints::new(
            StaticEndpoints::new(static_peers),
            live,
        )))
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
            Err(configured_error) => {
                let tcp_addr = transport
                    .protocol
                    .includes_tcp()
                    .then(|| "127.0.0.1:0".parse().expect("valid loopback address"));
                let utp_addr = transport
                    .protocol
                    .includes_utp()
                    .then(|| "127.0.0.1:0".parse().expect("valid loopback address"));
                Listeners::bind(transport, tcp_addr, utp_addr)
                    .await
                    .map(Some)
                    .with_context(|| {
                        format!(
                            "cannot bind sharing.listen {listen}: {configured_error:#}; \
                             an ephemeral loopback listener was not available either"
                        )
                    })
            }
        }
    }

    pub fn stop(&self, requested: Option<Vec<String>>) -> Result<usize> {
        self.control(requested, |handle| handle.stop())
    }

    pub fn pause(&self, requested: Option<Vec<String>>) -> Result<usize> {
        self.control(requested, |handle| handle.pause())
    }

    pub fn cancel(&self, requested: Option<Vec<String>>) -> Result<usize> {
        self.control(requested, |handle| handle.cancel())
    }

    fn control<F>(&self, requested: Option<Vec<String>>, action: F) -> Result<usize>
    where
        F: Fn(&SessionHandle) -> Result<()>,
    {
        let mut handles = self.handles();
        handles.retain(|_, handle| !handle.is_finished());
        let mut count = 0;
        for (id, handle) in handles.iter() {
            let selected = requested
                .as_ref()
                .map(|ids| ids.iter().any(|wanted| wanted == id))
                .unwrap_or(true);
            if selected {
                action(handle)?;
                count += 1;
            }
        }
        Ok(count)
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

fn limits_from_config(config: &Config) -> RuntimeLimits {
    let sharing = &config.sharing;
    RuntimeLimits {
        max_sessions: sharing.max_sessions,
        max_connections: sharing.max_connections,
        upload_slots: sharing.upload_slots,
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
    use sha2::{Digest, Sha256};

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
            "[[volumes]]\nid = \"main\"\nroot = \"{archive}\"\n[sharing]\nenabled = true\nlisten = \"127.0.0.1:0\"\npeers = []\n\n[sharing.discovery.dns_seed]\nenabled = false\n",
        );
        std::fs::write(&path, body).unwrap();
        Config::load(&path).unwrap()
    }

    #[test]
    fn enable_and_disable_persist_per_item_state_without_starting() {
        let root = temp_dir("state");
        let manager = SharingManager::new(Arc::new(config(&root))).unwrap();
        manager.enable("demo", ItemMode::Seed).unwrap();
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

    #[tokio::test]
    async fn start_without_a_lock_fails_cleanly() {
        let root = temp_dir("no-lock");
        let manager = SharingManager::new(Arc::new(config(&root))).unwrap();
        manager.enable("demo", ItemMode::Auto).unwrap();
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
            target: "01_modelli/demo".to_string(),
            total_bytes: 3,
            files: vec![FileEntry {
                path: "a.txt".to_string(),
                size: 3,
                sha256: format!("{:x}", Sha256::digest(b"abc")),
            }],
            selection: None,
            piece_size: Some(262_144),
            pieces: Some(vec!["a9993e364706816aba3e25717850c26c9cd0d89d".to_string()]),
            piece_protocol: Some("v1".to_string()),
        };
        assert!(!files_present(&volume, &lock));
        std::fs::create_dir_all(root.join("01_modelli/demo")).unwrap();
        std::fs::write(root.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        assert!(files_present(&volume, &lock));
        std::fs::write(root.join("01_modelli/demo/a.txt"), b"abcd").unwrap();
        assert!(!files_present(&volume, &lock));
        let _ = std::fs::remove_dir_all(&root);
    }
}
