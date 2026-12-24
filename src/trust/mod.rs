pub mod arcalink;
pub mod canonical_json;
pub mod content_root;
pub mod crypto;
pub mod enforce;
pub mod lifecycle;
pub mod payload;
pub mod policy;
pub mod quarantine;
pub mod sidecar;
pub mod status;
pub mod verify;

pub use arcalink::{
    build_arcalink, build_arcalink_for_item, parse_arcalink, read_arcalink_file, verify_arcalink,
    verify_arcalink_for_item, verify_arcalink_signature, write_arcalink_file, ArcLink,
    ArcLinkDetails, ArcLinkPublisher, ArcLinkSource, ARCALINK_KIND, ARCALINK_SCHEMA,
};
pub use canonical_json::{to_canonical_bytes, write_canonical, CanonicalJsonError, JsonValue};
pub use content_root::{ContentRoot, CONTENT_ROOT_DOMAIN_PREFIX, EMPTY_CONTENT_ROOT_HEX};
pub use crypto::{
    signing_input, PublicKey, SigningDomain, SigningKey, ARCALINK_SIGNING_DOMAIN_PREFIX,
    KEY_ID_PREFIX, LOCK_SIGNING_DOMAIN_PREFIX, RSA_KEY_BITS, RSA_PSS_SALT_LEN, SIGNATURE_ALGORITHM,
};
pub use enforce::{
    enforce_lock, enforce_lock_with_policy, evaluate_public_item, public_visible, TrustContext,
};
pub use lifecycle::{add_key, list_keys, retire_key, revoke_key};
pub use payload::{signed_at_now, validate_trust_files, TrustFile};
pub use policy::{
    KeyLifecycleEntry, KeyLifecycleState, PolicyOutcome, PolicyReason, Revocation, TrustDenied,
    TrustKeys, TrustMode, TrustPolicy, TrustScope, TrustedKey, TRUST_KEYS_SCHEMA,
};
pub use quarantine::{
    append_audit, append_lifecycle_audit, audit_events, quarantine_item, record_denial,
    recover_item, BlockedItem, QuarantineOutcome, QuarantineRequest, TrustAuditEvent, TrustStore,
    TRUST_AUDIT_FILE, TRUST_STATE_FILE, TRUST_STATE_SCHEMA,
};
pub use sidecar::{
    build_lock_sidecar, lock_sidecar_path, lock_trust_status, read_lock_sidecar, sign_item,
    verify_lock_item, verify_lock_sidecar_signature, verify_sidecar_against_lock,
    write_lock_sidecar, LockPayload, LockPublisher, LockSidecar, PayloadFile, TrustState,
    TrustStatus, LOCK_SIDECAR_SCHEMA,
};
pub use status::{
    evaluate_item_status, evaluate_item_status_at, evaluate_item_status_for_config,
    evaluate_item_status_for_config_at, ItemTrustCounts, ItemTrustState, ItemTrustStatus,
    CHECKED_AT_SOURCE,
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
    InvalidItemId(String),
    InvalidEnvelope(String),
    UnsupportedSchema {
        expected: u32,
        actual: u32,
    },
    UnsupportedAlgorithm(String),
    KeyMismatch {
        expected: String,
        actual: String,
    },
    ReadOnlyVolume(String),
    Mismatch(String),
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
            Self::InvalidItemId(id) => write!(f, "invalid item id: {id:?}"),
            Self::InvalidEnvelope(reason) => write!(f, "invalid trust envelope: {reason}"),
            Self::UnsupportedSchema { expected, actual } => {
                write!(
                    f,
                    "trust schema {actual} not supported (expected {expected})"
                )
            }
            Self::UnsupportedAlgorithm(algorithm) => {
                write!(f, "unsupported signature algorithm: {algorithm:?}")
            }
            Self::KeyMismatch { expected, actual } => {
                write!(
                    f,
                    "publisher key {actual} does not match expected key {expected}"
                )
            }
            Self::ReadOnlyVolume(reason) => write!(f, "{reason}"),
            Self::Mismatch(reason) => write!(f, "trust mismatch: {reason}"),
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

#[cfg(test)]
pub(crate) mod test_support {
    use super::SigningKey;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn test_key() -> &'static SigningKey {
        static KEY: OnceLock<SigningKey> = OnceLock::new();
        KEY.get_or_init(|| SigningKey::generate().expect("generate RSA-4096 test key"))
    }

    pub(crate) fn test_key_second() -> &'static SigningKey {
        static KEY: OnceLock<SigningKey> = OnceLock::new();
        KEY.get_or_init(|| SigningKey::generate().expect("generate second RSA-4096 test key"))
    }

    pub(crate) fn temp_root(name: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "arca-trust-test-{}-{name}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    pub(crate) fn test_key_base64() -> String {
        use base64::engine::general_purpose::STANDARD as BASE64;
        use base64::Engine as _;
        BASE64.encode(test_key().public_key().spki_der())
    }

    pub(crate) fn keys_toml(scopes: &[&str]) -> String {
        let scopes = scopes
            .iter()
            .map(|scope| format!("\"{scope}\""))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "schema = 1\n\n[[keys]]\nkey_id = \"{}\"\npublic_key = \"{}\"\nname = \"Test\"\nscopes = [{scopes}]\n",
            test_key().key_id(),
            test_key_base64()
        )
    }

    pub(crate) fn write_keys_file(path: &std::path::Path, scopes: &[&str]) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(path, keys_toml(scopes)).unwrap();
    }

    pub(crate) fn revoked_keys_toml(scopes: &[&str], effective: &str, reason: &str) -> String {
        format!(
            "{}\n[[revoked]]\nkey_id = \"{}\"\neffective = \"{}\"\nreason = \"{}\"\n",
            keys_toml(scopes),
            test_key().key_id(),
            effective,
            reason
        )
    }
}
