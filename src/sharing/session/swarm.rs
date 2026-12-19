use super::discovery::DiscoveryBridge;
use super::peers::{encode_bitfield, PeerManager, PeerManagerConfig, SlotChange};
use super::{Result, SessionError};
use crate::discovery::pex;
use crate::discovery::Endpoint;
use crate::sharing::piece::PeerId;
use crate::sharing::piece::{
    PieceMap, PieceOutcome, PieceStore, ResumeBitmap, ScheduledRequest, Scheduler, SchedulerConfig,
    StoreConfig,
};
use crate::sharing::transport::connection::Connection;
use crate::sharing::transport::connection::ConnectionState;
use crate::sharing::transport::wire::Message;
use crate::sharing::transport::wire::MAX_BLOCK_SIZE as WIRE_BLOCK_SIZE;
use crate::sharing::transport::Connector;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const DEFAULT_SESSION_MAX_PEERS: usize = 64;
pub const DEFAULT_SESSION_UPLOAD_SLOTS: usize = 8;
pub const DEFAULT_SESSION_OPTIMISTIC_SLOTS: usize = 1;
pub const DEFAULT_SESSION_SLOT_ROTATION: Duration = Duration::from_secs(30);
pub const DEFAULT_SESSION_PEER_TIMEOUT: Duration = Duration::from_secs(30);
pub const DEFAULT_SESSION_MAX_STRIKES: u32 = 3;
pub const DEFAULT_SESSION_BAN_DURATION: Duration = Duration::from_secs(10 * 60);
pub const DEFAULT_SESSION_REQUESTS_PER_PEER: usize = 16;
pub const DEFAULT_SESSION_REQUESTS_GLOBAL: usize = 64;
pub const DEFAULT_SESSION_ASSEMBLING_PIECES: usize = 4;
pub const DEFAULT_SESSION_PEER_SET_CAP: usize = 256;
pub const DEFAULT_SESSION_MAX_PEX_PEERS: usize = 50;
pub const DEFAULT_SESSION_PEX_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionKey {
    item_id: String,
    swarm_key: [u8; 20],
}

impl SessionKey {
    pub fn new(item_id: impl Into<String>, swarm_key: [u8; 20]) -> Self {
        Self {
            item_id: item_id.into(),
            swarm_key,
        }
    }

    pub fn item_id(&self) -> &str {
        &self.item_id
    }

    pub fn swarm_key(&self) -> &[u8; 20] {
        &self.swarm_key
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.swarm_key)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SessionConfig {
    pub block_size: u32,
    pub max_peers: usize,
    pub upload_slots: usize,
    pub optimistic_slots: usize,
    pub slot_rotation: Duration,
    pub peer_timeout: Duration,
    pub max_strikes: u32,
    pub ban_duration: Duration,
    pub max_requests_per_peer: usize,
    pub max_requests_global: usize,
    pub max_assembling_pieces: usize,
    pub peer_set_cap: usize,
    pub max_pex_peers: usize,
    pub pex_interval: Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            block_size: WIRE_BLOCK_SIZE as u32,
            max_peers: DEFAULT_SESSION_MAX_PEERS,
            upload_slots: DEFAULT_SESSION_UPLOAD_SLOTS,
            optimistic_slots: DEFAULT_SESSION_OPTIMISTIC_SLOTS,
            slot_rotation: DEFAULT_SESSION_SLOT_ROTATION,
            peer_timeout: DEFAULT_SESSION_PEER_TIMEOUT,
            max_strikes: DEFAULT_SESSION_MAX_STRIKES,
            ban_duration: DEFAULT_SESSION_BAN_DURATION,
            max_requests_per_peer: DEFAULT_SESSION_REQUESTS_PER_PEER,
            max_requests_global: DEFAULT_SESSION_REQUESTS_GLOBAL,
            max_assembling_pieces: DEFAULT_SESSION_ASSEMBLING_PIECES,
            peer_set_cap: DEFAULT_SESSION_PEER_SET_CAP,
            max_pex_peers: DEFAULT_SESSION_MAX_PEX_PEERS,
            pex_interval: DEFAULT_SESSION_PEX_INTERVAL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Running,
    Complete,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiveOutcome {
    Unsolicited,
    Incomplete {
        piece: u32,
    },
    Verified {
        piece: u32,
        cancels: Vec<ScheduledRequest>,
    },
    Mismatch {
        piece: u32,
        cancels: Vec<ScheduledRequest>,
    },
    Rejected {
        reason: String,
    },
    /// The peer sent a block whose geometry does not match the request.
    /// Only the peer is at fault; the session can keep running.
    PeerFault {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PexOutcome {
    Ignored,
    Handshake { ut_pex: Option<u8> },
    Peers { added: usize, advertised: usize },
    Metadata { response: Option<Message> },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionTick {
    pub slot_changes: Vec<SlotChange>,
    pub timed_out: Vec<PeerId>,
    pub banned: Vec<PeerId>,
    pub requeued: usize,
    pub pruned_endpoints: usize,
}

pub struct SwarmSession {
    key: SessionKey,
    map: PieceMap,
    store: PieceStore,
    resume: ResumeBitmap,
    scheduler: Scheduler,
    peers: PeerManager,
    discovery: DiscoveryBridge,
    state_dir: PathBuf,
    config: SessionConfig,
    state: SessionState,
    serving_metadata: Option<Vec<u8>>,
    peer_metadata_ids: HashMap<PeerId, u8>,
}

impl SwarmSession {
    pub fn new(
        key: SessionKey,
        item_root: PathBuf,
        state_dir: PathBuf,
        map: PieceMap,
        config: SessionConfig,
        now: Instant,
    ) -> Result<Self> {
        if config.block_size == 0 || config.block_size as usize > WIRE_BLOCK_SIZE {
            return Err(SessionError::Piece(
                crate::sharing::piece::PieceError::InvalidBlockSize,
            ));
        }
        let piece_count = map.piece_count();
        let (resume, _) = ResumeBitmap::load_or_reset(
            &state_dir,
            key.item_id(),
            key.swarm_key(),
            map.piece_size(),
            piece_count,
        )?;
        let store = PieceStore::new(
            item_root,
            map.clone(),
            resume.bitmap().clone(),
            StoreConfig {
                block_size: config.block_size,
                max_assembling_pieces: config.max_assembling_pieces,
                marker_path: Some(crate::sharing::piece::bitmap::incomplete_path(
                    &state_dir,
                    key.item_id(),
                    key.swarm_key(),
                )),
            },
        )?;
        let scheduler = Scheduler::new(
            SchedulerConfig {
                block_size: config.block_size,
                max_requests_per_peer: config.max_requests_per_peer,
                max_requests_global: config.max_requests_global,
                ..SchedulerConfig::default()
            },
            &map,
        )?;
        let peers = PeerManager::new(
            PeerManagerConfig {
                max_peers: config.max_peers,
                upload_slots: config.upload_slots,
                optimistic_slots: config.optimistic_slots,
                slot_rotation: config.slot_rotation,
                peer_timeout: config.peer_timeout,
                max_strikes: config.max_strikes,
                ban_duration: config.ban_duration,
                max_requests_per_peer: config.max_requests_per_peer,
            },
            now,
        );
        let discovery = DiscoveryBridge::new(config.peer_set_cap, config.max_pex_peers)
            .with_pex_interval(config.pex_interval);
        Ok(Self {
            key,
            map,
            store,
            resume,
            scheduler,
            peers,
            discovery,
            state_dir,
            config,
            state: SessionState::Idle,
            serving_metadata: None,
            peer_metadata_ids: HashMap::new(),
        })
    }

    pub fn key(&self) -> &SessionKey {
        &self.key
    }

    pub fn map(&self) -> &PieceMap {
        &self.map
    }

    pub fn store(&self) -> &PieceStore {
        &self.store
    }

    pub fn resume(&self) -> &ResumeBitmap {
        &self.resume
    }

    pub fn scheduler(&self) -> &Scheduler {
        &self.scheduler
    }

    pub fn peers(&self) -> &PeerManager {
        &self.peers
    }

    pub fn discovery(&self) -> &DiscoveryBridge {
        &self.discovery
    }

    pub fn config(&self) -> &SessionConfig {
        &self.config
    }

    pub fn set_serving_metadata(&mut self, metadata: Vec<u8>) -> Result<()> {
        crate::sharing::metadata::codec::piece_count(metadata.len())
            .map_err(|error| SessionError::InvalidExtension(error.to_string()))?;
        let digest: [u8; 20] = Sha1::digest(&metadata).into();
        if &digest != self.key.swarm_key() {
            return Err(SessionError::InvalidExtension(
                "serving metadata does not match the swarm key".to_string(),
            ));
        }
        self.serving_metadata = Some(metadata);
        Ok(())
    }

    pub fn serving_metadata_size(&self) -> Option<usize> {
        self.serving_metadata.as_ref().map(Vec::len)
    }

    pub fn clear_serving_metadata(&mut self) {
        self.serving_metadata = None;
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn is_complete(&self) -> bool {
        self.store.is_complete()
    }

    pub fn start(&mut self) -> Result<()> {
        if self.state == SessionState::Stopped {
            return Err(SessionError::Stopped);
        }
        self.state = SessionState::Running;
        Ok(())
    }

    pub fn stop(&mut self, now: Instant) -> usize {
        let records: Vec<(PeerId, bool)> = self
            .peers
            .peers()
            .map(|peer| (peer.id, peer.supports_extensions))
            .collect();
        let mut requeued = 0;
        for (peer, _) in &records {
            requeued += self.scheduler.release_peer(*peer).len();
        }
        for (_, supports_extensions) in &records {
            if *supports_extensions {
                self.discovery.peer_disconnected();
            }
        }
        self.peers.clear(now);
        self.peer_metadata_ids.clear();
        self.state = SessionState::Stopped;
        requeued
    }

    pub fn add_endpoints(&mut self, now: Instant, endpoints: &[Endpoint]) -> usize {
        self.discovery.insert_endpoints(now, endpoints)
    }

    pub fn add_peer(
        &mut self,
        now: Instant,
        addr: SocketAddr,
        peer_key: [u8; 20],
        supports_extensions: bool,
    ) -> Result<PeerId> {
        let peer = self.peers.add_peer(
            now,
            addr,
            peer_key,
            supports_extensions,
            self.map.piece_count(),
        )?;
        self.discovery.peer_connected(now, supports_extensions);
        Ok(peer)
    }

    pub async fn connect_peer(
        &mut self,
        connector: &Connector,
        addr: SocketAddr,
        local_peer_id: [u8; 20],
        now: Instant,
    ) -> Result<PeerConnection> {
        self.discovery.record_attempt(now, &addr);
        let mut connection = match connector
            .connect(addr, *self.key.swarm_key(), local_peer_id)
            .await
        {
            Ok(connection) => connection,
            Err(error) => {
                self.discovery.record_failure(now, &addr);
                return Err(SessionError::Transport(error));
            }
        };
        let peer_key = connection.peer_id();
        let supports_extensions = connection.supports_extensions();
        match self.add_peer(now, addr, peer_key, supports_extensions) {
            Ok(peer) => {
                self.discovery.record_success(now, &addr);
                self.state = SessionState::Running;
                Ok(PeerConnection::new(peer, addr, connection))
            }
            Err(error) => {
                connection.close().await;
                self.discovery.record_failure(now, &addr);
                Err(error)
            }
        }
    }

    pub fn initial_messages(&self, peer: PeerId) -> Result<Vec<Message>> {
        let record = self.peers.get(peer).ok_or(SessionError::UnknownPeer)?;
        let mut messages = Vec::new();
        let bits = encode_bitfield(self.store.present());
        if !bits.is_empty() {
            messages.push(Message::Bitfield { bits });
        }
        if record.supports_extensions {
            messages.push(self.extension_handshake_message()?);
        }
        Ok(messages)
    }

    pub fn bitfield_message(&self) -> Option<Message> {
        let bits = encode_bitfield(self.store.present());
        (!bits.is_empty()).then_some(Message::Bitfield { bits })
    }

    pub fn extension_handshake_message(&self) -> Result<Message> {
        let payload = match self.serving_metadata.as_ref() {
            Some(metadata) => pex::encode_extension_handshake_full(
                Some(pex::UT_PEX_DEFAULT_ID),
                Some(crate::sharing::metadata::LOCAL_UT_METADATA_ID),
                Some(metadata.len() as u64),
            ),
            None => pex::encode_extension_handshake_full(Some(pex::UT_PEX_DEFAULT_ID), None, None),
        }
        .map_err(|error| SessionError::InvalidExtension(error.to_string()))?;
        Ok(Message::Extended {
            extended_id: pex::EXTENSION_HANDSHAKE_ID,
            payload,
        })
    }

    pub fn refresh_interest(&mut self, peer: PeerId, now: Instant) -> Result<Option<Message>> {
        let record = self.peers.get(peer).ok_or(SessionError::UnknownPeer)?;
        if record.is_banned(now) || matches!(record.state, super::peers::PeerState::Closed) {
            return Ok(None);
        }
        let wants = record.has_any_missing(self.store.present());
        if wants && !record.am_interested {
            self.peers.set_interested(peer, true)?;
            Ok(Some(Message::Interested))
        } else if !wants && record.am_interested {
            self.peers.set_interested(peer, false)?;
            Ok(Some(Message::NotInterested))
        } else {
            Ok(None)
        }
    }

    pub fn on_have(&mut self, peer: PeerId, piece: u32, now: Instant) -> Result<Vec<Message>> {
        let newly_available = self.peers.set_have(peer, piece)?;
        if !newly_available {
            return Ok(Vec::new());
        }
        let mut messages = Vec::new();
        if let Some(message) = self.refresh_interest(peer, now)? {
            messages.push(message);
        }
        Ok(messages)
    }

    pub fn on_bitfield(&mut self, peer: PeerId, bits: &[u8], now: Instant) -> Result<Vec<Message>> {
        self.peers.set_bitfield(peer, bits)?;
        let mut messages = Vec::new();
        if let Some(message) = self.refresh_interest(peer, now)? {
            messages.push(message);
        }
        Ok(messages)
    }

    pub fn on_choke(&mut self, peer: PeerId) -> Result<usize> {
        self.peers.on_peer_choking(peer, true)?;
        self.peers.release_requests(peer);
        Ok(self.scheduler.release_peer(peer).len())
    }

    pub fn on_unchoke(&mut self, peer: PeerId) -> Result<()> {
        self.peers.on_peer_choking(peer, false)
    }

    pub fn on_interested(&mut self, peer: PeerId) -> Result<()> {
        self.peers.on_peer_interested(peer, true)
    }

    pub fn on_not_interested(&mut self, peer: PeerId) -> Result<()> {
        self.peers.on_peer_interested(peer, false)
    }

    pub fn on_request(
        &self,
        peer: PeerId,
        index: u32,
        begin: u32,
        length: u32,
    ) -> Result<Option<Message>> {
        let record = self.peers.get(peer).ok_or(SessionError::UnknownPeer)?;
        if record.am_choking {
            return Ok(None);
        }
        if !self.store.is_present(index) {
            return Ok(Some(Message::Choke));
        }
        match self.store.read_block(index, begin, length) {
            Ok(block) => Ok(Some(Message::Piece {
                index,
                begin,
                block,
            })),
            Err(_) => Ok(Some(Message::Choke)),
        }
    }

    pub fn on_piece(
        &mut self,
        peer: PeerId,
        index: u32,
        begin: u32,
        block: &[u8],
        now: Instant,
    ) -> ReceiveOutcome {
        if !self.peers.complete_request(peer, index, begin, now) {
            return ReceiveOutcome::Unsolicited;
        }
        if self.store.is_present(index) {
            return ReceiveOutcome::Unsolicited;
        }
        let cancels = self.scheduler.block_received(index, begin, peer);
        for cancel in &cancels {
            self.peers.complete_request(
                cancel.peer,
                cancel.request.index,
                cancel.request.begin,
                now,
            );
        }
        if let Err(error) = self.store.write_block(index, begin, block) {
            self.store.discard_piece(index);
            let _ = self.peers.record_mismatch(peer, now);
            self.scheduler.release_peer(peer);
            return if error.is_peer_fault() {
                ReceiveOutcome::PeerFault {
                    reason: error.to_string(),
                }
            } else {
                ReceiveOutcome::Rejected {
                    reason: error.to_string(),
                }
            };
        }
        match self.store.finish_piece(index) {
            Ok(PieceOutcome::Incomplete { .. }) => ReceiveOutcome::Incomplete { piece: index },
            Ok(PieceOutcome::Mismatch { .. }) => {
                let _ = self.peers.record_mismatch(peer, now);
                let mut cancels = cancels;
                cancels.extend(self.clear_piece_requests(index, now));
                ReceiveOutcome::Mismatch {
                    piece: index,
                    cancels,
                }
            }
            Ok(PieceOutcome::Verified) => {
                let _ = self.peers.record_verified(peer, now);
                let mut cancels = cancels;
                cancels.extend(self.clear_piece_requests(index, now));
                if self.resume.set_present(index as u64).is_ok() {
                    let _ = self.resume.save(&self.state_dir);
                }
                if self.store.is_complete() {
                    self.state = SessionState::Complete;
                }
                ReceiveOutcome::Verified {
                    piece: index,
                    cancels,
                }
            }
            Err(error) => ReceiveOutcome::Rejected {
                reason: error.to_string(),
            },
        }
    }

    fn clear_piece_requests(&mut self, index: u32, now: Instant) -> Vec<ScheduledRequest> {
        let cleared = self.scheduler.clear_piece(index);
        for item in &cleared {
            self.peers
                .complete_request(item.peer, item.request.index, item.request.begin, now);
        }
        cleared
    }

    pub fn next_wire_requests(&mut self, now: Instant) -> Result<Vec<(PeerId, Message)>> {
        if self.state == SessionState::Stopped {
            return Err(SessionError::Stopped);
        }
        let available = {
            let present = self.store.present();
            self.peers.availability(present, now)
        };
        let scheduled = {
            let present = self.store.present();
            self.scheduler.next_requests(present, &available, now)?
        };
        let mut messages = Vec::with_capacity(scheduled.len());
        for item in scheduled {
            if self
                .peers
                .track_request(item.peer, item.request.index, item.request.begin, now)?
            {
                messages.push((
                    item.peer,
                    Message::Request {
                        index: item.request.index,
                        begin: item.request.begin,
                        length: item.request.length,
                    },
                ));
            }
        }
        Ok(messages)
    }

    pub fn tick(&mut self, now: Instant) -> SessionTick {
        let timed_out = self.peers.expire_requests(now);
        let mut banned = Vec::new();
        let mut requeued = 0;
        for peer in &timed_out {
            if let Ok(timeout) = self.peers.record_timeout(*peer, now) {
                requeued += self.scheduler.release_peer(*peer).len();
                if timeout.banned {
                    banned.push(*peer);
                }
            }
        }
        let pruned_endpoints = self.discovery.prune(now);
        let slot_changes = self.peers.select_upload_slots(now);
        SessionTick {
            slot_changes,
            timed_out,
            banned,
            requeued,
            pruned_endpoints,
        }
    }

    pub fn on_peer_disconnected(&mut self, peer: PeerId) -> usize {
        let supports_extensions = self
            .peers
            .get(peer)
            .map(|record| record.supports_extensions)
            .unwrap_or(false);
        if supports_extensions {
            self.discovery.peer_disconnected();
        }
        self.peers.release_requests(peer);
        let requeued = self.scheduler.release_peer(peer).len();
        self.peers.remove_peer(peer);
        self.peer_metadata_ids.remove(&peer);
        requeued
    }

    pub fn on_extended(
        &mut self,
        peer: PeerId,
        extended_id: u8,
        payload: &[u8],
        now: Instant,
    ) -> Result<PexOutcome> {
        if !self.peers.contains(peer) {
            return Err(SessionError::UnknownPeer);
        }
        if extended_id == pex::EXTENSION_HANDSHAKE_ID {
            let handshake = pex::decode_extension_handshake(payload)
                .map_err(|error| SessionError::InvalidExtension(error.to_string()))?;
            match handshake.ut_metadata {
                Some(id) => {
                    self.peer_metadata_ids.insert(peer, id);
                }
                None => {
                    self.peer_metadata_ids.remove(&peer);
                }
            }
            Ok(PexOutcome::Handshake {
                ut_pex: handshake.ut_pex,
            })
        } else if extended_id == pex::UT_PEX_DEFAULT_ID {
            let addrs = pex::decode_ut_pex(payload)
                .map_err(|error| SessionError::InvalidExtension(error.to_string()))?;
            let advertised = addrs.len();
            let added = self.discovery.insert_pex(now, &addrs);
            Ok(PexOutcome::Peers { added, advertised })
        } else if extended_id == crate::sharing::metadata::LOCAL_UT_METADATA_ID {
            let piece = match crate::sharing::metadata::decode_message(payload) {
                Ok(crate::sharing::metadata::MetadataMessage::Request { piece }) => piece,
                _ => return Ok(PexOutcome::Ignored),
            };
            let Some(peer_id) = self.peer_metadata_ids.get(&peer).copied() else {
                return Ok(PexOutcome::Ignored);
            };
            let response = self.metadata_response(piece, peer_id);
            Ok(PexOutcome::Metadata { response })
        } else {
            Ok(PexOutcome::Ignored)
        }
    }

    fn metadata_response(&self, piece: u32, peer_metadata_id: u8) -> Option<Message> {
        let response = match self.serving_metadata.as_ref() {
            Some(metadata) => {
                let total = metadata.len();
                match crate::sharing::metadata::codec::expected_piece_len(total, piece as usize) {
                    Ok(length) => {
                        let start = piece as usize * crate::sharing::metadata::METADATA_PIECE_SIZE;
                        let end = start + length;
                        crate::sharing::metadata::encode_data(piece, total, &metadata[start..end])
                    }
                    Err(_) => crate::sharing::metadata::encode_reject(piece),
                }
            }
            None => crate::sharing::metadata::encode_reject(piece),
        };
        let payload = response.ok()?;
        Some(Message::Extended {
            extended_id: peer_metadata_id,
            payload,
        })
    }

    pub fn pex_message(&mut self, now: Instant) -> Result<Option<Message>> {
        if !self.discovery.take_pex_due(now) {
            return Ok(None);
        }
        let candidates = self
            .discovery
            .pex_candidates(now, self.config.max_pex_peers);
        let addrs: Vec<SocketAddr> = candidates.iter().map(|endpoint| endpoint.addr).collect();
        let payload = pex::encode_ut_pex(&addrs)
            .map_err(|error| SessionError::InvalidExtension(error.to_string()))?;
        Ok(Some(Message::Extended {
            extended_id: pex::UT_PEX_DEFAULT_ID,
            payload,
        }))
    }
}

pub struct PeerConnection {
    peer: PeerId,
    addr: SocketAddr,
    connection: Connection,
}

impl PeerConnection {
    fn new(peer: PeerId, addr: SocketAddr, connection: Connection) -> Self {
        Self::from_connection(peer, addr, connection)
    }

    pub(crate) fn from_connection(peer: PeerId, addr: SocketAddr, connection: Connection) -> Self {
        Self {
            peer,
            addr,
            connection,
        }
    }

    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn peer_id(&self) -> [u8; 20] {
        self.connection.peer_id()
    }

    pub fn supports_extensions(&self) -> bool {
        self.connection.supports_extensions()
    }

    pub fn state(&self) -> ConnectionState {
        self.connection.state()
    }

    pub async fn send(&mut self, message: &Message) -> Result<()> {
        self.connection
            .send(message)
            .await
            .map_err(SessionError::Transport)
    }

    pub async fn recv(&mut self) -> Result<Message> {
        self.connection
            .recv()
            .await
            .map_err(SessionError::Transport)
    }

    pub async fn close(&mut self) {
        self.connection.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::{Endpoint, Source};
    use crate::metainfo::{CanonicalFile, CanonicalLayout, Metainfo, PROTOCOL_V1};
    use crate::sharing::metadata::{
        decode_message, encode_data, encode_request, MetadataMessage, LOCAL_UT_METADATA_ID,
        METADATA_PIECE_SIZE,
    };
    use crate::sharing::piece::PieceBitmap;
    use crate::sharing::transport::connection::Limits;
    use crate::sharing::transport::tcp;
    use crate::sharing::transport::{EncryptionMode, Protocol, TransportConfig};
    use sha1::{Digest, Sha1};
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "arca-sharing-session-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn key(byte: u8) -> [u8; 20] {
        [byte; 20]
    }

    fn make_map(files: &[(&str, &[u8])], piece_size: u32) -> PieceMap {
        let mut stream = Vec::new();
        for (_, data) in files {
            stream.extend_from_slice(data);
        }
        let pieces = stream
            .chunks(piece_size as usize)
            .map(|chunk| format!("{:x}", Sha1::digest(chunk)))
            .collect();
        let canonical: Vec<CanonicalFile> = files
            .iter()
            .map(|(path, data)| CanonicalFile {
                path: (*path).to_string(),
                size: data.len() as u64,
            })
            .collect();
        let layout = CanonicalLayout {
            total_bytes: canonical.iter().map(|file| file.size).sum(),
            files: canonical,
        };
        let metainfo = Metainfo {
            piece_size,
            pieces,
            protocol: PROTOCOL_V1.to_string(),
        };
        PieceMap::new(layout, &metainfo).unwrap()
    }

    fn config() -> SessionConfig {
        SessionConfig {
            block_size: 2,
            upload_slots: 8,
            optimistic_slots: 1,
            max_requests_per_peer: 16,
            max_requests_global: 64,
            ..SessionConfig::default()
        }
    }

    fn make_session(name: &str, files: &[(&str, &[u8])], piece_size: u32) -> SwarmSession {
        make_session_with(name, files, piece_size, config())
    }

    fn make_session_with(
        name: &str,
        files: &[(&str, &[u8])],
        piece_size: u32,
        config: SessionConfig,
    ) -> SwarmSession {
        let base = temp_dir(name);
        let map = make_map(files, piece_size);
        let item_root = base.join("item");
        let state_dir = base.join("state");
        SwarmSession::new(
            SessionKey::new(name, key(7)),
            item_root,
            state_dir,
            map,
            config,
            Instant::now(),
        )
        .unwrap()
    }

    fn make_session_keyed(
        name: &str,
        files: &[(&str, &[u8])],
        piece_size: u32,
        swarm_key: [u8; 20],
    ) -> SwarmSession {
        let base = temp_dir(name);
        let map = make_map(files, piece_size);
        SwarmSession::new(
            SessionKey::new(name, swarm_key),
            base.join("item"),
            base.join("state"),
            map,
            config(),
            Instant::now(),
        )
        .unwrap()
    }

    fn wire_bits(piece_count: u64, has: &[u64]) -> Vec<u8> {
        let mut bitmap = PieceBitmap::new(piece_count).unwrap();
        for index in has {
            bitmap.set(*index).unwrap();
        }
        encode_bitfield(&bitmap)
    }

    fn add_ready_peer(
        session: &mut SwarmSession,
        now: Instant,
        last: u8,
        piece_count: u64,
        has: &[u64],
    ) -> PeerId {
        let addr = format!("127.0.0.1:{}", 7000 + last as u16).parse().unwrap();
        let peer = session.add_peer(now, addr, key(last), false).unwrap();
        session
            .on_bitfield(peer, &wire_bits(piece_count, has), now)
            .unwrap();
        session.on_unchoke(peer).unwrap();
        peer
    }

    #[test]
    fn rarest_first_assignment_runs_through_the_session() {
        let now = Instant::now();
        let mut session = make_session("rarest", &[("f", b"0123456789abcdef")], 2);
        let piece_count = session.map().piece_count();
        assert_eq!(piece_count, 8);
        let first = add_ready_peer(&mut session, now, 1, piece_count, &[0, 1, 2, 3]);
        let second = add_ready_peer(&mut session, now, 2, piece_count, &[0, 2]);
        let third = add_ready_peer(&mut session, now, 3, piece_count, &[2]);
        let requests = session.next_wire_requests(now).unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[0].0, first);
        assert_eq!(
            requests[0].1,
            Message::Request {
                index: 1,
                begin: 0,
                length: 2
            }
        );
        assert_eq!(session.scheduler().global_in_flight(), 4);
        assert!(session.peers().get(first).is_some());
        assert!(session.peers().get(second).is_some());
        assert!(session.peers().get(third).is_some());
    }

    #[test]
    fn choke_and_unchoke_follow_upload_slots_and_rotation() {
        let now = Instant::now();
        let slot_config = SessionConfig {
            upload_slots: 1,
            optimistic_slots: 1,
            slot_rotation: Duration::from_secs(30),
            ..config()
        };
        let mut session = make_session_with("slots", &[("f", b"01234567")], 2, slot_config);
        let mut ids = Vec::new();
        for last in 1..=3 {
            let addr = format!("127.0.0.1:{}", 7000 + last as u16).parse().unwrap();
            let peer = session.add_peer(now, addr, key(last), false).unwrap();
            session.on_interested(peer).unwrap();
            ids.push(peer);
        }
        let first = session.tick(now);
        assert_eq!(session.peers().selected().len(), 2);
        assert_eq!(
            first
                .slot_changes
                .iter()
                .filter(|change| change.unchoked)
                .count(),
            2
        );
        let rotated = session.tick(now + Duration::from_secs(31));
        assert!(session.peers().selected().contains(&ids[1]));
        assert!(session.peers().selected().contains(&ids[2]));
        assert!(!session.peers().selected().contains(&ids[0]));
        assert!(rotated
            .slot_changes
            .iter()
            .any(|change| change.peer == ids[0] && !change.unchoked));
    }

    #[test]
    fn peer_churn_requeues_blocks_and_keeps_state_bounded() {
        let now = Instant::now();
        let mut session = make_session("churn", &[("f", b"01234567")], 2);
        let piece_count = session.map().piece_count();
        let peer = add_ready_peer(&mut session, now, 1, piece_count, &[0, 1, 2, 3]);
        let requests = session.next_wire_requests(now).unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(session.scheduler().global_in_flight(), 4);
        let requeued = session.on_peer_disconnected(peer);
        assert_eq!(requeued, 4);
        assert_eq!(session.scheduler().global_in_flight(), 0);
        assert_eq!(session.peers().len(), 0);

        let mut bounded = make_session_with(
            "bounded",
            &[("f", b"01234567")],
            2,
            SessionConfig {
                max_peers: 2,
                ..config()
            },
        );
        bounded
            .add_peer(now, "127.0.0.1:7101".parse().unwrap(), key(1), false)
            .unwrap();
        bounded
            .add_peer(now, "127.0.0.1:7102".parse().unwrap(), key(2), false)
            .unwrap();
        assert!(matches!(
            bounded.add_peer(now, "127.0.0.1:7103".parse().unwrap(), key(3), false),
            Err(SessionError::PeerLimit)
        ));
        assert_eq!(bounded.peers().len(), 2);
    }

    #[test]
    fn timeouts_requeue_and_three_strikes_ban() {
        let now = Instant::now();
        let timeout_config = SessionConfig {
            peer_timeout: Duration::from_secs(5),
            max_strikes: 3,
            ..config()
        };
        let mut session = make_session_with("timeout", &[("f", b"01234567")], 2, timeout_config);
        let piece_count = session.map().piece_count();
        let peer = add_ready_peer(&mut session, now, 1, piece_count, &[0, 1, 2, 3]);
        for round in 0..3 {
            let at = now + Duration::from_secs(round * 10);
            let requests = session.next_wire_requests(at).unwrap();
            assert!(!requests.is_empty());
            let tick = session.tick(at + Duration::from_secs(6));
            assert_eq!(tick.timed_out, vec![peer]);
            assert!(tick.requeued > 0);
            assert_eq!(session.scheduler().global_in_flight(), 0);
            if round < 2 {
                assert!(tick.banned.is_empty());
            } else {
                assert_eq!(tick.banned, vec![peer]);
            }
        }
        assert!(session
            .peers()
            .is_banned(peer, now + Duration::from_secs(40)));
    }

    #[test]
    fn pex_integration_uses_discovery_and_toggles_with_peers() {
        let now = Instant::now();
        let pex_config = SessionConfig {
            pex_interval: Duration::ZERO,
            ..config()
        };
        let mut session = make_session_with("pex", &[("f", b"01234567")], 2, pex_config);
        let peer = session
            .add_peer(now, "127.0.0.1:7201".parse().unwrap(), key(1), true)
            .unwrap();
        assert!(session.discovery().pex_active());
        let handshake = pex::encode_extension_handshake(pex::UT_PEX_DEFAULT_ID).unwrap();
        assert_eq!(
            session
                .on_extended(peer, pex::EXTENSION_HANDSHAKE_ID, &handshake, now)
                .unwrap(),
            PexOutcome::Handshake {
                ut_pex: Some(pex::UT_PEX_DEFAULT_ID)
            }
        );
        let advertised = vec![
            "127.0.0.1:7301".parse().unwrap(),
            "127.0.0.1:7302".parse().unwrap(),
        ];
        let payload = pex::encode_ut_pex(&advertised).unwrap();
        assert_eq!(
            session
                .on_extended(peer, pex::UT_PEX_DEFAULT_ID, &payload, now)
                .unwrap(),
            PexOutcome::Peers {
                added: 2,
                advertised: 2
            }
        );
        assert_eq!(session.discovery().len(), 2);
        let message = session.pex_message(now).unwrap().unwrap();
        assert!(matches!(
            message,
            Message::Extended {
                extended_id: pex::UT_PEX_DEFAULT_ID,
                ..
            }
        ));
        session.on_peer_disconnected(peer);
        assert!(!session.discovery().pex_active());
    }

    fn metadata_bytes(total: usize) -> Vec<u8> {
        (0..total).map(|index| (index % 251) as u8).collect()
    }

    #[test]
    fn extension_handshake_advertises_metadata_only_when_serving() {
        let metadata = metadata_bytes(37);
        let swarm_key: [u8; 20] = Sha1::digest(&metadata).into();
        let mut session = make_session_keyed("serving-handshake", &[("f", b"x")], 2, swarm_key);

        let Message::Extended {
            extended_id,
            payload,
        } = session.extension_handshake_message().unwrap()
        else {
            panic!("expected an extended handshake");
        };
        assert_eq!(extended_id, pex::EXTENSION_HANDSHAKE_ID);
        let handshake = pex::decode_extension_handshake(&payload).unwrap();
        assert_eq!(handshake.ut_pex, Some(pex::UT_PEX_DEFAULT_ID));
        assert_eq!(handshake.ut_metadata, None);
        assert_eq!(handshake.metadata_size, None);

        session.set_serving_metadata(metadata.clone()).unwrap();
        assert_eq!(session.key().swarm_key(), &swarm_key);
        let Message::Extended { payload, .. } = session.extension_handshake_message().unwrap()
        else {
            panic!("expected an extended handshake");
        };
        let handshake = pex::decode_extension_handshake(&payload).unwrap();
        assert_eq!(handshake.ut_pex, Some(pex::UT_PEX_DEFAULT_ID));
        assert_eq!(handshake.ut_metadata, Some(LOCAL_UT_METADATA_ID));
        assert_eq!(handshake.metadata_size, Some(metadata.len() as u64));
    }

    #[test]
    fn serving_metadata_slices_data_for_valid_requests() {
        let metadata = metadata_bytes(METADATA_PIECE_SIZE + 5);
        let swarm_key: [u8; 20] = Sha1::digest(&metadata).into();
        let now = Instant::now();
        let mut session = make_session_keyed("serving-data", &[("f", b"x")], 2, swarm_key);
        session.set_serving_metadata(metadata.clone()).unwrap();

        let peer = session
            .add_peer(now, "127.0.0.1:7601".parse().unwrap(), key(1), true)
            .unwrap();
        let peer_metadata_id = 9u8;
        let handshake = pex::encode_extension_handshake_full(
            None,
            Some(peer_metadata_id),
            Some(metadata.len() as u64),
        )
        .unwrap();
        session
            .on_extended(peer, pex::EXTENSION_HANDSHAKE_ID, &handshake, now)
            .unwrap();

        let request = encode_request(1).unwrap();
        let outcome = session
            .on_extended(peer, LOCAL_UT_METADATA_ID, &request, now)
            .unwrap();
        let PexOutcome::Metadata {
            response:
                Some(Message::Extended {
                    extended_id,
                    payload,
                }),
        } = outcome
        else {
            panic!("expected a metadata data response");
        };
        assert_eq!(extended_id, peer_metadata_id);
        match decode_message(&payload).unwrap() {
            MetadataMessage::Data {
                piece,
                total_size,
                payload,
            } => {
                assert_eq!(piece, 1);
                assert_eq!(total_size, metadata.len());
                assert_eq!(payload, metadata[METADATA_PIECE_SIZE..]);
            }
            other => panic!("unexpected message: {other:?}"),
        }

        let request = encode_request(0).unwrap();
        let outcome = session
            .on_extended(peer, LOCAL_UT_METADATA_ID, &request, now)
            .unwrap();
        let PexOutcome::Metadata {
            response: Some(Message::Extended { payload, .. }),
        } = outcome
        else {
            panic!("expected a metadata data response");
        };
        match decode_message(&payload).unwrap() {
            MetadataMessage::Data { piece, payload, .. } => {
                assert_eq!(piece, 0);
                assert_eq!(payload, metadata[..METADATA_PIECE_SIZE]);
            }
            other => panic!("unexpected message: {other:?}"),
        }
        assert_eq!(session.key().swarm_key(), &swarm_key);
    }

    #[test]
    fn serving_metadata_rejects_out_of_range_and_ignores_garbage() {
        let metadata = metadata_bytes(37);
        let swarm_key: [u8; 20] = Sha1::digest(&metadata).into();
        let now = Instant::now();
        let mut session = make_session_keyed("serving-bounds", &[("f", b"x")], 2, swarm_key);
        session.set_serving_metadata(metadata.clone()).unwrap();

        let peer = session
            .add_peer(now, "127.0.0.1:7602".parse().unwrap(), key(2), true)
            .unwrap();
        let peer_metadata_id = 9u8;
        let handshake = pex::encode_extension_handshake_full(
            None,
            Some(peer_metadata_id),
            Some(metadata.len() as u64),
        )
        .unwrap();
        session
            .on_extended(peer, pex::EXTENSION_HANDSHAKE_ID, &handshake, now)
            .unwrap();

        let request = encode_request(1).unwrap();
        let outcome = session
            .on_extended(peer, LOCAL_UT_METADATA_ID, &request, now)
            .unwrap();
        let PexOutcome::Metadata {
            response:
                Some(Message::Extended {
                    extended_id,
                    payload,
                }),
        } = outcome
        else {
            panic!("expected a metadata reject response");
        };
        assert_eq!(extended_id, peer_metadata_id);
        assert_eq!(
            decode_message(&payload).unwrap(),
            MetadataMessage::Reject { piece: 1 }
        );

        assert_eq!(
            session
                .on_extended(peer, LOCAL_UT_METADATA_ID, b"garbage", now)
                .unwrap(),
            PexOutcome::Ignored
        );
        let data = encode_data(0, metadata.len(), &metadata).unwrap();
        assert_eq!(
            session
                .on_extended(peer, LOCAL_UT_METADATA_ID, &data, now)
                .unwrap(),
            PexOutcome::Ignored
        );
    }

    #[test]
    fn requests_without_serving_metadata_are_rejected() {
        let now = Instant::now();
        let mut session = make_session("serving-absent", &[("f", b"x")], 2);
        let peer = session
            .add_peer(now, "127.0.0.1:7603".parse().unwrap(), key(3), true)
            .unwrap();
        let peer_metadata_id = 9u8;
        let handshake =
            pex::encode_extension_handshake_full(None, Some(peer_metadata_id), Some(37)).unwrap();
        session
            .on_extended(peer, pex::EXTENSION_HANDSHAKE_ID, &handshake, now)
            .unwrap();

        let request = encode_request(0).unwrap();
        let outcome = session
            .on_extended(peer, LOCAL_UT_METADATA_ID, &request, now)
            .unwrap();
        let PexOutcome::Metadata {
            response: Some(Message::Extended { payload, .. }),
        } = outcome
        else {
            panic!("expected a metadata reject response");
        };
        assert_eq!(
            decode_message(&payload).unwrap(),
            MetadataMessage::Reject { piece: 0 }
        );
    }

    #[test]
    fn discovery_endpoints_are_consumed_with_backoff() {
        let now = Instant::now();
        let mut session = make_session("discovery", &[("f", b"01234567")], 2);
        let endpoints = vec![
            Endpoint::new("127.0.0.1:7401".parse().unwrap(), Source::DnsSeed),
            Endpoint::new("127.0.0.1:7402".parse().unwrap(), Source::Pex),
        ];
        assert_eq!(session.add_endpoints(now, &endpoints), 2);
        assert_eq!(session.discovery().ready(now).len(), 2);
        let addr = endpoints[0].addr;
        session.discovery.record_attempt(now, &addr);
        session.discovery.record_failure(now, &addr);
        assert_eq!(session.discovery().ready(now).len(), 1);
    }

    #[test]
    fn serving_requires_a_verified_present_piece() {
        let now = Instant::now();
        let mut session = make_session("serve", &[("f", b"abcdef")], 4);
        let peer = session
            .add_peer(now, "127.0.0.1:7501".parse().unwrap(), key(1), false)
            .unwrap();
        session.on_interested(peer).unwrap();
        session.config.upload_slots = 1;
        session.config.optimistic_slots = 0;
        assert!(session.on_request(peer, 0, 0, 4).unwrap().is_none());
        session.tick(now);
        let response = session.on_request(peer, 0, 0, 4).unwrap();
        assert!(matches!(response, Some(Message::Choke)));
    }

    #[test]
    fn late_blocks_for_a_verified_piece_are_unsolicited() {
        let now = Instant::now();
        let mut session = make_session("late-piece", &[("f", b"abcdefgh")], 4);
        let peer = add_ready_peer(&mut session, now, 7, 2, &[0, 1]);

        session.peers.track_request(peer, 0, 0, now).unwrap();
        assert!(matches!(
            session.on_piece(peer, 0, 0, b"ab", now),
            ReceiveOutcome::Incomplete { .. }
        ));
        session.peers.track_request(peer, 0, 2, now).unwrap();
        assert!(matches!(
            session.on_piece(peer, 0, 2, b"cd", now),
            ReceiveOutcome::Verified { .. }
        ));
        assert!(session.store().is_present(0));

        session.peers.track_request(peer, 0, 0, now).unwrap();
        assert_eq!(
            session.on_piece(peer, 0, 0, b"ab", now),
            ReceiveOutcome::Unsolicited
        );
        assert!(session.store().is_present(0));
        assert_eq!(session.store().stats().pieces_rejected, 0);
    }

    #[test]
    fn malformed_block_geometry_is_a_peer_fault() {
        let now = Instant::now();
        let mut session = make_session("peer-fault", &[("f", b"abcdefgh")], 4);
        let peer = add_ready_peer(&mut session, now, 7, 2, &[0, 1]);
        session.peers.track_request(peer, 0, 0, now).unwrap();

        let outcome = session.on_piece(peer, 0, 0, b"abc", now);
        assert!(
            matches!(outcome, ReceiveOutcome::PeerFault { .. }),
            "expected a peer fault, got {outcome:?}"
        );
        assert!(!session.store().is_present(0));
        assert_eq!(session.store().stats().pieces_rejected, 0);
    }

    #[test]
    fn malformed_bitfield_is_a_peer_fault() {
        let now = Instant::now();
        let mut session = make_session("bad-bitfield", &[("f", b"abcdefgh")], 4);
        let peer = session
            .add_peer(now, "127.0.0.1:7000".parse().unwrap(), key(7), false)
            .unwrap();
        let error = session.on_bitfield(peer, &[0xff, 0xff], now).unwrap_err();
        assert!(
            matches!(error, SessionError::InvalidBitfield { .. }),
            "expected an invalid bitfield error, got {error:?}"
        );
    }

    #[test]
    fn out_of_range_have_is_a_peer_fault() {
        let now = Instant::now();
        let mut session = make_session("bad-have", &[("f", b"abcdefgh")], 4);
        let peer = add_ready_peer(&mut session, now, 7, 2, &[0]);
        let error = session.on_have(peer, 99, now).unwrap_err();
        assert!(
            matches!(error, SessionError::Piece(ref piece) if piece.is_peer_fault()),
            "expected a peer-fault piece error, got {error:?}"
        );
    }

    #[tokio::test]
    async fn loopback_peer_downloads_and_verifies_a_piece() {
        let base = temp_dir("loopback");
        let data = b"abcdefgh";
        let map = make_map(&[("f", data)], 4);
        let item_root = base.join("item");
        let state_dir = base.join("state");
        let swarm_key = key(9);
        let mut session = SwarmSession::new(
            SessionKey::new("loopback", swarm_key),
            item_root.clone(),
            state_dir.clone(),
            map,
            SessionConfig {
                block_size: 2,
                ..config()
            },
            Instant::now(),
        )
        .unwrap();

        let listener = tcp::Listener::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut connection = Connection::inbound_plain(
                Box::new(stream),
                &[swarm_key],
                key(8),
                Limits::default(),
            )
            .await
            .unwrap();
            let mut bitmap = PieceBitmap::new(2).unwrap();
            bitmap.set(0).unwrap();
            bitmap.set(1).unwrap();
            connection
                .send(&Message::Bitfield {
                    bits: encode_bitfield(&bitmap),
                })
                .await
                .unwrap();
            connection.send(&Message::Unchoke).await.unwrap();
            let mut served = 0;
            while served < 4 {
                match connection.recv().await {
                    Ok(Message::Request {
                        index,
                        begin,
                        length,
                    }) => {
                        let start = index as usize * 4 + begin as usize;
                        let end = start + length as usize;
                        connection
                            .send(&Message::Piece {
                                index,
                                begin,
                                block: data[start..end].to_vec(),
                            })
                            .await
                            .unwrap();
                        served += 1;
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        });

        let connector = Connector::new(
            TransportConfig {
                protocol: Protocol::Tcp,
                encryption: EncryptionMode::Disable,
                connect_timeout: Duration::from_secs(2),
                encryption_timeout: Duration::from_secs(2),
                handshake_timeout: Duration::from_secs(2),
                limits: Limits::default(),
            },
            None,
        );
        let now = Instant::now();
        let mut peer = session
            .connect_peer(&connector, addr, key(2), now)
            .await
            .unwrap();
        for message in session.initial_messages(peer.peer()).unwrap() {
            peer.send(&message).await.unwrap();
        }
        let now = Instant::now();
        let first = peer.recv().await.unwrap();
        let Message::Bitfield { bits } = first else {
            panic!("expected a bitfield, got {first:?}");
        };
        let interest = session.on_bitfield(peer.peer(), &bits, now).unwrap();
        for message in interest {
            peer.send(&message).await.unwrap();
        }
        assert_eq!(peer.recv().await.unwrap(), Message::Unchoke);
        session.on_unchoke(peer.peer()).unwrap();

        let requests = session.next_wire_requests(now).unwrap();
        assert_eq!(requests.len(), 4);
        for (_, message) in &requests {
            peer.send(message).await.unwrap();
        }
        let mut received = 0;
        while received < 4 {
            let message = tokio::time::timeout(Duration::from_secs(2), peer.recv())
                .await
                .unwrap()
                .unwrap();
            let Message::Piece {
                index,
                begin,
                block,
            } = message
            else {
                continue;
            };
            let outcome = session.on_piece(peer.peer(), index, begin, &block, Instant::now());
            assert!(
                matches!(
                    outcome,
                    ReceiveOutcome::Incomplete { .. } | ReceiveOutcome::Verified { .. }
                ),
                "unexpected outcome: {outcome:?}"
            );
            received += 1;
        }
        peer.close().await;
        fixture.await.unwrap();

        assert!(session.is_complete());
        assert_eq!(session.state(), SessionState::Complete);
        let seeder = session
            .add_peer(
                Instant::now(),
                "127.0.0.1:7801".parse().unwrap(),
                key(6),
                false,
            )
            .unwrap();
        session.on_interested(seeder).unwrap();
        session.tick(Instant::now());
        assert_eq!(
            session.on_request(seeder, 0, 0, 2).unwrap(),
            Some(Message::Piece {
                index: 0,
                begin: 0,
                block: b"ab".to_vec()
            })
        );
        assert_eq!(std::fs::read(item_root.join("f")).unwrap(), data.to_vec());
        assert!(session.resume().is_present(0));
        assert!(session.resume().is_present(1));
        assert!(state_dir
            .join("sharing")
            .join("resume")
            .read_dir()
            .unwrap()
            .next()
            .is_some());
        assert!(!item_root.join("00_meta").exists());
    }
}
