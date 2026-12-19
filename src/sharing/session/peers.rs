use super::{Result, SessionError};
use crate::sharing::piece::{PeerAvailability, PeerId, PieceBitmap};
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub const DEFAULT_MAX_PEERS: usize = 64;
pub const DEFAULT_UPLOAD_SLOTS: usize = 8;
pub const DEFAULT_OPTIMISTIC_SLOTS: usize = 1;
pub const DEFAULT_SLOT_ROTATION: Duration = Duration::from_secs(30);
pub const DEFAULT_PEER_TIMEOUT: Duration = Duration::from_secs(30);
pub const DEFAULT_MAX_STRIKES: u32 = 3;
pub const DEFAULT_BAN_DURATION: Duration = Duration::from_secs(10 * 60);
pub const DEFAULT_MAX_REQUESTS_PER_PEER: usize = 16;
pub const MIN_QUALITY: i64 = -32;
pub const MAX_QUALITY: i64 = 128;

#[derive(Debug, Clone, Copy)]
pub struct PeerManagerConfig {
    pub max_peers: usize,
    pub upload_slots: usize,
    pub optimistic_slots: usize,
    pub slot_rotation: Duration,
    pub peer_timeout: Duration,
    pub max_strikes: u32,
    pub ban_duration: Duration,
    pub max_requests_per_peer: usize,
}

impl Default for PeerManagerConfig {
    fn default() -> Self {
        Self {
            max_peers: DEFAULT_MAX_PEERS,
            upload_slots: DEFAULT_UPLOAD_SLOTS,
            optimistic_slots: DEFAULT_OPTIMISTIC_SLOTS,
            slot_rotation: DEFAULT_SLOT_ROTATION,
            peer_timeout: DEFAULT_PEER_TIMEOUT,
            max_strikes: DEFAULT_MAX_STRIKES,
            ban_duration: DEFAULT_BAN_DURATION,
            max_requests_per_peer: DEFAULT_MAX_REQUESTS_PER_PEER,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerState {
    Connecting,
    Connected,
    Choked,
    Interested,
    Requesting,
    Banned,
    Closed,
}

#[derive(Debug, Clone)]
pub struct PeerRecord {
    pub id: PeerId,
    pub addr: SocketAddr,
    pub peer_key: [u8; 20],
    pub supports_extensions: bool,
    pub state: PeerState,
    pub availability: PieceBitmap,
    pub am_interested: bool,
    pub peer_interested: bool,
    pub am_choking: bool,
    pub peer_choking: bool,
    pub strikes: u32,
    pub banned_until: Option<Instant>,
    pub quality: i64,
    pub blocks_verified: u64,
    pub timeouts: u64,
    pub connected_at: Instant,
    pub last_block_at: Instant,
    in_flight: BTreeMap<(u32, u32), Instant>,
}

impl PeerRecord {
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    pub fn is_banned(&self, now: Instant) -> bool {
        self.banned_until.map(|until| now < until).unwrap_or(false)
    }

    pub fn has_piece(&self, index: u64) -> bool {
        self.availability.get(index)
    }

    pub fn has_any_missing(&self, present: &PieceBitmap) -> bool {
        for index in 0..self.availability.piece_count() {
            if self.availability.get(index) && !present.get(index) {
                return true;
            }
        }
        false
    }

    fn recompute_state(&mut self) {
        if matches!(self.state, PeerState::Closed) {
            return;
        }
        if self.banned_until.is_some() {
            self.state = PeerState::Banned;
        } else if self.peer_choking {
            self.state = PeerState::Choked;
        } else if self.am_interested && !self.in_flight.is_empty() {
            self.state = PeerState::Requesting;
        } else if self.am_interested {
            self.state = PeerState::Interested;
        } else {
            self.state = PeerState::Connected;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotChange {
    pub peer: PeerId,
    pub unchoked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerTimeout {
    pub peer: PeerId,
    pub strikes: u32,
    pub banned: bool,
}

pub struct PeerManager {
    config: PeerManagerConfig,
    peers: BTreeMap<PeerId, PeerRecord>,
    next_id: PeerId,
    selected: BTreeSet<PeerId>,
    last_rotation: Instant,
    rotation_cursor: usize,
}

impl PeerManager {
    pub fn new(config: PeerManagerConfig, now: Instant) -> Self {
        Self {
            config: PeerManagerConfig {
                max_peers: config.max_peers.max(1),
                ..config
            },
            peers: BTreeMap::new(),
            next_id: 1,
            selected: BTreeSet::new(),
            last_rotation: now,
            rotation_cursor: 0,
        }
    }

    pub fn config(&self) -> &PeerManagerConfig {
        &self.config
    }

    pub fn len(&self) -> usize {
        self.peers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }

    pub fn contains(&self, peer: PeerId) -> bool {
        self.peers.contains_key(&peer)
    }

    pub fn get(&self, peer: PeerId) -> Option<&PeerRecord> {
        self.peers.get(&peer)
    }

    pub fn peers(&self) -> impl Iterator<Item = &PeerRecord> {
        self.peers.values()
    }

    pub fn selected(&self) -> &BTreeSet<PeerId> {
        &self.selected
    }

    pub fn add_peer(
        &mut self,
        now: Instant,
        addr: SocketAddr,
        peer_key: [u8; 20],
        supports_extensions: bool,
        piece_count: u64,
    ) -> Result<PeerId> {
        if self.peers.len() >= self.config.max_peers {
            return Err(SessionError::PeerLimit);
        }
        if self
            .peers
            .values()
            .any(|peer| peer.addr == addr || peer.peer_key == peer_key)
        {
            return Err(SessionError::DuplicatePeer);
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let availability = PieceBitmap::new(piece_count)?;
        self.peers.insert(
            id,
            PeerRecord {
                id,
                addr,
                peer_key,
                supports_extensions,
                state: PeerState::Connected,
                availability,
                am_interested: false,
                peer_interested: false,
                am_choking: true,
                peer_choking: true,
                strikes: 0,
                banned_until: None,
                quality: 0,
                blocks_verified: 0,
                timeouts: 0,
                connected_at: now,
                last_block_at: now,
                in_flight: BTreeMap::new(),
            },
        );
        Ok(id)
    }

    pub fn remove_peer(&mut self, peer: PeerId) -> Option<PeerRecord> {
        self.selected.remove(&peer);
        self.peers.remove(&peer)
    }

    pub fn clear(&mut self, now: Instant) {
        self.peers.clear();
        self.selected.clear();
        self.last_rotation = now;
        self.rotation_cursor = 0;
    }

    pub fn set_bitfield(&mut self, peer: PeerId, bits: &[u8]) -> Result<Vec<u64>> {
        let record = self.peers.get(&peer).ok_or(SessionError::UnknownPeer)?;
        let piece_count = record.availability.piece_count();
        let bitmap = decode_bitfield(bits, piece_count)?;
        let record = self.peers.get_mut(&peer).ok_or(SessionError::UnknownPeer)?;
        record.availability = bitmap;
        Ok((0..piece_count)
            .filter(|index| record.availability.get(*index))
            .collect())
    }

    pub fn set_have(&mut self, peer: PeerId, piece: u32) -> Result<bool> {
        let record = self.peers.get_mut(&peer).ok_or(SessionError::UnknownPeer)?;
        if record.availability.get(piece as u64) {
            return Ok(false);
        }
        record.availability.set(piece as u64)?;
        Ok(true)
    }

    pub fn on_peer_choking(&mut self, peer: PeerId, choking: bool) -> Result<()> {
        let record = self.peers.get_mut(&peer).ok_or(SessionError::UnknownPeer)?;
        record.peer_choking = choking;
        record.recompute_state();
        Ok(())
    }

    pub fn on_peer_interested(&mut self, peer: PeerId, interested: bool) -> Result<()> {
        let record = self.peers.get_mut(&peer).ok_or(SessionError::UnknownPeer)?;
        record.peer_interested = interested;
        if !interested {
            record.am_choking = true;
            self.selected.remove(&peer);
        }
        record.recompute_state();
        Ok(())
    }

    pub fn set_interested(&mut self, peer: PeerId, interested: bool) -> Result<()> {
        let record = self.peers.get_mut(&peer).ok_or(SessionError::UnknownPeer)?;
        record.am_interested = interested;
        record.recompute_state();
        Ok(())
    }

    pub fn expire_bans(&mut self, now: Instant) {
        for peer in self.peers.values_mut() {
            if peer.banned_until.map(|until| now >= until).unwrap_or(false) {
                peer.banned_until = None;
                peer.strikes = 0;
                peer.recompute_state();
            }
        }
    }

    pub fn record_verified(&mut self, peer: PeerId, now: Instant) -> Result<()> {
        let record = self.peers.get_mut(&peer).ok_or(SessionError::UnknownPeer)?;
        record.quality = (record.quality + 1).min(MAX_QUALITY);
        record.blocks_verified = record.blocks_verified.saturating_add(1);
        record.last_block_at = now;
        Ok(())
    }

    pub fn record_timeout(&mut self, peer: PeerId, now: Instant) -> Result<PeerTimeout> {
        self.record_strike(peer, now, 2)
    }

    pub fn record_mismatch(&mut self, peer: PeerId, now: Instant) -> Result<PeerTimeout> {
        self.record_strike(peer, now, 4)
    }

    fn record_strike(&mut self, peer: PeerId, now: Instant, penalty: i64) -> Result<PeerTimeout> {
        let (strikes, banned) = {
            let record = self.peers.get_mut(&peer).ok_or(SessionError::UnknownPeer)?;
            record.strikes = record.strikes.saturating_add(1);
            record.timeouts = record.timeouts.saturating_add(1);
            record.quality = (record.quality - penalty).max(MIN_QUALITY);
            let banned = record.strikes >= self.config.max_strikes;
            if banned {
                record.banned_until = Some(now + self.config.ban_duration);
            }
            record.recompute_state();
            (record.strikes, banned)
        };
        if banned {
            self.selected.remove(&peer);
        }
        Ok(PeerTimeout {
            peer,
            strikes,
            banned,
        })
    }

    pub fn is_banned(&self, peer: PeerId, now: Instant) -> bool {
        self.peers
            .get(&peer)
            .map(|record| record.is_banned(now))
            .unwrap_or(false)
    }

    pub fn availability(&self, present: &PieceBitmap, now: Instant) -> Vec<PeerAvailability> {
        let mut candidates: Vec<(&PeerRecord, i64)> = self
            .peers
            .values()
            .filter(|peer| {
                !peer.is_banned(now)
                    && !peer.peer_choking
                    && !matches!(peer.state, PeerState::Connecting | PeerState::Closed)
                    && peer.quality >= MIN_QUALITY
                    && peer.has_any_missing(present)
            })
            .map(|peer| (peer, peer.quality))
            .collect();
        candidates.sort_by(|left, right| {
            right
                .1
                .cmp(&left.1)
                .then_with(|| left.0.id.cmp(&right.0.id))
        });
        candidates
            .into_iter()
            .map(|(peer, _)| PeerAvailability {
                peer: peer.id,
                pieces: peer.availability.clone(),
            })
            .collect()
    }

    pub fn select_upload_slots(&mut self, now: Instant) -> Vec<SlotChange> {
        self.expire_bans(now);
        let previous = self.selected.clone();
        if now.saturating_duration_since(self.last_rotation) >= self.config.slot_rotation {
            self.last_rotation = now;
            self.rotation_cursor = self.rotation_cursor.wrapping_add(1);
            self.selected.clear();
        }

        let mut candidates: Vec<PeerId> = self
            .peers
            .values()
            .filter(|peer| {
                peer.peer_interested
                    && !peer.is_banned(now)
                    && !matches!(peer.state, PeerState::Connecting | PeerState::Closed)
            })
            .map(|peer| peer.id)
            .collect();
        candidates.sort_by(|left, right| {
            let left_quality = self.peers.get(left).map(|peer| peer.quality).unwrap_or(0);
            let right_quality = self.peers.get(right).map(|peer| peer.quality).unwrap_or(0);
            right_quality
                .cmp(&left_quality)
                .then_with(|| left.cmp(right))
        });

        let mut next = BTreeSet::new();
        if !candidates.is_empty() {
            let shift = self.rotation_cursor % candidates.len();
            let mut ordered = candidates.clone();
            ordered.rotate_left(shift);
            for peer in ordered
                .iter()
                .take(self.config.upload_slots.min(ordered.len()))
            {
                next.insert(*peer);
            }
            if self.config.optimistic_slots > 0 {
                let remaining: Vec<PeerId> = ordered
                    .iter()
                    .copied()
                    .filter(|peer| !next.contains(peer))
                    .collect();
                for peer in remaining
                    .iter()
                    .take(self.config.optimistic_slots.min(remaining.len()))
                {
                    next.insert(*peer);
                }
            }
        }
        self.selected = next;
        for peer in self.peers.values_mut() {
            peer.am_choking = !self.selected.contains(&peer.id);
            peer.recompute_state();
        }
        let mut changes = Vec::new();
        let mut touched: BTreeSet<PeerId> = previous.iter().copied().collect();
        touched.extend(self.selected.iter().copied());
        for peer in touched {
            let was = previous.contains(&peer);
            let now_unchoked = self.selected.contains(&peer);
            if was != now_unchoked {
                changes.push(SlotChange {
                    peer,
                    unchoked: now_unchoked,
                });
            }
        }
        changes
    }

    pub fn track_request(
        &mut self,
        peer: PeerId,
        piece: u32,
        begin: u32,
        now: Instant,
    ) -> Result<bool> {
        let record = self.peers.get_mut(&peer).ok_or(SessionError::UnknownPeer)?;
        if record.in_flight.len() >= self.config.max_requests_per_peer {
            return Ok(false);
        }
        record.in_flight.insert((piece, begin), now);
        record.recompute_state();
        Ok(true)
    }

    pub fn complete_request(&mut self, peer: PeerId, piece: u32, begin: u32, now: Instant) -> bool {
        let Some(record) = self.peers.get_mut(&peer) else {
            return false;
        };
        let removed = record.in_flight.remove(&(piece, begin)).is_some();
        if removed {
            record.last_block_at = now;
            record.recompute_state();
        }
        removed
    }

    pub fn release_requests(&mut self, peer: PeerId) -> Vec<(u32, u32)> {
        let Some(record) = self.peers.get_mut(&peer) else {
            return Vec::new();
        };
        let requests = record.in_flight.keys().copied().collect();
        record.in_flight.clear();
        record.recompute_state();
        requests
    }

    pub fn expire_requests(&mut self, now: Instant) -> Vec<PeerId> {
        let timeout = self.config.peer_timeout;
        let mut expired = Vec::new();
        for peer in self.peers.values_mut() {
            let stale = peer
                .in_flight
                .values()
                .any(|started| now.saturating_duration_since(*started) >= timeout);
            if stale {
                peer.in_flight.clear();
                peer.recompute_state();
                expired.push(peer.id);
            }
        }
        expired.sort_unstable();
        expired
    }

    pub fn pending_requests(&self, peer: PeerId) -> Vec<(u32, u32)> {
        self.peers
            .get(&peer)
            .map(|record| record.in_flight.keys().copied().collect())
            .unwrap_or_default()
    }
}

pub fn encode_bitfield(bitmap: &PieceBitmap) -> Vec<u8> {
    let len = bitmap.piece_count().div_ceil(8) as usize;
    let mut bytes = vec![0u8; len];
    for index in 0..bitmap.piece_count() {
        if bitmap.get(index) {
            let byte = (index / 8) as usize;
            let bit = 7 - (index % 8) as u8;
            bytes[byte] |= 1 << bit;
        }
    }
    bytes
}

pub fn decode_bitfield(bits: &[u8], piece_count: u64) -> Result<PieceBitmap> {
    let expected = piece_count.div_ceil(8) as usize;
    if bits.len() != expected {
        return Err(SessionError::InvalidBitfield {
            expected,
            actual: bits.len(),
        });
    }
    let mut bitmap = PieceBitmap::new(piece_count)?;
    for index in 0..piece_count {
        let byte = (index / 8) as usize;
        let bit = 7 - (index % 8) as u8;
        if bits[byte] & (1 << bit) != 0 {
            bitmap.set(index)?;
        }
    }
    Ok(bitmap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::piece::PieceBitmap;

    fn addr(last: u8) -> SocketAddr {
        format!("127.0.0.1:{}", 7000 + last as u16).parse().unwrap()
    }

    fn key(byte: u8) -> [u8; 20] {
        [byte; 20]
    }

    fn manager(config: PeerManagerConfig) -> PeerManager {
        PeerManager::new(config, Instant::now())
    }

    fn test_config() -> PeerManagerConfig {
        PeerManagerConfig {
            upload_slots: 1,
            optimistic_slots: 0,
            max_peers: 8,
            ..PeerManagerConfig::default()
        }
    }

    #[test]
    fn bitfield_uses_most_significant_bit_first() {
        let mut bitmap = PieceBitmap::new(10).unwrap();
        bitmap.set(0).unwrap();
        bitmap.set(1).unwrap();
        bitmap.set(9).unwrap();
        let encoded = encode_bitfield(&bitmap);
        assert_eq!(encoded, vec![0b1100_0000, 0b0100_0000]);
        let decoded = decode_bitfield(&encoded, 10).unwrap();
        assert_eq!(decoded.as_bytes(), bitmap.as_bytes());
        assert!(matches!(
            decode_bitfield(&encoded, 20),
            Err(SessionError::InvalidBitfield { .. })
        ));
    }

    #[test]
    fn peers_are_duplicate_and_cap_bounded() {
        let now = Instant::now();
        let mut manager = manager(PeerManagerConfig {
            max_peers: 2,
            ..test_config()
        });
        manager.add_peer(now, addr(1), key(1), false, 4).unwrap();
        assert!(matches!(
            manager.add_peer(now, addr(1), key(9), false, 4),
            Err(SessionError::DuplicatePeer)
        ));
        manager.add_peer(now, addr(2), key(2), false, 4).unwrap();
        assert!(matches!(
            manager.add_peer(now, addr(3), key(3), false, 4),
            Err(SessionError::PeerLimit)
        ));
        assert_eq!(manager.len(), 2);
    }

    #[test]
    fn have_and_bitfield_update_availability() {
        let now = Instant::now();
        let mut manager = manager(test_config());
        let peer = manager.add_peer(now, addr(1), key(1), false, 8).unwrap();
        assert!(manager.set_have(peer, 3).unwrap());
        assert!(!manager.set_have(peer, 3).unwrap());
        let bits = vec![0b1000_0000];
        manager.set_bitfield(peer, &bits).unwrap();
        assert!(manager.get(peer).unwrap().has_piece(0));
        assert!(!manager.get(peer).unwrap().has_piece(3));
    }

    #[test]
    fn upload_slots_rotate_and_keep_one_optimistic_peer() {
        let now = Instant::now();
        let mut config = test_config();
        config.upload_slots = 1;
        config.optimistic_slots = 1;
        config.slot_rotation = Duration::from_secs(30);
        let mut manager = manager(config);
        let first = manager.add_peer(now, addr(1), key(1), false, 4).unwrap();
        let second = manager.add_peer(now, addr(2), key(2), false, 4).unwrap();
        let third = manager.add_peer(now, addr(3), key(3), false, 4).unwrap();
        for peer in [first, second, third] {
            manager.on_peer_interested(peer, true).unwrap();
        }
        let changes = manager.select_upload_slots(now);
        assert_eq!(manager.selected().len(), 2);
        assert_eq!(changes.len(), 2);
        assert!(changes.iter().all(|change| change.unchoked));

        let rotated = manager.select_upload_slots(now + Duration::from_secs(31));
        assert!(!rotated.is_empty());
        assert_eq!(manager.selected().len(), 2);
        assert!(manager.selected().contains(&second));
        assert!(manager.selected().contains(&third));
        assert!(!manager.selected().contains(&first));
    }

    #[test]
    fn choke_and_unchoke_track_peer_state() {
        let now = Instant::now();
        let mut manager = manager(test_config());
        let peer = manager.add_peer(now, addr(1), key(1), false, 4).unwrap();
        assert_eq!(manager.get(peer).unwrap().state, PeerState::Connected);
        manager.on_peer_interested(peer, true).unwrap();
        manager.on_peer_choking(peer, false).unwrap();
        manager.set_interested(peer, true).unwrap();
        manager.track_request(peer, 0, 0, now).unwrap();
        assert_eq!(manager.get(peer).unwrap().state, PeerState::Requesting);
        manager.complete_request(peer, 0, 0, now);
        manager.on_peer_choking(peer, true).unwrap();
        assert_eq!(manager.get(peer).unwrap().state, PeerState::Choked);
    }

    #[test]
    fn request_caps_and_expiry_are_bounded() {
        let now = Instant::now();
        let mut config = test_config();
        config.max_requests_per_peer = 2;
        config.peer_timeout = Duration::from_secs(5);
        let mut manager = manager(config);
        let peer = manager.add_peer(now, addr(1), key(1), false, 4).unwrap();
        manager.track_request(peer, 0, 0, now).unwrap();
        manager.track_request(peer, 0, 2, now).unwrap();
        assert!(!manager.track_request(peer, 0, 4, now).unwrap());
        assert!(manager
            .expire_requests(now + Duration::from_secs(4))
            .is_empty());
        assert_eq!(
            manager.expire_requests(now + Duration::from_secs(6)),
            vec![peer]
        );
        assert_eq!(manager.pending_requests(peer), vec![]);
    }

    #[test]
    fn strikes_ban_for_the_configured_duration() {
        let now = Instant::now();
        let mut config = test_config();
        config.max_strikes = 3;
        config.ban_duration = Duration::from_secs(600);
        let mut manager = manager(config);
        let peer = manager.add_peer(now, addr(1), key(1), false, 4).unwrap();
        assert!(!manager.record_timeout(peer, now).unwrap().banned);
        assert!(
            !manager
                .record_mismatch(peer, now + Duration::from_secs(1))
                .unwrap()
                .banned
        );
        let banned = manager
            .record_timeout(peer, now + Duration::from_secs(2))
            .unwrap();
        assert!(banned.banned);
        assert_eq!(banned.strikes, 3);
        assert!(manager.is_banned(peer, now + Duration::from_secs(3)));
        assert!(manager.is_banned(peer, now + Duration::from_secs(601)));
        assert!(!manager.is_banned(peer, now + Duration::from_secs(602)));
        manager.expire_bans(now + Duration::from_secs(602));
        assert_eq!(manager.get(peer).unwrap().strikes, 0);
    }

    #[test]
    fn quality_orders_candidates_and_release_drops_requests() {
        let now = Instant::now();
        let mut manager = manager(test_config());
        let slow = manager.add_peer(now, addr(1), key(1), false, 4).unwrap();
        let fast = manager.add_peer(now, addr(2), key(2), false, 4).unwrap();
        manager.on_peer_choking(slow, false).unwrap();
        manager.on_peer_choking(fast, false).unwrap();
        manager.set_bitfield(slow, &[0b1100_0000]).unwrap();
        manager.set_bitfield(fast, &[0b1100_0000]).unwrap();
        for _ in 0..3 {
            manager.record_verified(fast, now).unwrap();
        }
        let mut present = PieceBitmap::new(4).unwrap();
        present.set(0).unwrap();
        let available = manager.availability(&present, now);
        assert_eq!(available.len(), 2);
        assert_eq!(available[0].peer, fast);
        manager.track_request(slow, 1, 0, now).unwrap();
        manager.track_request(slow, 1, 2, now).unwrap();
        assert_eq!(manager.release_requests(slow).len(), 2);
        assert_eq!(manager.pending_requests(slow), vec![]);
    }

    #[test]
    fn availability_skips_banned_choked_and_complete_peers() {
        let now = Instant::now();
        let mut config = test_config();
        config.max_strikes = 1;
        let mut manager = manager(config);
        let peer = manager.add_peer(now, addr(1), key(1), false, 4).unwrap();
        manager.set_bitfield(peer, &[0b1000_0000]).unwrap();
        let mut present = PieceBitmap::new(4).unwrap();
        assert!(manager.availability(&present, now).is_empty());
        manager.on_peer_choking(peer, false).unwrap();
        assert_eq!(manager.availability(&present, now).len(), 1);
        present.set(0).unwrap();
        assert!(manager.availability(&present, now).is_empty());
        present.clear(0).unwrap();
        manager.record_timeout(peer, now).unwrap();
        assert!(manager.availability(&present, now).is_empty());
    }
}
