use super::global::{GlobalConnectionGate, GlobalConnectionPermit};
use super::stats::{EndpointDetail, PeerDetail, RuntimeStats, SessionProgress};
use super::{
    EndpointSource, SessionOutcome, ShareMode, CONTROL_CANCEL, CONTROL_PAUSE, CONTROL_STOP,
};
use crate::archive::Lock;
use crate::discovery::Source;
use crate::metainfo::{self, Metainfo};
use crate::sharing::piece::PeerId;
use crate::sharing::reachability::ReachabilityHandle;
use crate::sharing::session::{
    PeerConnection, PeerState, PexOutcome, ReceiveOutcome, SessionError, SwarmSession,
};
use crate::sharing::transport::connection::Connection;
use crate::sharing::transport::wire::Message;
use crate::sharing::transport::{Connector, Listeners, TransportConfig};
use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex, Notify};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

const FINALIZE_BUFFER: usize = 64 * 1024;

pub(crate) struct DownloadFinalizer {
    root: PathBuf,
    lock: Lock,
    metainfo: Metainfo,
    provisional: bool,
    trust: Option<crate::trust::TrustContext>,
}

impl DownloadFinalizer {
    pub(crate) fn new(root: PathBuf, lock: Lock, metainfo: Metainfo) -> Self {
        Self {
            root,
            lock,
            metainfo,
            provisional: false,
            trust: None,
        }
    }

    pub(crate) fn new_provisional(root: PathBuf, lock: Lock, metainfo: Metainfo) -> Self {
        Self {
            root,
            lock,
            metainfo,
            provisional: true,
            trust: None,
        }
    }

    pub(crate) fn with_trust(mut self, trust: Option<crate::trust::TrustContext>) -> Self {
        self.trust = trust;
        self
    }

    fn completed_lock(&self) -> Result<Lock> {
        let mut lock = self.lock.clone();
        if self.provisional {
            let item_root = crate::sharing::piece::resolve_item_root(&self.root, &lock.target)?;
            for file in &mut lock.files {
                if file.sha256.trim().is_empty() {
                    let relative =
                        crate::metainfo::normalize_path(&file.path).with_context(|| {
                            format!("unsafe path in completion lock: {}", file.path)
                        })?;
                    let path = item_root.join(&relative);
                    file.sha256 = hash_file(&path)
                        .with_context(|| format!("cannot compute SHA-256 for {relative}"))?;
                }
            }
        }
        lock.piece_size = Some(self.metainfo.piece_size);
        lock.pieces = Some(self.metainfo.pieces.clone());
        lock.piece_protocol = Some(self.metainfo.protocol.clone());
        if lock.info_dict.is_none() {
            // Persist the exact bytes used to derive the swarm key so that a
            // later re-seed announces the same infohash.
            lock.info_dict = Some(hex::encode(metainfo::info_dict_bytes(&lock)?));
        }
        Ok(lock)
    }

    fn write_lock(&self, lock: &Lock) -> Result<()> {
        lock.write_lock_only(&self.root)
    }
}

fn hash_file(path: &Path) -> Result<String> {
    let mut handle = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; FINALIZE_BUFFER];
    loop {
        let read = handle.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub(crate) struct DriverSetup {
    pub connector: Connector,
    pub listener: Option<Listeners>,
    pub local_peer_id: [u8; 20],
    pub endpoints: Box<dyn EndpointSource>,
    pub mode: ShareMode,
    pub finalizer: Option<DownloadFinalizer>,
    pub tick: Duration,
    pub discovery_refresh: Duration,
    pub max_connections: usize,
    pub upload_rate: Option<u64>,
    pub download_rate: Option<u64>,
    pub stats: Arc<RuntimeStats>,
    pub progress: Arc<SessionProgress>,
    pub reachability: Option<Arc<ReachabilityHandle>>,
    pub global_gate: Arc<GlobalConnectionGate>,
}

enum PeerEvent {
    Message { peer: PeerId, message: Message },
    Closed { peer: PeerId },
}

struct PeerTask {
    tx: mpsc::Sender<Message>,
    handle: JoinHandle<()>,
    _global_permit: GlobalConnectionPermit,
}

impl Drop for PeerTask {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

struct RateLimiter {
    rate: u64,
    state: Mutex<RateState>,
}

struct RateState {
    started: tokio::time::Instant,
    used: u64,
}

impl RateLimiter {
    fn new(rate: u64) -> Self {
        Self {
            rate,
            state: Mutex::new(RateState {
                started: tokio::time::Instant::now(),
                used: 0,
            }),
        }
    }

    async fn acquire(&self, bytes: usize) {
        if self.rate == 0 {
            return;
        }
        let bytes = bytes as u64;
        let effective = self.rate.max(bytes);
        loop {
            let wait = {
                let mut state = self.state.lock().await;
                let now = tokio::time::Instant::now();
                if now.saturating_duration_since(state.started) >= Duration::from_secs(1) {
                    state.started = now;
                    state.used = 0;
                }
                if state.used.saturating_add(bytes) <= effective {
                    state.used = state.used.saturating_add(bytes);
                    None
                } else {
                    Some(Duration::from_secs(1) - now.saturating_duration_since(state.started))
                }
            };
            match wait {
                Some(delay) => tokio::time::sleep(delay).await,
                None => return,
            }
        }
    }
}

struct DownloadGate {
    rate: Option<u64>,
    last: Instant,
    credit: f64,
}

impl DownloadGate {
    fn new(rate: Option<u64>) -> Self {
        let credit = rate.map(|value| value as f64).unwrap_or(0.0);
        Self {
            rate: rate.filter(|value| *value > 0),
            last: Instant::now(),
            credit,
        }
    }

    /// Replenishes the byte credit and, when enough is available, consumes the
    /// block. Pacing is per block instead of per request batch so a large
    /// scheduler batch cannot produce a burst above the configured rate.
    fn allow(&mut self, bytes: u64, now: Instant) -> bool {
        let Some(rate) = self.rate else {
            return true;
        };
        let elapsed = now.saturating_duration_since(self.last);
        self.last = now;
        self.credit = (self.credit + rate as f64 * elapsed.as_secs_f64()).min(rate as f64);
        let need = bytes.max(1) as f64;
        if self.credit + 1e-6 >= need {
            self.credit -= need;
            true
        } else {
            false
        }
    }
}

struct RateSample {
    at: Instant,
    down: u64,
    up: u64,
}

pub(crate) async fn run(
    mut session: SwarmSession,
    setup: DriverSetup,
    control: Arc<AtomicU8>,
    notify: Arc<Notify>,
) -> SessionOutcome {
    if let Err(error) = session.start() {
        return SessionOutcome::Failed {
            reason: error.to_string(),
        };
    }

    let DriverSetup {
        connector,
        listener,
        local_peer_id,
        endpoints,
        mode,
        finalizer,
        tick,
        discovery_refresh,
        max_connections,
        upload_rate,
        download_rate,
        stats,
        progress,
        reachability,
        global_gate,
    } = setup;

    if let Some(reachability) = &reachability {
        reachability.start();
    }

    let upload_limiter = upload_rate
        .filter(|rate| *rate > 0)
        .map(|rate| Arc::new(RateLimiter::new(rate)));
    let mut download_gate = DownloadGate::new(download_rate);
    let mut pending: std::collections::VecDeque<(PeerId, Message)> =
        std::collections::VecDeque::new();
    let mut peers: HashMap<PeerId, PeerTask> = HashMap::new();
    let (event_tx, mut event_rx) = mpsc::channel(256);
    let (accept_tx, mut accept_rx) = mpsc::channel(16);
    let accept_handle = match listener {
        Some(listener) => {
            let transport = connector.config().clone();
            let swarm_key = *session.key().swarm_key();
            Some(tokio::spawn(accept_loop(
                listener,
                swarm_key,
                local_peer_id,
                transport,
                global_gate.clone(),
                accept_tx,
            )))
        }
        None => {
            drop(accept_tx);
            None
        }
    };
    let accept_enabled = accept_handle.is_some();

    // Discovery lookups run in their own task so a slow DNS/DHT lookup cannot
    // stall control commands, ticks or peer I/O in the owner loop.
    let swarm_key = *session.key().swarm_key();
    let (endpoint_tx, mut endpoint_rx) = mpsc::channel(4);
    let discovery_handle = tokio::spawn(discovery_loop(
        endpoints,
        swarm_key,
        discovery_refresh,
        endpoint_tx,
    ));

    let mut interval = tokio::time::interval(tick);
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    update_progress(&session, &progress, "running");
    let outcome;

    loop {
        if let Some(requested) = control_outcome(&control) {
            outcome = requested;
            break;
        }
        if mode == ShareMode::Download && session.is_complete() {
            outcome = match finish_download(&session, finalizer.as_ref(), &stats) {
                Ok(()) => SessionOutcome::Completed {
                    pieces: session.map().piece_count(),
                    bytes: session.map().total_bytes(),
                    lock_written: true,
                },
                Err(error) => SessionOutcome::Failed {
                    reason: format!("{error:#}"),
                },
            };
            break;
        }

        let now = Instant::now();
        if !connect_pending(
            &mut session,
            &connector,
            local_peer_id,
            max_connections,
            &mut peers,
            &event_tx,
            upload_limiter.clone(),
            now,
            &stats,
            &control,
            &notify,
            &global_gate,
        )
        .await
        {
            // A control command arrived while connecting; the top of the loop
            // turns it into the right outcome without waiting for timeouts.
            continue;
        }
        flush_pending(
            &mut session,
            &mut peers,
            &mut download_gate,
            &mut pending,
            now,
        );

        tokio::select! {
            _ = notify.notified() => {
                if let Some(requested) = control_outcome(&control) {
                    outcome = requested;
                    break;
                }
            }
            _ = interval.tick() => {
                handle_tick(
                    &mut session,
                    &mut peers,
                    &mut download_gate,
                    &mut pending,
                    Instant::now(),
                    &stats,
                );
                update_progress(&session, &progress, "running");
            }
            maybe = event_rx.recv() => {
                match maybe {
                    Some(event) => {
                        let result = handle_event(
                            &mut session,
                            &mut peers,
                            &mut download_gate,
                            &mut pending,
                            event,
                            Instant::now(),
                            &stats,
                        );
                        if let Err(error) = result {
                            outcome = SessionOutcome::Failed {
                                reason: format!("{error:#}"),
                            };
                            break;
                        }
                        update_progress(&session, &progress, "running");
                    }
                    None => {
                        outcome = SessionOutcome::Stopped;
                        break;
                    }
                }
            }
            Some(found) = endpoint_rx.recv() => {
                session.add_endpoints(Instant::now(), &found);
                update_progress(&session, &progress, "running");
            }
            accepted = accept_rx.recv(), if accept_enabled => {
                if let Some((connection, addr, global_permit)) = accepted {
                    adopt_inbound(
                        &mut session,
                        connection,
                        addr,
                        max_connections,
                        &mut peers,
                        &event_tx,
                        upload_limiter.clone(),
                        Instant::now(),
                        &stats,
                        global_permit,
                    )
                    .await;
                    update_progress(&session, &progress, "running");
                }
            }
        }
    }

    record_outcome(&stats, &outcome);
    update_progress(&session, &progress, outcome_state(&outcome));
    peers.clear();
    if let Some(handle) = accept_handle {
        handle.abort();
        // Wait for the task to be dropped so the listening sockets are
        // released before the session is reported as stopped. Without this a
        // following session can fail to bind the same sharing.listen port.
        let _ = handle.await;
    }
    discovery_handle.abort();
    let _ = discovery_handle.await;
    let _ = session.stop(Instant::now());
    if let Some(reachability) = &reachability {
        reachability.stop().await;
    }
    outcome
}

async fn discovery_loop(
    endpoints: Box<dyn EndpointSource>,
    swarm_key: [u8; 20],
    refresh: Duration,
    tx: mpsc::Sender<Vec<crate::discovery::Endpoint>>,
) {
    loop {
        let lookup = tokio::time::timeout(
            refresh.max(Duration::from_secs(1)),
            endpoints.endpoints(&swarm_key),
        )
        .await;
        if let Ok(Ok(found)) = lookup {
            if tx.try_send(found).is_err() {
                // The owner loop is busy; drop this refresh rather than block.
            }
        }
        tokio::time::sleep(refresh.max(Duration::from_millis(100))).await;
    }
}

fn outcome_state(outcome: &SessionOutcome) -> &'static str {
    match outcome {
        SessionOutcome::Completed { .. } => "complete",
        SessionOutcome::Paused => "paused",
        SessionOutcome::Cancelled => "cancelled",
        SessionOutcome::Stopped => "stopped",
        SessionOutcome::Failed { .. } => "failed",
    }
}

fn record_outcome(stats: &RuntimeStats, outcome: &SessionOutcome) {
    stats.session_stopped();
    match outcome {
        SessionOutcome::Completed { .. } => stats.outcome_completed(),
        SessionOutcome::Paused => stats.outcome_paused(),
        SessionOutcome::Cancelled => stats.outcome_cancelled(),
        SessionOutcome::Stopped => stats.outcome_stopped(),
        SessionOutcome::Failed { .. } => stats.outcome_failed(),
    }
}

fn update_progress(session: &SwarmSession, progress: &SessionProgress, state: &str) {
    const DETAIL_LIMIT: usize = 32;
    let present = session.store().present().count();
    let failed = session.store().stats().pieces_rejected;
    let total = session.map().piece_count();
    let (mut connecting, mut connected, mut choked, mut interested, mut requesting, mut banned) =
        (0, 0, 0, 0, 0, 0);
    let mut peer_details = Vec::new();
    for record in session.peers().peers() {
        match record.state {
            PeerState::Connecting => connecting += 1,
            PeerState::Connected => connected += 1,
            PeerState::Choked => choked += 1,
            PeerState::Interested => interested += 1,
            PeerState::Requesting => requesting += 1,
            PeerState::Banned => banned += 1,
            PeerState::Closed => {}
        }
        if peer_details.len() < DETAIL_LIMIT {
            peer_details.push(PeerDetail {
                addr: record.addr.to_string(),
                state: peer_state_name(record.state).to_string(),
                quality: record.quality,
                blocks_verified: record.blocks_verified,
                timeouts: record.timeouts,
                am_choking: record.am_choking,
                peer_choking: record.peer_choking,
            });
        }
    }
    let endpoint_details: Vec<EndpointDetail> = session
        .discovery()
        .endpoints()
        .into_iter()
        .take(DETAIL_LIMIT)
        .map(|endpoint| EndpointDetail {
            addr: endpoint.addr.to_string(),
            source: source_name(endpoint.source).to_string(),
        })
        .collect();
    let endpoints = session.discovery().len() as u64;
    progress.update(|value| {
        value.state = state.to_string();
        value.pieces_present = present;
        value.pieces_missing = total.saturating_sub(present);
        value.pieces_failed = failed;
        value.peers_connecting = connecting;
        value.peers_connected = connected;
        value.peers_choked = choked;
        value.peers_interested = interested;
        value.peers_requesting = requesting;
        value.peers_banned = banned;
        value.endpoints = endpoints;
        value.peer_details = peer_details;
        value.endpoint_details = endpoint_details;
    });
}

fn peer_state_name(state: PeerState) -> &'static str {
    match state {
        PeerState::Connecting => "connecting",
        PeerState::Connected => "connected",
        PeerState::Choked => "choked",
        PeerState::Interested => "interested",
        PeerState::Requesting => "requesting",
        PeerState::Banned => "banned",
        PeerState::Closed => "closed",
    }
}

fn source_name(source: Source) -> &'static str {
    match source {
        Source::DnsSeed => "dns_seed",
        Source::Dht => "dht",
        Source::Pex => "pex",
        Source::Static => "static",
    }
}

fn control_outcome(control: &AtomicU8) -> Option<SessionOutcome> {
    match control.load(Ordering::SeqCst) {
        CONTROL_PAUSE => Some(SessionOutcome::Paused),
        CONTROL_CANCEL => Some(SessionOutcome::Cancelled),
        CONTROL_STOP => Some(SessionOutcome::Stopped),
        _ => None,
    }
}

fn finish_download(
    session: &SwarmSession,
    finalizer: Option<&DownloadFinalizer>,
    stats: &RuntimeStats,
) -> Result<()> {
    let finalizer = finalizer.ok_or_else(|| anyhow!("download session has no finalizer"))?;
    let lock = match finalizer.completed_lock() {
        Ok(lock) => lock,
        Err(error) => {
            stats.disk_error();
            return Err(error).context("cannot finalize the downloaded files");
        }
    };
    if let Err(error) = metainfo::verify_files(&finalizer.root, &lock)
        .context("downloaded files failed verification")
    {
        stats.piece_failed();
        return Err(error);
    }
    if let Some(trust) = &finalizer.trust {
        if let Err(error) = crate::trust::enforce::enforce_lock_with_policy(
            &trust.policy,
            &trust.state_dir,
            &finalizer.root,
            None,
            trust.volume_read_only,
            &lock,
            None,
            crate::trust::policy::TrustScope::Import,
            false,
        ) {
            stats.piece_failed();
            return Err(error).context("completed download failed trust policy");
        }
    }
    if let Err(error) = session
        .store()
        .clear_incomplete()
        .context("cannot clear the partial marker")
    {
        stats.disk_error();
        return Err(error);
    }
    if let Err(error) = finalizer.write_lock(&lock) {
        let _ = session.store().mark_incomplete();
        stats.lock_failed();
        return Err(error).context("cannot write the completion lock");
    }
    stats.lock_written();
    Ok(())
}

async fn accept_loop(
    listeners: Listeners,
    swarm_key: [u8; 20],
    local_peer_id: [u8; 20],
    transport: TransportConfig,
    global_gate: Arc<GlobalConnectionGate>,
    tx: mpsc::Sender<(Connection, SocketAddr, GlobalConnectionPermit)>,
) {
    loop {
        match listeners
            .accept(&[swarm_key], local_peer_id, &transport)
            .await
        {
            Ok((mut connection, addr)) => {
                let permit = match global_gate.try_acquire(Instant::now()) {
                    Ok(permit) => permit,
                    Err(_) => {
                        connection.close().await;
                        continue;
                    }
                };
                if tx.send((connection, addr, permit)).await.is_err() {
                    break;
                }
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(25)).await,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn connect_pending(
    session: &mut SwarmSession,
    connector: &Connector,
    local_peer_id: [u8; 20],
    max_connections: usize,
    peers: &mut HashMap<PeerId, PeerTask>,
    event_tx: &mpsc::Sender<PeerEvent>,
    upload_limiter: Option<Arc<RateLimiter>>,
    now: Instant,
    stats: &Arc<RuntimeStats>,
    control: &AtomicU8,
    notify: &Notify,
    global_gate: &Arc<GlobalConnectionGate>,
) -> bool {
    let capacity = session.config().max_peers.min(max_connections.max(1));
    if peers.len() >= capacity {
        return true;
    }
    let connected: HashSet<SocketAddr> = session.peers().peers().map(|peer| peer.addr).collect();
    let ready = session.discovery().ready(now);
    for endpoint in ready {
        if peers.len() >= capacity {
            break;
        }
        if connected.contains(&endpoint.addr) {
            continue;
        }
        let global_permit = match global_gate.try_acquire(Instant::now()) {
            Ok(permit) => permit,
            Err(_) => break,
        };
        let result = {
            let attempt = session.connect_peer(connector, endpoint.addr, local_peer_id, now);
            tokio::pin!(attempt);
            tokio::select! {
                result = &mut attempt => result,
                _ = notify.notified() => {
                    // Cancelling the connect future closes the socket; the
                    // session only records an attempt, so no state is lost.
                    if control_outcome(control).is_some() {
                        return false;
                    }
                    continue;
                }
            }
        };
        match result {
            Ok(connection) => {
                spawn_peer(
                    session,
                    connection,
                    peers,
                    event_tx,
                    upload_limiter.clone(),
                    stats,
                    global_permit,
                );
            }
            Err(_) => {
                drop(global_permit);
                stats.connect_failed();
                continue;
            }
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
async fn adopt_inbound(
    session: &mut SwarmSession,
    mut connection: Connection,
    addr: SocketAddr,
    max_connections: usize,
    peers: &mut HashMap<PeerId, PeerTask>,
    event_tx: &mpsc::Sender<PeerEvent>,
    upload_limiter: Option<Arc<RateLimiter>>,
    now: Instant,
    stats: &Arc<RuntimeStats>,
    global_permit: GlobalConnectionPermit,
) {
    let capacity = session.config().max_peers.min(max_connections.max(1));
    if peers.len() >= capacity {
        connection.close().await;
        return;
    }
    let peer_key = connection.peer_id();
    let supports_extensions = connection.supports_extensions();
    match session.add_peer(now, addr, peer_key, supports_extensions) {
        Ok(peer) => {
            let connection = PeerConnection::from_connection(peer, addr, connection);
            spawn_peer(
                session,
                connection,
                peers,
                event_tx,
                upload_limiter,
                stats,
                global_permit,
            );
        }
        Err(_) => connection.close().await,
    }
}

fn spawn_peer(
    session: &mut SwarmSession,
    connection: PeerConnection,
    peers: &mut HashMap<PeerId, PeerTask>,
    event_tx: &mpsc::Sender<PeerEvent>,
    upload_limiter: Option<Arc<RateLimiter>>,
    stats: &Arc<RuntimeStats>,
    global_permit: GlobalConnectionPermit,
) {
    let peer = connection.peer();
    let (tx, rx) = mpsc::channel(64);
    let events = event_tx.clone();
    let peer_stats = stats.clone();
    stats.peer_connected();
    let handle = tokio::spawn(peer_loop(
        connection,
        events,
        rx,
        upload_limiter,
        peer_stats,
    ));
    peers.insert(
        peer,
        PeerTask {
            tx: tx.clone(),
            handle,
            _global_permit: global_permit,
        },
    );
    let messages = session.initial_messages(peer).unwrap_or_default();
    for message in messages {
        if tx.try_send(message).is_err() {
            drop_peer(session, peers, peer, stats);
            break;
        }
    }
}

async fn peer_loop(
    mut connection: PeerConnection,
    events: mpsc::Sender<PeerEvent>,
    mut incoming: mpsc::Receiver<Message>,
    upload_limiter: Option<Arc<RateLimiter>>,
    stats: Arc<RuntimeStats>,
) {
    let peer = connection.peer();
    loop {
        tokio::select! {
            maybe = incoming.recv() => {
                match maybe {
                    Some(message) => {
                        let uploaded = match &message {
                            Message::Piece { block, .. } => Some(block.len() as u64),
                            _ => None,
                        };
                        if let (Some(limiter), Some(bytes)) = (upload_limiter.as_ref(), uploaded) {
                            limiter.acquire(bytes as usize).await;
                        }
                        if connection.send(&message).await.is_err() {
                            let _ = events.send(PeerEvent::Closed { peer }).await;
                            break;
                        }
                        if let Some(bytes) = uploaded {
                            stats.block_uploaded(bytes);
                        }
                    }
                    None => break,
                }
            }
            received = connection.recv() => {
                match received {
                    Ok(message) => {
                        if events.send(PeerEvent::Message { peer, message }).await.is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        stats.receive_error();
                        let text = error.to_string();
                        if text.contains("message") || text.contains("size") || text.contains("payload") {
                            stats.malformed_message();
                        }
                        let _ = events.send(PeerEvent::Closed { peer }).await;
                        break;
                    }
                }
            }
        }
    }
    connection.close().await;
}

fn handle_event(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    gate: &mut DownloadGate,
    pending: &mut std::collections::VecDeque<(PeerId, Message)>,
    event: PeerEvent,
    now: Instant,
    stats: &RuntimeStats,
) -> Result<()> {
    match event {
        PeerEvent::Message { peer, message } => {
            handle_message(session, peers, peer, message, gate, pending, now, stats)
        }
        PeerEvent::Closed { peer } => {
            if peers.remove(&peer).is_some() {
                session.on_peer_disconnected(peer);
                stats.peer_disconnected();
            }
            Ok(())
        }
    }
}

fn drop_peer(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    peer: PeerId,
    stats: &RuntimeStats,
) {
    if peers.remove(&peer).is_some() {
        stats.peer_disconnected();
    }
    session.on_peer_disconnected(peer);
}

fn handle_session_error(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    peer: PeerId,
    error: SessionError,
    stats: &RuntimeStats,
) -> Result<()> {
    let peer_fault = match &error {
        SessionError::UnknownPeer
        | SessionError::PeerBanned
        | SessionError::InvalidBitfield { .. }
        | SessionError::InvalidExtension(_) => true,
        SessionError::Piece(error) => error.is_peer_fault(),
        _ => false,
    };
    if peer_fault {
        stats.malformed_message();
        drop_peer(session, peers, peer, stats);
        Ok(())
    } else {
        Err(anyhow!(error.to_string()))
    }
}

macro_rules! peer_call {
    ($session:ident, $peers:ident, $peer:ident, $stats:ident, $expr:expr) => {
        match $expr {
            Ok(value) => value,
            Err(error) => {
                return handle_session_error($session, $peers, $peer, error, $stats);
            }
        }
    };
}

#[allow(clippy::too_many_arguments)]
fn handle_message(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    peer: PeerId,
    message: Message,
    gate: &mut DownloadGate,
    pending: &mut std::collections::VecDeque<(PeerId, Message)>,
    now: Instant,
    stats: &RuntimeStats,
) -> Result<()> {
    let mut outgoing = Vec::new();
    match message {
        Message::Bitfield { bits } => {
            outgoing.extend(peer_call!(
                session,
                peers,
                peer,
                stats,
                session.on_bitfield(peer, &bits, now)
            ));
        }
        Message::Have { piece } => {
            outgoing.extend(peer_call!(
                session,
                peers,
                peer,
                stats,
                session.on_have(peer, piece, now)
            ));
        }
        Message::Choke => {
            peer_call!(session, peers, peer, stats, session.on_choke(peer));
        }
        Message::Unchoke => {
            peer_call!(session, peers, peer, stats, session.on_unchoke(peer));
        }
        Message::Interested => {
            peer_call!(session, peers, peer, stats, session.on_interested(peer));
        }
        Message::NotInterested => {
            peer_call!(session, peers, peer, stats, session.on_not_interested(peer));
        }
        Message::Request {
            index,
            begin,
            length,
        } => {
            if let Some(response) = peer_call!(
                session,
                peers,
                peer,
                stats,
                session.on_request(peer, index, begin, length)
            ) {
                outgoing.push(response);
            }
        }
        Message::Piece {
            index,
            begin,
            block,
        } => match session.on_piece(peer, index, begin, &block, now) {
            ReceiveOutcome::Verified { cancels, .. } => {
                stats.block_received(block.len() as u64);
                stats.piece_verified();
                stats.cancelled(cancels.len() as u64);
                for cancel in cancels {
                    cancel_pending_request(
                        pending,
                        cancel.peer,
                        cancel.request.index,
                        cancel.request.begin,
                    );
                    let _ = send_message(
                        peers,
                        cancel.peer,
                        Message::Cancel {
                            index: cancel.request.index,
                            begin: cancel.request.begin,
                            length: cancel.request.length,
                        },
                    );
                }
            }
            ReceiveOutcome::Mismatch { cancels, .. } => {
                stats.block_received(block.len() as u64);
                stats.piece_failed();
                stats.cancelled(cancels.len() as u64);
                for cancel in cancels {
                    cancel_pending_request(
                        pending,
                        cancel.peer,
                        cancel.request.index,
                        cancel.request.begin,
                    );
                    let _ = send_message(
                        peers,
                        cancel.peer,
                        Message::Cancel {
                            index: cancel.request.index,
                            begin: cancel.request.begin,
                            length: cancel.request.length,
                        },
                    );
                }
            }
            ReceiveOutcome::Rejected { reason } => {
                stats.disk_error();
                return Err(anyhow!("local piece store rejected a block: {reason}"));
            }
            ReceiveOutcome::PeerFault { reason } => {
                stats.malformed_message();
                drop_peer(session, peers, peer, stats);
                debug_assert!(!reason.is_empty());
                return Ok(());
            }
            ReceiveOutcome::Incomplete { .. } => {
                stats.block_received(block.len() as u64);
            }
            ReceiveOutcome::Unsolicited => {}
        },
        Message::Extended {
            extended_id,
            payload,
        } => match session.on_extended(peer, extended_id, &payload, now) {
            Ok(PexOutcome::Metadata {
                response: Some(response),
            }) => outgoing.push(response),
            Ok(_) => {}
            Err(error) => return handle_session_error(session, peers, peer, error, stats),
        },
        Message::Cancel { .. } | Message::KeepAlive => {}
    }

    if !outgoing.is_empty() {
        for message in outgoing {
            let _ = send_message(peers, peer, message);
        }
    }
    dispatch_requests(session, peers, gate, pending, now);
    Ok(())
}

fn handle_tick(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    gate: &mut DownloadGate,
    pending: &mut std::collections::VecDeque<(PeerId, Message)>,
    now: Instant,
    stats: &RuntimeStats,
) {
    let tick = session.tick(now);
    stats.timeout(tick.timed_out.len() as u64);
    for change in tick.slot_changes {
        let message = if change.unchoked {
            Message::Unchoke
        } else {
            Message::Choke
        };
        let _ = send_message(peers, change.peer, message);
    }
    for peer in tick.banned {
        drop_peer(session, peers, peer, stats);
    }
    if let Ok(Some(message)) = session.pex_message(now) {
        let extension_peers: Vec<PeerId> = session
            .peers()
            .peers()
            .filter(|record| record.supports_extensions)
            .map(|record| record.id)
            .collect();
        for peer in extension_peers {
            let _ = send_message(peers, peer, message.clone());
        }
    }
    dispatch_requests(session, peers, gate, pending, now);
}

fn dispatch_requests(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    gate: &mut DownloadGate,
    pending: &mut std::collections::VecDeque<(PeerId, Message)>,
    now: Instant,
) {
    // Keep the unsent queue bounded. Requests are already tracked by the
    // scheduler as in flight; pacing only delays when they hit the wire.
    if pending.len() < 256 {
        if let Ok(requests) = session.next_wire_requests(now) {
            pending.extend(requests);
        }
    }
    flush_pending(session, peers, gate, pending, now);
}

fn flush_pending(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    gate: &mut DownloadGate,
    pending: &mut std::collections::VecDeque<(PeerId, Message)>,
    now: Instant,
) {
    while let Some((_peer, message)) = pending.front() {
        let bytes = match message {
            Message::Request { length, .. } => *length as u64,
            _ => 0,
        };
        if !gate.allow(bytes, now) {
            break;
        }
        let Some((peer, message)) = pending.pop_front() else {
            break;
        };
        if !send_message(peers, peer, message) && peers.remove(&peer).is_some() {
            session.on_peer_disconnected(peer);
        }
    }
}

fn cancel_pending_request(
    pending: &mut std::collections::VecDeque<(PeerId, Message)>,
    peer: PeerId,
    index: u32,
    begin: u32,
) {
    // A request may have been scheduled (and tracked) before the gate let it
    // reach the wire. Drop it from the queue so a Cancel is not followed by
    // the original Request.
    pending.retain(|(queued_peer, message)| {
        !matches!(
            message,
            Message::Request {
                index: queued_index,
                begin: queued_begin,
                ..
            } if *queued_peer == peer && *queued_index == index && *queued_begin == begin
        )
    });
}

fn send_message(peers: &HashMap<PeerId, PeerTask>, peer: PeerId, message: Message) -> bool {
    match peers.get(&peer) {
        Some(task) => task.tx.try_send(message).is_ok(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn cancel_pending_request_removes_only_the_matching_request() {
        let mut pending = VecDeque::from([
            (
                1,
                Message::Request {
                    index: 0,
                    begin: 0,
                    length: 4,
                },
            ),
            (
                1,
                Message::Request {
                    index: 0,
                    begin: 4,
                    length: 4,
                },
            ),
            (
                2,
                Message::Request {
                    index: 0,
                    begin: 0,
                    length: 4,
                },
            ),
        ]);

        cancel_pending_request(&mut pending, 1, 0, 0);

        assert_eq!(pending.len(), 2);
        assert!(pending.contains(&(
            1,
            Message::Request {
                index: 0,
                begin: 4,
                length: 4,
            }
        )));
        assert!(pending.contains(&(
            2,
            Message::Request {
                index: 0,
                begin: 0,
                length: 4,
            }
        )));
    }
}
