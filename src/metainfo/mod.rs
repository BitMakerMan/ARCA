#![allow(dead_code, unused_imports)]

pub mod canonical;
pub mod pieces;

pub use canonical::{canonical_layout, normalize_path, CanonicalFile, CanonicalLayout};
pub use pieces::{
    hash_files, hash_item, piece_count, piece_layout, piece_size_for, PieceHashes, PieceLayout,
    MAX_PIECE_SIZE, MIN_PIECE_SIZE,
};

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
