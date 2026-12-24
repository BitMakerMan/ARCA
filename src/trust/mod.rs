pub mod canonical_json;
pub mod content_root;
pub mod crypto;
pub mod verify;

pub use canonical_json::{to_canonical_bytes, write_canonical, CanonicalJsonError, JsonValue};
pub use content_root::{ContentRoot, CONTENT_ROOT_DOMAIN_PREFIX, EMPTY_CONTENT_ROOT_HEX};
pub use crypto::{
    signing_input, PublicKey, SigningDomain, SigningKey, ARCALINK_SIGNING_DOMAIN_PREFIX,
    KEY_ID_PREFIX, LOCK_SIGNING_DOMAIN_PREFIX, RSA_KEY_BITS, RSA_PSS_SALT_LEN, SIGNATURE_ALGORITHM,
};
pub use verify::{
    hash_file_streaming, resolve_item_root, verify_item_content_root, verify_item_files,
    READ_BUFFER_BYTES,
};

use crate::metainfo::MetainfoError;
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum TrustError {
    CanonicalJson(CanonicalJsonError),
    Metainfo(MetainfoError),
    Io(io::Error),
    InvalidContentRoot(String),
    InvalidSha256(String),
    InvalidKey(String),
    InvalidKeySize {
        expected: usize,
        actual: usize,
    },
    Crypto(String),
    InvalidSignature(String),
    UnsafeTarget(String),
    UnsafePath(String),
    SizeMismatch {
        path: String,
        declared: u64,
        actual: u64,
    },
    Sha256Mismatch {
        path: String,
        expected: String,
        actual: String,
    },
}

impl fmt::Display for TrustError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CanonicalJson(error) => write!(f, "canonical JSON error: {error}"),
            Self::Metainfo(error) => write!(f, "metainfo error: {error}"),
            Self::Io(error) => write!(f, "i/o error: {error}"),
            Self::InvalidContentRoot(reason) => write!(f, "invalid content root: {reason}"),
            Self::InvalidSha256(path) => {
                write!(f, "file {path} has an invalid SHA-256 value")
            }
            Self::InvalidKey(reason) => write!(f, "invalid publisher key: {reason}"),
            Self::InvalidKeySize { expected, actual } => write!(
                f,
                "publisher key must be RSA-{expected}, got a {actual}-bit key"
            ),
            Self::Crypto(reason) => write!(f, "cryptographic operation failed: {reason}"),
            Self::InvalidSignature(reason) => write!(f, "invalid signature: {reason}"),
            Self::UnsafeTarget(target) => write!(f, "unsafe item target: {target}"),
            Self::UnsafePath(path) => write!(f, "unsafe item path: {path}"),
            Self::SizeMismatch {
                path,
                declared,
                actual,
            } => write!(
                f,
                "size mismatch for {path}: declared {declared} bytes, found {actual}"
            ),
            Self::Sha256Mismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "SHA-256 mismatch for {path}: expected {expected}, found {actual}"
            ),
        }
    }
}

impl std::error::Error for TrustError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::CanonicalJson(error) => Some(error),
            Self::Metainfo(error) => Some(error),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<CanonicalJsonError> for TrustError {
    fn from(error: CanonicalJsonError) -> Self {
        Self::CanonicalJson(error)
    }
}

impl From<MetainfoError> for TrustError {
    fn from(error: MetainfoError) -> Self {
        Self::Metainfo(error)
    }
}

impl From<io::Error> for TrustError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
