#![allow(dead_code, unused_imports)]

pub mod bitmap;
pub mod mapping;
pub mod scheduler;
pub mod store;

pub use bitmap::{PieceBitmap, ResumeBitmap, ResumeOutcome, RESUME_VERSION};
pub use mapping::{resolve_file, resolve_item_root, FileSpan, PieceMap};
pub use scheduler::{
    BlockRequest, PeerAvailability, PeerId, ScheduledRequest, Scheduler, SchedulerConfig,
    DEFAULT_ENDGAME_DEADLINE, DEFAULT_ENDGAME_DUPLICATES, DEFAULT_ENDGAME_PIECES,
    DEFAULT_MAX_REQUESTS_GLOBAL, DEFAULT_MAX_REQUESTS_PER_PEER,
};
pub use store::{PieceOutcome, PieceStore, StoreConfig, StoreStats};

use std::fmt;
use std::io;

#[derive(Debug)]
pub enum PieceError {
    InvalidPieceSize,
    InvalidBlockSize,
    PieceCountMismatch { expected: u64, actual: usize },
    TooManyPieces(u64),
    InvalidRoot(String),
    UnsupportedProtocol(String),
    IndexOutOfRange(u64),
    BlockRange { piece: u32, begin: u32, length: u32 },
    BlockAlignment(u32),
    BlockLength { expected: usize, actual: usize },
    AlreadyPresent(u32),
    NotAssembled(u32),
    IncompletePiece(u32),
    StorageLimit,
    NotPresent(u32),
    UnsafePath(String),
    BitmapCorrupt(String),
    BitmapVersion(u16),
    BitmapShape { expected: usize, actual: usize },
    InvalidItemId,
    Io(io::Error),
}

pub type Result<T> = std::result::Result<T, PieceError>;

impl PieceError {
    /// True when the error is caused by peer-supplied geometry (a malformed
    /// index, offset or block length) rather than by local storage. Peer
    /// faults must only disconnect that peer, not fail the whole session.
    pub fn is_peer_fault(&self) -> bool {
        matches!(
            self,
            Self::IndexOutOfRange(_)
                | Self::BlockRange { .. }
                | Self::BlockAlignment(_)
                | Self::BlockLength { .. }
        )
    }
}

impl fmt::Display for PieceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPieceSize => write!(f, "piece size must be non-zero"),
            Self::InvalidBlockSize => write!(f, "block size must be non-zero"),
            Self::PieceCountMismatch { expected, actual } => {
                write!(
                    f,
                    "piece count mismatch: expected {expected}, found {actual}"
                )
            }
            Self::TooManyPieces(count) => write!(f, "piece count {count} exceeds the wire bound"),
            Self::InvalidRoot(root) => write!(f, "invalid piece root: {root}"),
            Self::UnsupportedProtocol(protocol) => {
                write!(f, "unsupported piece protocol: {protocol}")
            }
            Self::IndexOutOfRange(index) => write!(f, "piece index {index} is out of range"),
            Self::BlockRange {
                piece,
                begin,
                length,
            } => write!(
                f,
                "block range is invalid: piece {piece}, begin {begin}, length {length}"
            ),
            Self::BlockAlignment(begin) => write!(f, "block begin {begin} is not block-aligned"),
            Self::BlockLength { expected, actual } => {
                write!(
                    f,
                    "block length mismatch: expected {expected}, found {actual}"
                )
            }
            Self::AlreadyPresent(index) => write!(f, "piece {index} is already present"),
            Self::NotAssembled(index) => write!(f, "piece {index} is not being assembled"),
            Self::IncompletePiece(index) => write!(f, "piece {index} is incomplete"),
            Self::StorageLimit => write!(f, "piece assembly storage limit reached"),
            Self::NotPresent(index) => write!(f, "piece {index} is not verified and present"),
            Self::UnsafePath(path) => write!(f, "unsafe path: {path}"),
            Self::BitmapCorrupt(reason) => write!(f, "corrupt resume bitmap: {reason}"),
            Self::BitmapVersion(version) => {
                write!(f, "unsupported resume bitmap version: {version}")
            }
            Self::BitmapShape { expected, actual } => {
                write!(
                    f,
                    "bitmap shape mismatch: expected {expected}, found {actual}"
                )
            }
            Self::InvalidItemId => write!(f, "item id is invalid for resume state"),
            Self::Io(error) => write!(f, "i/o error: {error}"),
        }
    }
}

impl std::error::Error for PieceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for PieceError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
