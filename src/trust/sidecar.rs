use crate::archive::{safe_id, Lock};
use crate::trust::canonical_json::JsonValue;
use crate::trust::content_root::ContentRoot;
use crate::trust::crypto::{
    PublicKey, SigningDomain, SigningKey, RSA_KEY_BITS, SIGNATURE_ALGORITHM,
};
use crate::trust::payload::{
    canonical_files_from_entries, total_bytes, validate_signed_at, validate_trust_files,
    write_atomic, TrustFile,
};
use crate::trust::verify::verify_item_content_root;
use crate::trust::TrustError;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const LOCK_SIDECAR_SCHEMA: u32 = 1;
pub const TRUST_ITEMS_DIR: &[&str] = &["00_meta", "trust", "items"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockPublisher {
    pub key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayloadFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl PayloadFile {
    fn to_trust_file(&self) -> TrustFile {
        TrustFile {
            path: self.path.clone(),
            size: self.size,
            sha256: self.sha256.clone(),
        }
    }
}

impl From<TrustFile> for PayloadFile {
    fn from(file: TrustFile) -> Self {
        Self {
            path: file.path,
            size: file.size,
            sha256: file.sha256,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockPayload {
    pub id: String,
    pub repo: String,
    pub commit: String,
    pub revision_requested: String,
    pub total_bytes: u64,
    pub content_root: String,
    pub signed_at: String,
    pub files: Vec<PayloadFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockSidecar {
    pub schema: u32,
    pub item_id: String,
    pub content_root: String,
    pub publisher: LockPublisher,
    pub payload: LockPayload,
    pub algorithm: String,
    pub signature: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustState {
    Unsigned,
    Signed,
    Verified,
    Mismatch,
    Invalid,
}

impl TrustState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unsigned => "unsigned",
            Self::Signed => "signed",
            Self::Verified => "verified",
            Self::Mismatch => "mismatch",
            Self::Invalid => "invalid",
        }
    }
}

impl std::fmt::Display for TrustState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustStatus {
    pub state: TrustState,
    pub item_id: String,
    pub sidecar_present: bool,
    pub key_id: Option<String>,
    pub content_root: Option<String>,
    pub signed_at: Option<String>,
    pub detail: Option<String>,
}

pub fn lock_sidecar_path(volume_root: &Path, item_id: &str) -> Result<PathBuf, TrustError> {
    if !safe_id(item_id) {
        return Err(TrustError::InvalidItemId(item_id.to_string()));
    }
    let mut path = volume_root.to_path_buf();
    for component in TRUST_ITEMS_DIR {
        path.push(component);
    }
    path.push(format!("{item_id}.json"));
    Ok(path)
}

pub fn lock_signing_envelope(sidecar: &LockSidecar) -> Result<JsonValue, TrustError> {
    let payload = JsonValue::object([
        ("id", JsonValue::string(&sidecar.payload.id)),
        ("repo", JsonValue::string(&sidecar.payload.repo)),
        ("commit", JsonValue::string(&sidecar.payload.commit)),
        (
            "revision_requested",
            JsonValue::string(&sidecar.payload.revision_requested),
        ),
        (
            "total_bytes",
            JsonValue::integer(sidecar.payload.total_bytes as i128),
        ),
        (
            "content_root",
            JsonValue::string(&sidecar.payload.content_root),
        ),
        ("signed_at", JsonValue::string(&sidecar.payload.signed_at)),
        (
            "files",
            JsonValue::array(
                sidecar
                    .payload
                    .files
                    .iter()
                    .map(|file| {
                        JsonValue::object([
                            ("path", JsonValue::string(&file.path)),
                            ("size", JsonValue::integer(file.size as i128)),
                            ("sha256", JsonValue::string(&file.sha256)),
                        ])
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
        ),
    ])?;
    Ok(JsonValue::object([
        ("schema", JsonValue::integer(sidecar.schema as i128)),
        ("item_id", JsonValue::string(&sidecar.item_id)),
        ("content_root", JsonValue::string(&sidecar.content_root)),
        (
            "publisher",
            JsonValue::object([("key_id", JsonValue::string(&sidecar.publisher.key_id))])?,
        ),
        ("payload", payload),
    ])?)
}

fn expected_total_bytes(lock: &Lock, files: &[TrustFile]) -> Result<u64, TrustError> {
    let sum = total_bytes(files)?;
    if lock.total_bytes == 0 {
        Ok(sum)
    } else if lock.total_bytes == sum {
        Ok(lock.total_bytes)
    } else {
        Err(TrustError::Mismatch(format!(
            "lock total_bytes {} does not match the file list total {}",
            lock.total_bytes, sum
        )))
    }
}

pub fn build_lock_sidecar(
    lock: &Lock,
    content_root: &ContentRoot,
    key: &SigningKey,
    publisher_name: Option<&str>,
    signed_at: &str,
) -> Result<LockSidecar, TrustError> {
    if !safe_id(&lock.id) {
        return Err(TrustError::InvalidItemId(lock.id.clone()));
    }
    validate_signed_at(signed_at)?;
    let files = canonical_files_from_entries(&lock.files)?;
    let total = expected_total_bytes(lock, &files)?;
    let root = content_root.as_prefixed();
    let payload = LockPayload {
        id: lock.id.clone(),
        repo: lock.repo.clone(),
        commit: lock.commit.clone(),
        revision_requested: lock.revision_requested.clone(),
        total_bytes: total,
        content_root: root.clone(),
        signed_at: signed_at.to_string(),
        files: files.into_iter().map(PayloadFile::from).collect(),
    };
    let mut sidecar = LockSidecar {
        schema: LOCK_SIDECAR_SCHEMA,
        item_id: lock.id.clone(),
        content_root: root,
        publisher: LockPublisher {
            key_id: key.key_id().to_string(),
            name: publisher_name
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string),
        },
        payload,
        algorithm: SIGNATURE_ALGORITHM.to_string(),
        signature: String::new(),
    };
    let envelope = lock_signing_envelope(&sidecar)?;
    sidecar.signature = key.sign_canonical(SigningDomain::Lock, &envelope)?;
    Ok(sidecar)
}

pub fn validate_lock_sidecar_format(sidecar: &LockSidecar) -> Result<ContentRoot, TrustError> {
    if sidecar.schema != LOCK_SIDECAR_SCHEMA {
        return Err(TrustError::UnsupportedSchema {
            expected: LOCK_SIDECAR_SCHEMA,
            actual: sidecar.schema,
        });
    }
    if sidecar.algorithm != SIGNATURE_ALGORITHM {
        return Err(TrustError::UnsupportedAlgorithm(sidecar.algorithm.clone()));
    }
    if !safe_id(&sidecar.item_id) {
        return Err(TrustError::InvalidItemId(sidecar.item_id.clone()));
    }
    if !safe_id(&sidecar.payload.id) {
        return Err(TrustError::InvalidItemId(sidecar.payload.id.clone()));
    }
    if sidecar.item_id != sidecar.payload.id {
        return Err(TrustError::InvalidEnvelope(
            "item_id does not match payload.id".to_string(),
        ));
    }
    let root = ContentRoot::parse(&sidecar.content_root)?;
    let payload_root = ContentRoot::parse(&sidecar.payload.content_root)?;
    if root != payload_root {
        return Err(TrustError::InvalidEnvelope(
            "content_root does not match payload.content_root".to_string(),
        ));
    }
    validate_signed_at(&sidecar.payload.signed_at)?;
    validate_signature_syntax(&sidecar.signature)?;
    Ok(root)
}

pub(crate) fn validate_signature_syntax(signature: &str) -> Result<(), TrustError> {
    let decoded = BASE64.decode(signature.trim()).map_err(|_| {
        TrustError::InvalidSignature("signature is not valid standard padded base64".to_string())
    })?;
    if decoded.len() != RSA_KEY_BITS / 8 {
        return Err(TrustError::InvalidSignature(
            "signature has an unexpected length".to_string(),
        ));
    }
    Ok(())
}

pub fn verify_lock_sidecar_signature(
    sidecar: &LockSidecar,
    public_key: &PublicKey,
) -> Result<ContentRoot, TrustError> {
    let root = validate_lock_sidecar_format(sidecar)?;
    if sidecar.publisher.key_id != public_key.key_id() {
        return Err(TrustError::KeyMismatch {
            expected: public_key.key_id().to_string(),
            actual: sidecar.publisher.key_id.clone(),
        });
    }
    let envelope = lock_signing_envelope(sidecar)?;
    public_key.verify_canonical(SigningDomain::Lock, &envelope, &sidecar.signature)?;
    Ok(root)
}

pub fn verify_sidecar_against_lock(
    lock: &Lock,
    sidecar: &LockSidecar,
) -> Result<ContentRoot, TrustError> {
    let top_root = validate_lock_sidecar_format(sidecar)?;
    let expected_files = canonical_files_from_entries(&lock.files)?;
    let expected_root = crate::trust::content_root::from_entries(&lock.files)?;
    let expected_total = expected_total_bytes(lock, &expected_files)?;
    if sidecar.item_id != lock.id || sidecar.payload.id != lock.id {
        return Err(TrustError::Mismatch(format!(
            "sidecar item id {} does not match lock id {}",
            sidecar.payload.id, lock.id
        )));
    }
    if sidecar.payload.repo != lock.repo {
        return Err(TrustError::Mismatch("repo differs from lock".to_string()));
    }
    if sidecar.payload.commit != lock.commit {
        return Err(TrustError::Mismatch("commit differs from lock".to_string()));
    }
    if sidecar.payload.revision_requested != lock.revision_requested {
        return Err(TrustError::Mismatch(
            "revision_requested differs from lock".to_string(),
        ));
    }
    if sidecar.payload.total_bytes != expected_total {
        return Err(TrustError::Mismatch(
            "total_bytes differs from lock".to_string(),
        ));
    }
    let payload_files: Vec<TrustFile> = sidecar
        .payload
        .files
        .iter()
        .map(PayloadFile::to_trust_file)
        .collect();
    validate_trust_files(&payload_files)?;
    if payload_files != expected_files {
        return Err(TrustError::Mismatch(
            "file list differs from lock".to_string(),
        ));
    }
    let payload_root = ContentRoot::parse(&sidecar.payload.content_root)?;
    if top_root != expected_root || payload_root != expected_root {
        return Err(TrustError::Mismatch(
            "content root differs from lock".to_string(),
        ));
    }
    Ok(expected_root)
}

pub fn verify_lock_item(
    volume_root: &Path,
    lock: &Lock,
    public_key: &PublicKey,
    sidecar: &LockSidecar,
) -> Result<ContentRoot, TrustError> {
    verify_lock_sidecar_signature(sidecar, public_key)?;
    let expected_root = verify_sidecar_against_lock(lock, sidecar)?;
    let disk_root = verify_item_content_root(volume_root, lock)?;
    if disk_root != expected_root {
        return Err(TrustError::Mismatch(
            "files on disk do not match the signed content root".to_string(),
        ));
    }
    Ok(disk_root)
}

pub fn write_lock_sidecar(
    volume_root: &Path,
    writable: bool,
    sidecar: &LockSidecar,
) -> Result<PathBuf, TrustError> {
    if !writable {
        return Err(TrustError::ReadOnlyVolume(
            "refusing to write trust sidecar to a read-only volume".to_string(),
        ));
    }
    validate_lock_sidecar_format(sidecar)?;
    let path = lock_sidecar_path(volume_root, &sidecar.item_id)?;
    let mut data = serde_json::to_vec_pretty(sidecar).map_err(|error| {
        TrustError::InvalidEnvelope(format!("cannot serialize lock sidecar: {error}"))
    })?;
    data.push(b'\n');
    write_atomic(&path, &data)?;
    Ok(path)
}

pub fn read_lock_sidecar(
    volume_root: &Path,
    item_id: &str,
) -> Result<Option<LockSidecar>, TrustError> {
    let path = lock_sidecar_path(volume_root, item_id)?;
    if !path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path)?;
    let raw = raw.trim_start_matches('\u{feff}');
    let sidecar = serde_json::from_str(raw)
        .map_err(|error| TrustError::InvalidEnvelope(format!("malformed lock sidecar: {error}")))?;
    Ok(Some(sidecar))
}

pub fn sign_item(
    volume_root: &Path,
    writable: bool,
    lock: &Lock,
    key: &SigningKey,
    publisher_name: Option<&str>,
    signed_at: &str,
) -> Result<(LockSidecar, PathBuf), TrustError> {
    if !writable {
        return Err(TrustError::ReadOnlyVolume(
            "refusing to sign an item on a read-only volume".to_string(),
        ));
    }
    if !safe_id(&lock.id) {
        return Err(TrustError::InvalidItemId(lock.id.clone()));
    }
    let content_root = verify_item_content_root(volume_root, lock)?;
    let sidecar = build_lock_sidecar(lock, &content_root, key, publisher_name, signed_at)?;
    let path = write_lock_sidecar(volume_root, writable, &sidecar)?;
    Ok((sidecar, path))
}

fn classify_error(error: &TrustError) -> TrustState {
    match error {
        TrustError::InvalidSignature(_)
        | TrustError::InvalidKey(_)
        | TrustError::InvalidKeySize { .. }
        | TrustError::KeyMismatch { .. }
        | TrustError::InvalidEnvelope(_)
        | TrustError::UnsupportedSchema { .. }
        | TrustError::UnsupportedAlgorithm(_)
        | TrustError::InvalidContentRoot(_)
        | TrustError::InvalidSha256(_)
        | TrustError::InvalidItemId(_)
        | TrustError::CanonicalJson(_) => TrustState::Invalid,
        _ => TrustState::Mismatch,
    }
}

pub fn lock_trust_status(
    volume_root: &Path,
    lock: &Lock,
    public_key: Option<&PublicKey>,
) -> Result<TrustStatus, TrustError> {
    let sidecar = match read_lock_sidecar(volume_root, &lock.id) {
        Ok(Some(sidecar)) => sidecar,
        Ok(None) => {
            return Ok(TrustStatus {
                state: TrustState::Unsigned,
                item_id: lock.id.clone(),
                sidecar_present: false,
                key_id: None,
                content_root: None,
                signed_at: None,
                detail: None,
            })
        }
        Err(error @ TrustError::InvalidItemId(_)) => return Err(error),
        Err(error) => {
            return Ok(TrustStatus {
                state: TrustState::Invalid,
                item_id: lock.id.clone(),
                sidecar_present: true,
                key_id: None,
                content_root: None,
                signed_at: None,
                detail: Some(error.to_string()),
            })
        }
    };
    let key_id = Some(sidecar.publisher.key_id.clone());
    let content_root = Some(sidecar.content_root.clone());
    let signed_at = Some(sidecar.payload.signed_at.clone());
    let result = match public_key {
        Some(key) => {
            verify_lock_item(volume_root, lock, key, &sidecar).map(|_| TrustState::Verified)
        }
        None => verify_sidecar_against_lock(lock, &sidecar).and_then(|expected_root| {
            let disk_root = verify_item_content_root(volume_root, lock)?;
            if disk_root != expected_root {
                return Err(TrustError::Mismatch(
                    "files on disk do not match the signed content root".to_string(),
                ));
            }
            Ok(TrustState::Signed)
        }),
    };
    match result {
        Ok(state) => Ok(TrustStatus {
            state,
            item_id: lock.id.clone(),
            sidecar_present: true,
            key_id,
            content_root,
            signed_at,
            detail: None,
        }),
        Err(error) => Ok(TrustStatus {
            state: classify_error(&error),
            item_id: lock.id.clone(),
            sidecar_present: true,
            key_id,
            content_root,
            signed_at,
            detail: Some(error.to_string()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{FileEntry, Lock};
    use crate::trust::content_root::from_entries;
    use crate::trust::test_support::{temp_root, test_key};
    use sha2::{Digest, Sha256};
    use std::fs;

    fn sha256_hex(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn entry(path: &str, bytes: &[u8]) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        }
    }

    fn demo_lock(entries: Vec<FileEntry>) -> Lock {
        Lock {
            id: "demo".to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00Z".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: "01_modelli/demo".to_string(),
            total_bytes: entries.iter().map(|entry| entry.size).sum(),
            files: entries,
            selection: None,
            repo_meta: None,
            piece_size: None,
            pieces: None,
            piece_protocol: None,
            info_dict: None,
        }
    }

    fn write_file(root: &Path, path: &str, bytes: &[u8]) {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(target, bytes).unwrap();
    }

    fn signed_demo() -> (PathBuf, Lock, LockSidecar) {
        let root = temp_root("sidecar-demo");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let entries = vec![entry("a.txt", b"abc")];
        let lock = demo_lock(entries);
        let (sidecar, _) = sign_item(
            &root,
            true,
            &lock,
            test_key(),
            Some("Demo Publisher"),
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        (root, lock, sidecar)
    }

    #[test]
    fn golden_lock_signing_envelope_is_frozen_and_excludes_target_and_name() {
        let payload = LockPayload {
            id: "demo".to_string(),
            repo: "demo/tiny".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            total_bytes: 3,
            content_root: "sha256:94dba217665e6fa890195091298740612e3c3f27069072728c6e484d5807b826"
                .to_string(),
            signed_at: "2026-12-24T00:00:00Z".to_string(),
            files: vec![PayloadFile {
                path: "a.txt".to_string(),
                size: 3,
                sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                    .to_string(),
            }],
        };
        let sidecar = LockSidecar {
            schema: 1,
            item_id: "demo".to_string(),
            content_root: payload.content_root.clone(),
            publisher: LockPublisher {
                key_id: "rsa4096:da0a853458760d19328c14061e64b4fbcb0897b900e46fb04e1decd326eac0f1"
                    .to_string(),
                name: Some("ignored label".to_string()),
            },
            payload,
            algorithm: SIGNATURE_ALGORITHM.to_string(),
            signature: String::new(),
        };
        let envelope = lock_signing_envelope(&sidecar).unwrap();
        let bytes = crate::trust::to_canonical_bytes(&envelope).unwrap();
        let expected = concat!(
            r#"{"content_root":"sha256:94dba217665e6fa890195091298740612e3c3f27069072728c6e484d5807b826","#,
            r#""item_id":"demo","payload":{"commit":"abc123","content_root":"sha256:94dba217665e6fa890195091298740612e3c3f27069072728c6e484d5807b826","#,
            r#""files":[{"path":"a.txt","sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","size":3}],"#,
            r#""id":"demo","repo":"demo/tiny","revision_requested":"main","signed_at":"2026-12-24T00:00:00Z","total_bytes":3},"#,
            r#""publisher":{"key_id":"rsa4096:da0a853458760d19328c14061e64b4fbcb0897b900e46fb04e1decd326eac0f1"},"schema":1}"#
        );
        assert_eq!(String::from_utf8(bytes).unwrap(), expected);
        assert!(!expected.contains("target"));
        assert!(!expected.contains("ignored label"));
    }

    #[test]
    fn sign_write_read_verify_and_target_relocation() {
        let (root, lock, sidecar) = signed_demo();
        let path = lock_sidecar_path(&root, "demo").unwrap();
        assert_eq!(path, root.join("00_meta/trust/items/demo.json"));
        assert!(!root.join("00_meta/trust").join("items/demo.tmp").exists());
        let loaded = read_lock_sidecar(&root, "demo").unwrap().unwrap();
        assert_eq!(loaded, sidecar);
        assert_eq!(
            verify_lock_item(&root, &lock, test_key().public_key(), &loaded).unwrap(),
            from_entries(&lock.files).unwrap()
        );

        let mut relocated = lock.clone();
        relocated.target = "02_moved/demo".to_string();
        fs::create_dir_all(root.join("02_moved")).unwrap();
        fs::rename(root.join("01_modelli/demo"), root.join("02_moved/demo")).unwrap();
        assert_eq!(
            verify_lock_item(&root, &relocated, test_key().public_key(), &loaded).unwrap(),
            from_entries(&lock.files).unwrap()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_only_volume_refuses_sidecar_write() {
        let root = temp_root("read-only");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        let root_before = from_entries(&lock.files).unwrap();
        let sidecar = build_lock_sidecar(
            &lock,
            &root_before,
            test_key(),
            None,
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        assert!(matches!(
            write_lock_sidecar(&root, false, &sidecar),
            Err(TrustError::ReadOnlyVolume(_))
        ));
        assert!(!root.join("00_meta/trust").exists());
        assert!(matches!(
            sign_item(
                &root,
                false,
                &lock,
                test_key(),
                None,
                "2026-12-24T00:00:00Z"
            ),
            Err(TrustError::ReadOnlyVolume(_))
        ));
        assert!(!root.join("00_meta/trust").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sidecar_validation_matrix() {
        let (root, lock, sidecar) = signed_demo();
        let key = test_key().public_key();
        verify_lock_item(&root, &lock, key, &sidecar).unwrap();

        let mut changed_hash = sidecar.clone();
        changed_hash.payload.files[0].sha256 = "0".repeat(64);
        assert!(verify_lock_item(&root, &lock, key, &changed_hash).is_err());

        let mut extra_file = sidecar.clone();
        extra_file.payload.files.push(PayloadFile {
            path: "b.txt".to_string(),
            size: 0,
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string(),
        });
        assert!(verify_lock_item(&root, &lock, key, &extra_file).is_err());

        let mut missing_file = sidecar.clone();
        missing_file.payload.files.clear();
        assert!(verify_lock_item(&root, &lock, key, &missing_file).is_err());

        let mut changed_revision = lock.clone();
        changed_revision.commit = "def456".to_string();
        assert!(matches!(
            verify_lock_item(&root, &changed_revision, key, &sidecar),
            Err(TrustError::Mismatch(_))
        ));

        let mut changed_total = lock.clone();
        changed_total.total_bytes = 99;
        assert!(verify_lock_item(&root, &changed_total, key, &sidecar).is_err());

        let mut wrong_key_lock = lock.clone();
        wrong_key_lock.files = vec![entry("other.txt", b"xyz")];
        assert!(verify_lock_item(&root, &wrong_key_lock, key, &sidecar).is_err());

        let other = crate::trust::crypto::SigningKey::generate().unwrap();
        assert!(matches!(
            verify_lock_item(&root, &lock, other.public_key(), &sidecar),
            Err(TrustError::KeyMismatch { .. })
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sidecar_malformed_unknown_missing_and_tampered_fields_fail_closed() {
        let (root, lock, sidecar) = signed_demo();
        let key = test_key().public_key();
        let path = lock_sidecar_path(&root, "demo").unwrap();
        let raw = serde_json::to_string_pretty(&sidecar).unwrap();

        let mut with_unknown: serde_json::Value = serde_json::from_str(&raw).unwrap();
        with_unknown["extra"] = serde_json::json!(true);
        assert!(serde_json::from_str::<LockSidecar>(&with_unknown.to_string()).is_err());

        let mut payload_unknown: serde_json::Value = serde_json::from_str(&raw).unwrap();
        payload_unknown["payload"]["target"] = serde_json::json!("01_modelli/demo");
        assert!(serde_json::from_str::<LockSidecar>(&payload_unknown.to_string()).is_err());

        let mut missing: serde_json::Value = serde_json::from_str(&raw).unwrap();
        missing.as_object_mut().unwrap().remove("content_root");
        assert!(serde_json::from_str::<LockSidecar>(&missing.to_string()).is_err());

        let mut bad_algorithm: LockSidecar = sidecar.clone();
        bad_algorithm.algorithm = "ed25519".to_string();
        assert!(matches!(
            verify_lock_item(&root, &lock, key, &bad_algorithm),
            Err(TrustError::UnsupportedAlgorithm(_))
        ));

        let mut bad_signature: LockSidecar = sidecar.clone();
        bad_signature.signature = "not base64!!".to_string();
        assert!(verify_lock_item(&root, &lock, key, &bad_signature).is_err());

        fs::write(&path, "{not json").unwrap();
        assert!(read_lock_sidecar(&root, "demo").is_err());

        fs::write(&path, payload_unknown.to_string()).unwrap();
        assert!(read_lock_sidecar(&root, "demo").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn publisher_name_is_not_signed_and_changing_it_still_verifies() {
        let (root, lock, mut sidecar) = signed_demo();
        let key = test_key().public_key();
        sidecar.publisher.name = Some("Renamed Label".to_string());
        verify_lock_item(&root, &lock, key, &sidecar).unwrap();
        sidecar.publisher.name = None;
        verify_lock_item(&root, &lock, key, &sidecar).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disk_tampering_fails_content_root_verification() {
        let (root, lock, sidecar) = signed_demo();
        let key = test_key().public_key();
        write_file(&root, "01_modelli/demo/a.txt", b"abd");
        assert!(verify_lock_item(&root, &lock, key, &sidecar).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sidecar_payload_has_no_target_and_paths_are_relative() {
        let (root, lock, sidecar) = signed_demo();
        assert_eq!(sidecar.payload.id, lock.id);
        assert_eq!(sidecar.payload.files[0].path, "a.txt");
        let json = serde_json::to_string(&sidecar).unwrap();
        assert!(!json.contains("01_modelli/demo"));
        assert!(!json.contains("PRIVATE KEY"));
        assert!(!json.contains(&root.display().to_string()));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn status_reports_unsigned_signed_verified_and_mismatch() {
        let root = temp_root("status");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        let status = lock_trust_status(&root, &lock, None).unwrap();
        assert_eq!(status.state, TrustState::Unsigned);
        assert!(!status.sidecar_present);

        sign_item(&root, true, &lock, test_key(), None, "2026-12-24T00:00:00Z").unwrap();
        let signed = lock_trust_status(&root, &lock, None).unwrap();
        assert_eq!(signed.state, TrustState::Signed);
        let verified = lock_trust_status(&root, &lock, Some(test_key().public_key())).unwrap();
        assert_eq!(verified.state, TrustState::Verified);
        write_file(&root, "01_modelli/demo/a.txt", b"abd");
        let tampered = lock_trust_status(&root, &lock, Some(test_key().public_key())).unwrap();
        assert_eq!(tampered.state, TrustState::Mismatch);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn old_lock_remains_unchanged_when_signed_and_is_unsigned_before() {
        let root = temp_root("old-lock-sidecar");
        write_file(&root, "01_modelli/demo/README.md", b"abc");
        fs::create_dir_all(root.join("00_meta/locks")).unwrap();
        let raw = r#"{
            "id": "demo",
            "repo": "demo/legacy",
            "repo_type": "model",
            "commit": "abc123",
            "revision_requested": "main",
            "downloaded_at": "2025-01-01T00:00:00Z",
            "target": "01_modelli/demo",
            "total_bytes": 3,
            "files": [{"path": "README.md", "size": 3, "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}]
        }"#;
        let lock_path = root.join("00_meta/locks/demo.json");
        fs::write(&lock_path, raw).unwrap();
        let lock = Lock::load(&root, "demo").unwrap().unwrap();
        assert_eq!(
            lock_trust_status(&root, &lock, None).unwrap().state,
            TrustState::Unsigned
        );
        sign_item(&root, true, &lock, test_key(), None, "2026-12-24T00:00:00Z").unwrap();
        assert_eq!(fs::read_to_string(&lock_path).unwrap(), raw);
        let status = lock_trust_status(&root, &lock, Some(test_key().public_key())).unwrap();
        assert_eq!(status.state, TrustState::Verified);
        let sidecar =
            serde_json::to_string(&read_lock_sidecar(&root, "demo").unwrap().unwrap()).unwrap();
        assert!(!sidecar.contains("01_modelli/demo"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unsafe_item_ids_are_rejected() {
        let root = temp_root("unsafe-id");
        assert!(matches!(
            lock_sidecar_path(&root, "../evil"),
            Err(TrustError::InvalidItemId(_))
        ));
        assert!(matches!(
            read_lock_sidecar(&root, "CON"),
            Err(TrustError::InvalidItemId(_))
        ));
        let _ = fs::remove_dir_all(&root);
    }
}
