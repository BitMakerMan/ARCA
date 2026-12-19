#![allow(dead_code, unused_imports)]

pub mod backfill;
pub mod canonical;
pub mod persist;
pub mod pieces;
pub mod prepare;
pub mod stats;
pub mod swarm_key;

pub use backfill::{backfill_locks, BackfillFailure, BackfillOptions, BackfillReport};
pub use canonical::{canonical_layout, normalize_path, CanonicalFile, CanonicalLayout};
pub use persist::{
    derive_metainfo, ensure_metainfo, lock_status, verify_files, verify_item, verify_pieces,
    EnsureOptions, EnsureOutcome, Metainfo, MetainfoStatus, PROTOCOL_V1,
};
pub use pieces::{
    hash_files, hash_item, piece_count, piece_layout, piece_size_for, PieceHashes, PieceLayout,
    MAX_PIECE_SIZE, MIN_PIECE_SIZE,
};
pub use prepare::{prepare_for_sharing, PrepareOptions, PrepareOutcome, PrepareResult};
pub use stats::{MetainfoStats, MetainfoStatsSnapshot};
pub use swarm_key::{derive_swarm_key, info_dict_bytes, SwarmKey};

use std::fmt;
use std::io;

#[derive(Debug)]
pub enum MetainfoError {
    EmptyPath,
    AbsolutePath,
    PathTraversal,
    EmptyItem,
    DuplicatePath(String),
    CaseCollision(String, String),
    SizeOverflow,
    InvalidPieceSize,
    SizeMismatch {
        path: String,
        declared: u64,
        actual: u64,
    },
    MissingSha256(String),
    Sha256Mismatch {
        path: String,
        expected: String,
        actual: String,
    },
    UnsafeTarget(String),
    UnsupportedProtocol(String),
    MissingMetainfo,
    InvalidMetainfo(String),
    InvalidPieceRoot(String),
    Bencode(String),
    PieceMismatch {
        index: usize,
        expected: String,
        actual: String,
    },
    PieceCountMismatch {
        stored: usize,
        computed: usize,
    },
    LockWrite(String),
    Io(io::Error),
}

pub type Result<T> = std::result::Result<T, MetainfoError>;

impl fmt::Display for MetainfoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPath => write!(f, "path is empty after normalization"),
            Self::AbsolutePath => write!(f, "path is absolute or has a root prefix"),
            Self::PathTraversal => write!(f, "path contains a parent component"),
            Self::EmptyItem => write!(f, "item has no bytes and is not shareable"),
            Self::DuplicatePath(path) => write!(f, "duplicate path: {path}"),
            Self::CaseCollision(a, b) => {
                write!(f, "case-insensitive path collision: {a} and {b}")
            }
            Self::SizeOverflow => write!(f, "item size overflows"),
            Self::InvalidPieceSize => write!(f, "piece size must be non-zero"),
            Self::SizeMismatch {
                path,
                declared,
                actual,
            } => write!(
                f,
                "size mismatch for {path}: declared {declared} bytes, found {actual}"
            ),
            Self::MissingSha256(path) => write!(f, "file {path} has no SHA-256"),
            Self::Sha256Mismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "SHA-256 mismatch for {path}: expected {expected}, found {actual}"
            ),
            Self::UnsafeTarget(target) => write!(f, "unsafe lock target: {target}"),
            Self::UnsupportedProtocol(protocol) => {
                write!(f, "unsupported piece protocol: {protocol}")
            }
            Self::MissingMetainfo => write!(f, "item has no complete metainfo"),
            Self::InvalidMetainfo(reason) => write!(f, "invalid metainfo: {reason}"),
            Self::InvalidPieceRoot(root) => write!(f, "invalid piece root: {root}"),
            Self::Bencode(reason) => write!(f, "cannot encode info dictionary: {reason}"),
            Self::PieceMismatch {
                index,
                expected,
                actual,
            } => write!(
                f,
                "piece {index} mismatch: expected {expected}, found {actual}"
            ),
            Self::PieceCountMismatch { stored, computed } => write!(
                f,
                "piece count mismatch: stored {stored}, computed {computed}"
            ),
            Self::LockWrite(reason) => write!(f, "cannot write lock: {reason}"),
            Self::Io(error) => write!(f, "i/o error: {error}"),
        }
    }
}

impl std::error::Error for MetainfoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for MetainfoError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
