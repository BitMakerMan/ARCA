use super::{PieceBitmap, PieceError, PieceMap, Result};
use crate::sharing::transport::wire::MAX_BLOCK_SIZE;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub type PeerId = u64;

pub const DEFAULT_MAX_REQUESTS_PER_PEER: usize = 16;
pub const DEFAULT_MAX_REQUESTS_GLOBAL: usize = 64;
pub const DEFAULT_ENDGAME_PIECES: u64 = 4;
pub const DEFAULT_ENDGAME_DUPLICATES: u32 = 2;
pub const DEFAULT_ENDGAME_DEADLINE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockRequest {
    pub index: u32,
    pub begin: u32,
    pub length: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScheduledRequest {
    pub peer: PeerId,
    pub request: BlockRequest,
}

#[derive(Debug, Clone)]
pub struct PeerAvailability {
    pub peer: PeerId,
    pub pieces: PieceBitmap,
}

impl PeerAvailability {
    pub fn new(peer: PeerId, piece_count: u64) -> Result<Self> {
        Ok(Self {
            peer,
            pieces: PieceBitmap::new(piece_count)?,
        })
    }

    pub fn has(&self, index: u64) -> bool {
        self.pieces.get(index)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SchedulerConfig {
    pub block_size: u32,
    pub max_requests_per_peer: usize,
    pub max_requests_global: usize,
    pub endgame_pieces: u64,
    pub endgame_duplicates: u32,
    pub endgame_deadline: Duration,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            block_size: MAX_BLOCK_SIZE as u32,
            max_requests_per_peer: DEFAULT_MAX_REQUESTS_PER_PEER,
            max_requests_global: DEFAULT_MAX_REQUESTS_GLOBAL,
            endgame_pieces: DEFAULT_ENDGAME_PIECES,
            endgame_duplicates: DEFAULT_ENDGAME_DUPLICATES,
            endgame_deadline: DEFAULT_ENDGAME_DEADLINE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct BlockKey {
    piece: u32,
    begin: u32,
}

pub struct Scheduler {
    config: SchedulerConfig,
    map: PieceMap,
    requests: HashMap<BlockKey, Vec<PeerId>>,
    per_peer: HashMap<PeerId, usize>,
    global: usize,
    endgame_start: Option<Instant>,
}

impl Scheduler {
    pub fn new(config: SchedulerConfig, map: &PieceMap) -> Result<Self> {
        if config.block_size == 0 {
            return Err(PieceError::InvalidBlockSize);
        }
        if map.piece_count() > u32::MAX as u64 {
            return Err(PieceError::TooManyPieces(map.piece_count()));
        }
        Ok(Self {
            config,
            map: map.clone(),
            requests: HashMap::new(),
            per_peer: HashMap::new(),
            global: 0,
            endgame_start: None,
        })
    }

    pub fn config(&self) -> &SchedulerConfig {
        &self.config
    }

    pub fn global_in_flight(&self) -> usize {
        self.global
    }

    pub fn peer_in_flight(&self, peer: PeerId) -> usize {
        self.per_peer.get(&peer).copied().unwrap_or(0)
    }

    pub fn endgame_started(&self) -> Option<Instant> {
        self.endgame_start
    }

    pub fn next_requests(
        &mut self,
        present: &PieceBitmap,
        peers: &[PeerAvailability],
        now: Instant,
    ) -> Result<Vec<ScheduledRequest>> {
        if present.piece_count() != self.map.piece_count() {
            return Err(PieceError::PieceCountMismatch {
                expected: self.map.piece_count(),
                actual: present.piece_count() as usize,
            });
        }
        for peer in peers {
            if peer.pieces.piece_count() != self.map.piece_count() {
                return Err(PieceError::PieceCountMismatch {
                    expected: self.map.piece_count(),
                    actual: peer.pieces.piece_count() as usize,
                });
            }
        }
        let missing = present.missing_count();
        if missing == 0 {
            self.endgame_start = None;
            return Ok(Vec::new());
        }
        let endgame_due = missing <= self.config.endgame_pieces;
        if endgame_due {
            if self.endgame_start.is_none() {
                self.endgame_start = Some(now);
            }
        } else {
            self.endgame_start = None;
        }
        let endgame_active = self
            .endgame_start
            .map(|start| now.saturating_duration_since(start) < self.config.endgame_deadline)
            .unwrap_or(false);

        let mut candidates: Vec<(u64, usize)> = Vec::new();
        for index in 0..self.map.piece_count() {
            if present.get(index) {
                continue;
            }
            let available = peers.iter().filter(|peer| peer.has(index)).count();
            if available > 0 {
                candidates.push((index, available));
            }
        }
        candidates.sort_by_key(|(index, available)| (*available, *index));

        let mut peer_order: Vec<&PeerAvailability> = peers.iter().collect();
        peer_order.sort_by_key(|peer| self.peer_in_flight(peer.peer));

        let mut out = Vec::new();
        'pieces: for (piece_index, _) in candidates {
            if self.global >= self.config.max_requests_global {
                break;
            }
            let piece = piece_index as u32;
            let block_count = self.map.block_count(piece_index, self.config.block_size)?;
            for block_index in 0..block_count {
                let begin = block_index * self.config.block_size;
                let length =
                    self.map
                        .block_len(piece_index, block_index, self.config.block_size)?;
                let key = BlockKey { piece, begin };
                let existing = self.requests.get(&key).map_or(0, Vec::len);
                let allowed = if endgame_active {
                    1 + self.config.endgame_duplicates as usize
                } else {
                    1
                };
                if existing >= allowed {
                    continue;
                }
                if existing > 0 && !endgame_active {
                    continue;
                }
                for peer in &peer_order {
                    if self.global >= self.config.max_requests_global {
                        break 'pieces;
                    }
                    if !peer.has(piece_index) {
                        continue;
                    }
                    let assigned = self
                        .requests
                        .get(&key)
                        .map(|list| list.contains(&peer.peer))
                        .unwrap_or(false);
                    if assigned {
                        continue;
                    }
                    if self.peer_in_flight(peer.peer) >= self.config.max_requests_per_peer {
                        continue;
                    }
                    self.requests.entry(key).or_default().push(peer.peer);
                    *self.per_peer.entry(peer.peer).or_insert(0) += 1;
                    self.global += 1;
                    out.push(ScheduledRequest {
                        peer: peer.peer,
                        request: BlockRequest {
                            index: piece,
                            begin,
                            length,
                        },
                    });
                    let count = self.requests.get(&key).map_or(0, Vec::len);
                    if count >= allowed {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn block_received(
        &mut self,
        piece: u32,
        begin: u32,
        from: PeerId,
    ) -> Vec<ScheduledRequest> {
        let key = BlockKey { piece, begin };
        let assigned = self
            .requests
            .get(&key)
            .map(|assignments| assignments.contains(&from))
            .unwrap_or(false);
        if !assigned {
            return Vec::new();
        }
        let assignments = match self.requests.remove(&key) {
            Some(assignments) => assignments,
            None => return Vec::new(),
        };
        let length = self.block_length(piece, begin).unwrap_or(0);
        let mut cancels = Vec::new();
        for peer in assignments {
            self.decrement_peer(peer, 1);
            if peer != from {
                cancels.push(ScheduledRequest {
                    peer,
                    request: BlockRequest {
                        index: piece,
                        begin,
                        length,
                    },
                });
            }
        }
        cancels
    }

    pub fn clear_piece(&mut self, piece: u32) -> Vec<ScheduledRequest> {
        let keys: Vec<BlockKey> = self
            .requests
            .keys()
            .filter(|key| key.piece == piece)
            .copied()
            .collect();
        let mut cleared = Vec::new();
        for key in keys {
            if let Some(assignments) = self.requests.remove(&key) {
                let length = self.block_length(key.piece, key.begin).unwrap_or(0);
                for peer in assignments {
                    self.decrement_peer(peer, 1);
                    cleared.push(ScheduledRequest {
                        peer,
                        request: BlockRequest {
                            index: key.piece,
                            begin: key.begin,
                            length,
                        },
                    });
                }
            }
        }
        cleared
    }

    pub fn release_peer(&mut self, peer: PeerId) -> Vec<BlockRequest> {
        let keys: Vec<BlockKey> = self
            .requests
            .iter()
            .filter(|(_, assignments)| assignments.contains(&peer))
            .map(|(key, _)| *key)
            .collect();
        let mut requeued = Vec::new();
        for key in keys {
            let mut assignments = match self.requests.remove(&key) {
                Some(assignments) => assignments,
                None => continue,
            };
            let before = assignments.len();
            assignments.retain(|assigned| *assigned != peer);
            let removed = before - assignments.len();
            if removed > 0 {
                self.decrement_peer(peer, removed);
                let length = self.block_length(key.piece, key.begin).unwrap_or(0);
                requeued.push(BlockRequest {
                    index: key.piece,
                    begin: key.begin,
                    length,
                });
            }
            if !assignments.is_empty() {
                self.requests.insert(key, assignments);
            }
        }
        requeued
    }

    pub fn reset(&mut self) {
        self.requests.clear();
        self.per_peer.clear();
        self.global = 0;
        self.endgame_start = None;
    }

    fn block_length(&self, piece: u32, begin: u32) -> Option<u32> {
        if self.config.block_size == 0 || !begin.is_multiple_of(self.config.block_size) {
            return None;
        }
        let block_index = begin / self.config.block_size;
        self.map
            .block_len(piece as u64, block_index, self.config.block_size)
            .ok()
    }

    fn decrement_peer(&mut self, peer: PeerId, count: usize) {
        if count == 0 {
            return;
        }
        if let Some(value) = self.per_peer.get_mut(&peer) {
            *value = value.saturating_sub(count);
            if *value == 0 {
                self.per_peer.remove(&peer);
            }
        }
        self.global = self.global.saturating_sub(count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metainfo::{piece_count, CanonicalFile, CanonicalLayout, Metainfo, PROTOCOL_V1};

    fn test_map(total: u64, piece_size: u32) -> PieceMap {
        let layout = CanonicalLayout {
            files: vec![CanonicalFile {
                path: "f".to_string(),
                size: total,
            }],
            total_bytes: total,
        };
        let pieces = piece_count(total, piece_size) as usize;
        let metainfo = Metainfo {
            piece_size,
            pieces: (0..pieces).map(|_| "00".repeat(20)).collect(),
            protocol: PROTOCOL_V1.to_string(),
        };
        PieceMap::new(layout, &metainfo).unwrap()
    }

    fn config(block_size: u32, per_peer: usize, global: usize) -> SchedulerConfig {
        SchedulerConfig {
            block_size,
            max_requests_per_peer: per_peer,
            max_requests_global: global,
            ..SchedulerConfig::default()
        }
    }

    fn present(piece_count: u64, has: &[u64]) -> PieceBitmap {
        let mut bitmap = PieceBitmap::new(piece_count).unwrap();
        for index in has {
            bitmap.set(*index).unwrap();
        }
        bitmap
    }

    fn peer(peer: PeerId, piece_count: u64, has: &[u64]) -> PeerAvailability {
        let mut availability = PeerAvailability::new(peer, piece_count).unwrap();
        for index in has {
            availability.pieces.set(*index).unwrap();
        }
        availability
    }

    #[test]
    fn rarest_first_chooses_the_least_available_piece() {
        let map = test_map(12, 4);
        let mut scheduler = Scheduler::new(config(4, 16, 1), &map).unwrap();
        let present = present(3, &[]);
        let peers = vec![
            peer(1, 3, &[0, 1, 2]),
            peer(2, 3, &[0, 2]),
            peer(3, 3, &[2]),
        ];
        let requests = scheduler
            .next_requests(&present, &peers, Instant::now())
            .unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].request.index, 1);
        assert_eq!(requests[0].peer, 1);
    }

    #[test]
    fn input_peer_order_is_preserved_for_equal_in_flight() {
        let map = test_map(2, 2);
        let mut scheduler = Scheduler::new(config(2, 16, 1), &map).unwrap();
        let present = present(1, &[]);
        let peers = vec![peer(3, 1, &[0]), peer(2, 1, &[0]), peer(1, 1, &[0])];
        let requests = scheduler
            .next_requests(&present, &peers, Instant::now())
            .unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].peer, 3);
    }

    #[test]
    fn global_and_per_peer_in_flight_bounds_hold() {
        let map = test_map(16, 2);
        let mut scheduler = Scheduler::new(config(2, 2, 100), &map).unwrap();
        let present = present(8, &[]);
        let peers = vec![
            peer(1, 8, &[0, 1, 2, 3, 4, 5, 6, 7]),
            peer(2, 8, &[0, 1, 2, 3, 4, 5, 6, 7]),
        ];
        let requests = scheduler
            .next_requests(&present, &peers, Instant::now())
            .unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(scheduler.peer_in_flight(1), 2);
        assert_eq!(scheduler.peer_in_flight(2), 2);
        assert_eq!(scheduler.global_in_flight(), 4);

        let map = test_map(16, 2);
        let mut scheduler = Scheduler::new(config(2, 16, 3), &map).unwrap();
        let requests = scheduler
            .next_requests(&present, &peers, Instant::now())
            .unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(scheduler.global_in_flight(), 3);
        assert!(scheduler
            .next_requests(&present, &peers, Instant::now())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn endgame_adds_at_most_two_duplicates_and_cancels_them() {
        let map = test_map(16, 2);
        let mut narrow = config(2, 16, 4);
        narrow.endgame_duplicates = 0;
        let mut scheduler = Scheduler::new(narrow, &map).unwrap();
        let now = Instant::now();
        let missing = present(8, &[0, 1, 2, 3]);
        let peers = vec![
            peer(1, 8, &[4, 5, 6, 7]),
            peer(2, 8, &[4, 5, 6, 7]),
            peer(3, 8, &[4, 5, 6, 7]),
        ];
        let first = scheduler.next_requests(&missing, &peers, now).unwrap();
        assert_eq!(first.len(), 4);
        assert_eq!(scheduler.global_in_flight(), 4);

        let mut wide = config(2, 16, 100);
        wide.endgame_deadline = DEFAULT_ENDGAME_DEADLINE;
        scheduler.config = wide;
        let duplicates = scheduler
            .next_requests(&missing, &peers, now + Duration::from_secs(1))
            .unwrap();
        assert_eq!(duplicates.len(), 8);
        assert_eq!(scheduler.global_in_flight(), 12);
        let third = scheduler
            .next_requests(&missing, &peers, now + Duration::from_secs(2))
            .unwrap();
        assert!(third.is_empty());

        let cancels = scheduler.block_received(4, 0, 1);
        assert_eq!(cancels.len(), 2);
        assert_eq!(scheduler.global_in_flight(), 9);
        assert!(cancels.iter().all(|cancel| cancel.peer != 1));
        assert!(cancels
            .iter()
            .all(|cancel| cancel.request.index == 4 && cancel.request.begin == 0));
    }

    #[test]
    fn endgame_tail_deadline_stops_new_duplicates() {
        let map = test_map(16, 2);
        let mut narrow = config(2, 16, 4);
        narrow.endgame_duplicates = 0;
        let mut scheduler = Scheduler::new(narrow, &map).unwrap();
        let now = Instant::now();
        let missing = present(8, &[0, 1, 2, 3]);
        let peers = vec![
            peer(1, 8, &[4, 5, 6, 7]),
            peer(2, 8, &[4, 5, 6, 7]),
            peer(3, 8, &[4, 5, 6, 7]),
        ];
        assert_eq!(
            scheduler
                .next_requests(&missing, &peers, now)
                .unwrap()
                .len(),
            4
        );
        let mut wide = config(2, 16, 100);
        wide.endgame_deadline = DEFAULT_ENDGAME_DEADLINE;
        scheduler.config = wide;
        let late = scheduler
            .next_requests(&missing, &peers, now + Duration::from_secs(16))
            .unwrap();
        assert!(late.is_empty());
        assert_eq!(scheduler.global_in_flight(), 4);
    }

    #[test]
    fn clear_piece_releases_its_tracked_requests() {
        let map = test_map(8, 8);
        let mut scheduler = Scheduler::new(config(2, 16, 8), &map).unwrap();
        let now = Instant::now();
        let missing = present(1, &[]);
        let peers = vec![peer(1, 1, &[0])];
        let requests = scheduler.next_requests(&missing, &peers, now).unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(scheduler.global_in_flight(), 4);
        assert_eq!(scheduler.peer_in_flight(1), 4);

        let cleared = scheduler.clear_piece(0);
        assert_eq!(cleared.len(), 4);
        assert!(cleared.iter().all(|item| item.request.index == 0));
        assert_eq!(scheduler.global_in_flight(), 0);
        assert_eq!(scheduler.peer_in_flight(1), 0);
    }

    #[test]
    fn endgame_starts_only_when_the_tail_is_near() {
        let map = test_map(20, 2);
        let mut scheduler = Scheduler::new(config(2, 16, 8), &map).unwrap();
        let now = Instant::now();
        let missing_six = present(10, &[0, 1, 2, 3]);
        let peers = vec![
            peer(1, 10, &[4, 5, 6, 7, 8, 9]),
            peer(2, 10, &[4, 5, 6, 7, 8, 9]),
            peer(3, 10, &[4, 5, 6, 7, 8, 9]),
        ];
        let first = scheduler.next_requests(&missing_six, &peers, now).unwrap();
        assert_eq!(first.len(), 6);
        assert!(scheduler.endgame_started().is_none());

        let missing_four = present(10, &[0, 1, 2, 3, 4, 5]);
        scheduler.clear_piece(4);
        scheduler.clear_piece(5);
        let mut wide = config(2, 16, 100);
        wide.endgame_deadline = DEFAULT_ENDGAME_DEADLINE;
        scheduler.config = wide;
        let duplicates = scheduler
            .next_requests(&missing_four, &peers, now + Duration::from_secs(1))
            .unwrap();
        assert!(scheduler.endgame_started().is_some());
        assert_eq!(duplicates.len(), 8);
    }

    #[test]
    fn completion_clears_endgame_and_requests() {
        let map = test_map(8, 2);
        let mut scheduler = Scheduler::new(config(2, 16, 100), &map).unwrap();
        let now = Instant::now();
        let missing = present(4, &[]);
        let peers = vec![peer(1, 4, &[0, 1, 2, 3])];
        assert_eq!(
            scheduler
                .next_requests(&missing, &peers, now)
                .unwrap()
                .len(),
            4
        );
        let complete = present(4, &[0, 1, 2, 3]);
        let requests = scheduler
            .next_requests(&complete, &peers, now + Duration::from_secs(1))
            .unwrap();
        assert!(requests.is_empty());
        assert!(scheduler.endgame_started().is_none());
    }

    #[test]
    fn releasing_a_peer_requeues_its_blocks() {
        let map = test_map(8, 2);
        let mut limited = config(2, 16, 100);
        limited.endgame_pieces = 0;
        let mut scheduler = Scheduler::new(limited, &map).unwrap();
        let now = Instant::now();
        let missing = present(4, &[]);
        let peers = vec![peer(1, 4, &[0, 1, 2, 3]), peer(2, 4, &[0, 1, 2, 3])];
        let requests = scheduler.next_requests(&missing, &peers, now).unwrap();
        assert_eq!(requests.len(), 4);
        let requeued = scheduler.release_peer(1);
        assert_eq!(requeued.len(), 4);
        assert_eq!(scheduler.peer_in_flight(1), 0);
        assert_eq!(scheduler.global_in_flight(), 0);
        let second = scheduler
            .next_requests(&missing, &peers, now + Duration::from_secs(1))
            .unwrap();
        assert_eq!(second.len(), 4);
    }

    #[test]
    fn unsolicited_blocks_do_not_clear_assignments() {
        let map = test_map(8, 2);
        let mut limited = config(2, 16, 100);
        limited.endgame_pieces = 0;
        let mut scheduler = Scheduler::new(limited, &map).unwrap();
        let now = Instant::now();
        let missing = present(4, &[]);
        let peers = vec![peer(1, 4, &[0, 1, 2, 3])];
        assert_eq!(
            scheduler
                .next_requests(&missing, &peers, now)
                .unwrap()
                .len(),
            4
        );
        assert!(scheduler.block_received(0, 0, 99).is_empty());
        assert_eq!(scheduler.global_in_flight(), 4);
        assert_eq!(scheduler.block_received(0, 0, 1).len(), 0);
        assert_eq!(scheduler.global_in_flight(), 3);
    }

    #[test]
    fn bitmap_shape_mismatches_are_rejected() {
        let map = test_map(8, 2);
        let mut scheduler = Scheduler::new(config(2, 16, 10), &map).unwrap();
        let wrong = present(3, &[]);
        let peers = vec![peer(1, 4, &[0])];
        assert!(matches!(
            scheduler.next_requests(&wrong, &peers, Instant::now()),
            Err(PieceError::PieceCountMismatch { .. })
        ));
    }
}
