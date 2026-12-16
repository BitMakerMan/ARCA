#![allow(dead_code, unused_imports)]

pub mod discovery;
pub mod peers;
pub mod swarm;

pub use discovery::DiscoveryBridge;
pub use peers::{
    decode_bitfield, encode_bitfield, PeerManager, PeerManagerConfig, PeerRecord, PeerState,
    PeerTimeout, SlotChange,
};
pub use swarm::{
    PeerConnection, PexOutcome, ReceiveOutcome, SessionConfig, SessionKey, SessionState,
    SessionTick, SwarmSession,
};

use crate::sharing::piece::PieceError;
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum SessionError {
    Piece(PieceError),
    Transport(anyhow::Error),
    PeerLimit,
    DuplicatePeer,
    UnknownPeer,
    PeerBanned,
    InvalidBitfield { expected: usize, actual: usize },
    InvalidExtension(String),
    Stopped,
    Io(io::Error),
}

pub type Result<T> = std::result::Result<T, SessionError>;

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Piece(error) => write!(f, "piece error: {error}"),
            Self::Transport(error) => write!(f, "transport error: {error}"),
            Self::PeerLimit => write!(f, "peer limit reached"),
            Self::DuplicatePeer => write!(f, "peer is already tracked"),
            Self::UnknownPeer => write!(f, "peer is not tracked"),
            Self::PeerBanned => write!(f, "peer is banned"),
            Self::InvalidBitfield { expected, actual } => write!(
                f,
                "bitfield shape mismatch: expected {expected} bytes, found {actual}"
            ),
            Self::InvalidExtension(reason) => write!(f, "invalid extension message: {reason}"),
            Self::Stopped => write!(f, "session is stopped"),
            Self::Io(error) => write!(f, "i/o error: {error}"),
        }
    }
}

impl std::error::Error for SessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Piece(error) => Some(error),
            Self::Transport(error) => Some(error.as_ref()),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<PieceError> for SessionError {
    fn from(error: PieceError) -> Self {
        Self::Piece(error)
    }
}

impl From<io::Error> for SessionError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
