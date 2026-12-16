use super::{
    EndpointSource, SessionOutcome, ShareMode, CONTROL_CANCEL, CONTROL_PAUSE, CONTROL_STOP,
};
use crate::archive::Lock;
use crate::metainfo::{self, Metainfo};
use crate::sharing::piece::PeerId;
use crate::sharing::session::{PeerConnection, ReceiveOutcome, SwarmSession};
use crate::sharing::transport::connection::Connection;
use crate::sharing::transport::wire::Message;
use crate::sharing::transport::{Connector, Listeners, TransportConfig};
use anyhow::{anyhow, Context, Result};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex, Notify};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

pub(crate) struct DownloadFinalizer {
    root: PathBuf,
    lock: Lock,
    metainfo: Metainfo,
}

impl DownloadFinalizer {
    pub(crate) fn new(root: PathBuf, lock: Lock, metainfo: Metainfo) -> Self {
        Self {
            root,
            lock,
            metainfo,
        }
    }

    fn write_lock(&self) -> Result<()> {
        let mut lock = self.lock.clone();
        lock.piece_size = Some(self.metainfo.piece_size);
        lock.pieces = Some(self.metainfo.pieces.clone());
        lock.piece_protocol = Some(self.metainfo.protocol.clone());
        lock.write_lock_only(&self.root)
    }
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
}

enum PeerEvent {
    Message { peer: PeerId, message: Message },
    Closed { peer: PeerId },
}

struct PeerTask {
    tx: mpsc::Sender<Message>,
    handle: JoinHandle<()>,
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

    fn ready(&mut self, now: Instant) -> bool {
        let Some(rate) = self.rate else {
            return true;
        };
        let elapsed = now.saturating_duration_since(self.last);
        self.last = now;
        self.credit = (self.credit + rate as f64 * elapsed.as_secs_f64()).min(rate as f64);
        self.credit >= 1.0
    }

    fn consume(&mut self, bytes: u64) {
        if self.rate.is_some() {
            self.credit -= bytes as f64;
        }
    }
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
    } = setup;

    let upload_limiter = upload_rate
        .filter(|rate| *rate > 0)
        .map(|rate| Arc::new(RateLimiter::new(rate)));
    let mut download_gate = DownloadGate::new(download_rate);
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
                accept_tx,
            )))
        }
        None => {
            drop(accept_tx);
            None
        }
    };
    let accept_enabled = accept_handle.is_some();

    let mut interval = tokio::time::interval(tick);
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut last_discovery: Option<Instant> = None;
    let outcome;

    loop {
        if let Some(requested) = control_outcome(&control) {
            outcome = requested;
            break;
        }
        if mode == ShareMode::Download && session.is_complete() {
            outcome = match finish_download(&session, finalizer.as_ref()) {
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
        let refresh_due = last_discovery
            .map(|last| now.saturating_duration_since(last) >= discovery_refresh)
            .unwrap_or(true);
        if refresh_due {
            last_discovery = Some(now);
            if let Ok(endpoints) = endpoints.endpoints(session.key().swarm_key()).await {
                session.add_endpoints(now, &endpoints);
            }
        }

        connect_pending(
            &mut session,
            &connector,
            local_peer_id,
            max_connections,
            &mut peers,
            &event_tx,
            upload_limiter.clone(),
            now,
        )
        .await;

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
                    Instant::now(),
                )
                .await;
            }
            maybe = event_rx.recv() => {
                match maybe {
                    Some(event) => {
                        let result = handle_event(
                            &mut session,
                            &mut peers,
                            &mut download_gate,
                            event,
                            Instant::now(),
                        )
                        .await;
                        if let Err(error) = result {
                            outcome = SessionOutcome::Failed {
                                reason: format!("{error:#}"),
                            };
                            break;
                        }
                    }
                    None => {
                        outcome = SessionOutcome::Stopped;
                        break;
                    }
                }
            }
            accepted = accept_rx.recv(), if accept_enabled => {
                if let Some((connection, addr)) = accepted {
                    adopt_inbound(
                        &mut session,
                        connection,
                        addr,
                        max_connections,
                        &mut peers,
                        &event_tx,
                        upload_limiter.clone(),
                        Instant::now(),
                    )
                    .await;
                }
            }
        }
    }

    peers.clear();
    if let Some(handle) = accept_handle {
        handle.abort();
    }
    let _ = session.stop(Instant::now());
    outcome
}

fn control_outcome(control: &AtomicU8) -> Option<SessionOutcome> {
    match control.load(Ordering::SeqCst) {
        CONTROL_PAUSE => Some(SessionOutcome::Paused),
        CONTROL_CANCEL => Some(SessionOutcome::Cancelled),
        CONTROL_STOP => Some(SessionOutcome::Stopped),
        _ => None,
    }
}

fn finish_download(session: &SwarmSession, finalizer: Option<&DownloadFinalizer>) -> Result<()> {
    let finalizer = finalizer.ok_or_else(|| anyhow!("download session has no finalizer"))?;
    metainfo::verify_files(&finalizer.root, &finalizer.lock)
        .context("downloaded files failed verification")?;
    session
        .store()
        .clear_incomplete()
        .context("cannot clear the partial marker")?;
    if let Err(error) = finalizer.write_lock() {
        let _ = session.store().mark_incomplete();
        return Err(error).context("cannot write the completion lock");
    }
    Ok(())
}

async fn accept_loop(
    listeners: Listeners,
    swarm_key: [u8; 20],
    local_peer_id: [u8; 20],
    transport: TransportConfig,
    tx: mpsc::Sender<(Connection, SocketAddr)>,
) {
    loop {
        match listeners
            .accept(&[swarm_key], local_peer_id, &transport)
            .await
        {
            Ok((connection, addr)) => {
                if tx.send((connection, addr)).await.is_err() {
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
) {
    let capacity = session.config().max_peers.min(max_connections.max(1));
    if peers.len() >= capacity {
        return;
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
        match session
            .connect_peer(connector, endpoint.addr, local_peer_id, now)
            .await
        {
            Ok(connection) => {
                spawn_peer(session, connection, peers, event_tx, upload_limiter.clone()).await;
            }
            Err(_) => continue,
        }
    }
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
            spawn_peer(session, connection, peers, event_tx, upload_limiter).await;
        }
        Err(_) => connection.close().await,
    }
}

async fn spawn_peer(
    session: &mut SwarmSession,
    connection: PeerConnection,
    peers: &mut HashMap<PeerId, PeerTask>,
    event_tx: &mpsc::Sender<PeerEvent>,
    upload_limiter: Option<Arc<RateLimiter>>,
) {
    let peer = connection.peer();
    let (tx, rx) = mpsc::channel(64);
    let events = event_tx.clone();
    let handle = tokio::spawn(peer_loop(connection, events, rx, upload_limiter));
    peers.insert(
        peer,
        PeerTask {
            tx: tx.clone(),
            handle,
        },
    );
    if let Ok(messages) = session.initial_messages(peer) {
        for message in messages {
            if tx.send(message).await.is_err() {
                break;
            }
        }
    }
}

async fn peer_loop(
    mut connection: PeerConnection,
    events: mpsc::Sender<PeerEvent>,
    mut incoming: mpsc::Receiver<Message>,
    upload_limiter: Option<Arc<RateLimiter>>,
) {
    let peer = connection.peer();
    loop {
        tokio::select! {
            maybe = incoming.recv() => {
                match maybe {
                    Some(message) => {
                        if let (Some(limiter), Message::Piece { block, .. }) = (upload_limiter.as_ref(), &message) {
                            limiter.acquire(block.len()).await;
                        }
                        if connection.send(&message).await.is_err() {
                            let _ = events.send(PeerEvent::Closed { peer }).await;
                            break;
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
                    Err(_) => {
                        let _ = events.send(PeerEvent::Closed { peer }).await;
                        break;
                    }
                }
            }
        }
    }
    connection.close().await;
}

async fn handle_event(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    gate: &mut DownloadGate,
    event: PeerEvent,
    now: Instant,
) -> Result<()> {
    match event {
        PeerEvent::Message { peer, message } => {
            handle_message(session, peers, peer, message, gate, now).await
        }
        PeerEvent::Closed { peer } => {
            if peers.remove(&peer).is_some() {
                session.on_peer_disconnected(peer);
            }
            Ok(())
        }
    }
}

async fn handle_message(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    peer: PeerId,
    message: Message,
    gate: &mut DownloadGate,
    now: Instant,
) -> Result<()> {
    let mut outgoing = Vec::new();
    match message {
        Message::Bitfield { bits } => {
            outgoing.extend(session.on_bitfield(peer, &bits, now)?);
        }
        Message::Have { piece } => {
            outgoing.extend(session.on_have(peer, piece, now)?);
        }
        Message::Choke => {
            session.on_choke(peer)?;
        }
        Message::Unchoke => {
            session.on_unchoke(peer)?;
        }
        Message::Interested => {
            session.on_interested(peer)?;
        }
        Message::NotInterested => {
            session.on_not_interested(peer)?;
        }
        Message::Request {
            index,
            begin,
            length,
        } => {
            if let Some(response) = session.on_request(peer, index, begin, length)? {
                outgoing.push(response);
            }
        }
        Message::Piece {
            index,
            begin,
            block,
        } => match session.on_piece(peer, index, begin, &block, now) {
            ReceiveOutcome::Verified { cancels, .. } | ReceiveOutcome::Mismatch { cancels, .. } => {
                for cancel in cancels {
                    let _ = send_message(
                        peers,
                        cancel.peer,
                        Message::Cancel {
                            index: cancel.request.index,
                            begin: cancel.request.begin,
                            length: cancel.request.length,
                        },
                    )
                    .await;
                }
            }
            ReceiveOutcome::Rejected { reason } => {
                return Err(anyhow!("local piece store rejected a block: {reason}"));
            }
            ReceiveOutcome::Unsolicited | ReceiveOutcome::Incomplete { .. } => {}
        },
        Message::Extended {
            extended_id,
            payload,
        } => {
            let _ = session.on_extended(peer, extended_id, &payload, now);
        }
        Message::Cancel { .. } | Message::KeepAlive => {}
    }

    if !outgoing.is_empty() {
        for message in outgoing {
            let _ = send_message(peers, peer, message).await;
        }
    }
    dispatch_requests(session, peers, gate, now).await;
    Ok(())
}

async fn handle_tick(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    gate: &mut DownloadGate,
    now: Instant,
) {
    let tick = session.tick(now);
    for change in tick.slot_changes {
        let message = if change.unchoked {
            Message::Unchoke
        } else {
            Message::Choke
        };
        let _ = send_message(peers, change.peer, message).await;
    }
    for peer in tick.banned {
        if peers.remove(&peer).is_some() {
            session.on_peer_disconnected(peer);
        }
    }
    if let Ok(Some(message)) = session.pex_message(now) {
        let extension_peers: Vec<PeerId> = session
            .peers()
            .peers()
            .filter(|record| record.supports_extensions)
            .map(|record| record.id)
            .collect();
        for peer in extension_peers {
            let _ = send_message(peers, peer, message.clone()).await;
        }
    }
    dispatch_requests(session, peers, gate, now).await;
}

async fn dispatch_requests(
    session: &mut SwarmSession,
    peers: &mut HashMap<PeerId, PeerTask>,
    gate: &mut DownloadGate,
    now: Instant,
) {
    if !gate.ready(now) {
        return;
    }
    let requests = match session.next_wire_requests(now) {
        Ok(requests) => requests,
        Err(_) => return,
    };
    let mut bytes = 0u64;
    for (peer, message) in requests {
        if let Message::Request { length, .. } = &message {
            bytes = bytes.saturating_add(*length as u64);
        }
        if !send_message(peers, peer, message).await && peers.remove(&peer).is_some() {
            session.on_peer_disconnected(peer);
        }
    }
    gate.consume(bytes);
}

async fn send_message(peers: &HashMap<PeerId, PeerTask>, peer: PeerId, message: Message) -> bool {
    match peers.get(&peer) {
        Some(task) => task.tx.send(message).await.is_ok(),
        None => false,
    }
}
