use crate::archive::{
    gated_flag, is_declared_license, safe_id, source_links, FileEntry, Lock, ManifestItem,
};
use crate::trust::canonical_json::JsonValue;
use crate::trust::content_root::{from_entries, ContentRoot};
use crate::trust::crypto::{PublicKey, SigningDomain, SigningKey, SIGNATURE_ALGORITHM};
use crate::trust::payload::{
    canonical_files_from_entries, files_json, validate_signed_at, validate_trust_files,
    write_atomic, TrustFile,
};
use crate::trust::sidecar::validate_signature_syntax;
use crate::trust::verify::verify_item_content_root;
use crate::trust::TrustError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

pub const ARCALINK_SCHEMA: u32 = 1;
pub const ARCALINK_KIND: &str = "arcalink";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArcLinkPublisher {
    pub key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArcLinkSource {
    pub repo: String,
    pub revision: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArcLinkDetails {
    pub source: ArcLinkSource,
    pub license: String,
    pub gated: bool,
    pub redistributable: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArcLink {
    pub schema: u32,
    pub kind: String,
    pub item_id: String,
    pub content_root: String,
    pub publisher: ArcLinkPublisher,
    pub source: ArcLinkSource,
    pub license: String,
    pub gated: bool,
    pub redistributable: String,
    pub files: Vec<TrustFile>,
    pub signed_at: String,
    pub algorithm: String,
    pub signature: String,
}

pub fn arc_link_signing_envelope(link: &ArcLink) -> Result<JsonValue, TrustError> {
    let source = JsonValue::object([
        ("repo", JsonValue::string(&link.source.repo)),
        ("revision", JsonValue::string(&link.source.revision)),
        ("url", JsonValue::string(&link.source.url)),
    ])?;
    Ok(JsonValue::object([
        ("schema", JsonValue::integer(link.schema as i128)),
        ("kind", JsonValue::string(&link.kind)),
        ("item_id", JsonValue::string(&link.item_id)),
        ("content_root", JsonValue::string(&link.content_root)),
        (
            "publisher",
            JsonValue::object([("key_id", JsonValue::string(&link.publisher.key_id))])?,
        ),
        ("source", source),
        ("license", JsonValue::string(&link.license)),
        ("gated", JsonValue::boolean(link.gated)),
        ("redistributable", JsonValue::string(&link.redistributable)),
        ("files", files_json(&link.files)),
        ("signed_at", JsonValue::string(&link.signed_at)),
    ])?)
}

pub fn validate_arcalink(link: &ArcLink) -> Result<ContentRoot, TrustError> {
    if link.schema != ARCALINK_SCHEMA {
        return Err(TrustError::UnsupportedSchema {
            expected: ARCALINK_SCHEMA,
            actual: link.schema,
        });
    }
    if link.kind != ARCALINK_KIND {
        return Err(TrustError::InvalidEnvelope(format!(
            "kind must be {ARCALINK_KIND:?}"
        )));
    }
    if !safe_id(&link.item_id) {
        return Err(TrustError::InvalidItemId(link.item_id.clone()));
    }
    if link.publisher.key_id.trim().is_empty() {
        return Err(TrustError::InvalidKey(
            "publisher.key_id is empty".to_string(),
        ));
    }
    if link.algorithm != SIGNATURE_ALGORITHM {
        return Err(TrustError::UnsupportedAlgorithm(link.algorithm.clone()));
    }
    validate_signed_at(&link.signed_at)?;
    validate_signature_syntax(&link.signature)?;
    let root = ContentRoot::parse(&link.content_root)?;
    let files_root = validate_trust_files(&link.files)?;
    if files_root != root {
        return Err(TrustError::Mismatch(
            "content_root does not match the descriptor file list".to_string(),
        ));
    }
    Ok(root)
}

pub fn verify_arcalink_signature(
    link: &ArcLink,
    public_key: &PublicKey,
) -> Result<ContentRoot, TrustError> {
    let root = validate_arcalink(link)?;
    if link.publisher.key_id != public_key.key_id() {
        return Err(TrustError::KeyMismatch {
            expected: public_key.key_id().to_string(),
            actual: link.publisher.key_id.clone(),
        });
    }
    let envelope = arc_link_signing_envelope(link)?;
    public_key.verify_canonical(SigningDomain::ArcLink, &envelope, &link.signature)?;
    Ok(root)
}

pub fn verify_arcalink(link: &ArcLink, public_key: &PublicKey) -> Result<ContentRoot, TrustError> {
    verify_arcalink_signature(link, public_key)
}

fn sanitize_portable_repo(repo: &str) -> String {
    let trimmed = repo.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let normalized = trimmed.replace('\\', "/");
    let looks_local = normalized.starts_with('/')
        || normalized.starts_with("~/")
        || normalized.starts_with("./")
        || normalized.starts_with("../")
        || normalized.starts_with("file:")
        || (normalized.len() >= 2 && normalized.as_bytes()[1] == b':');
    if looks_local {
        String::new()
    } else {
        trimmed.to_string()
    }
}

fn portable_url(lock: &Lock, repo: &str) -> String {
    let url = lock.source_url.trim();
    if url.starts_with("https://") || url.starts_with("http://") {
        return url.to_string();
    }
    let (derived, _) = source_links(repo, &lock.repo_type, &lock.commit);
    if derived.starts_with("https://") || derived.starts_with("http://") {
        derived
    } else {
        String::new()
    }
}

fn redistributable_label(value: &Value) -> String {
    match value {
        Value::Bool(true) => "allowed".to_string(),
        Value::Bool(false) => "blocked".to_string(),
        Value::String(text) if !text.trim().is_empty() => text.trim().to_ascii_lowercase(),
        _ => "unknown".to_string(),
    }
}

fn effective_license(item: Option<&ManifestItem>, lock: &Lock) -> String {
    let manifest = item
        .map(|item| item.license.trim())
        .filter(|value| !value.is_empty());
    let repository = lock
        .repo_meta
        .as_ref()
        .map(|meta| meta.license.trim())
        .filter(|value| !value.is_empty());
    if let Some(value) = manifest.filter(|value| is_declared_license(value)) {
        return value.to_string();
    }
    if let Some(value) = repository.filter(|value| is_declared_license(value)) {
        return value.to_string();
    }
    manifest.or(repository).unwrap_or("").to_string()
}

fn effective_gated(item: Option<&ManifestItem>, lock: &Lock) -> bool {
    item.map(|item| gated_flag(&item.gated)).unwrap_or(false)
        || lock
            .repo_meta
            .as_ref()
            .map(|meta| gated_flag(&meta.gated))
            .unwrap_or(false)
}

pub fn build_arcalink(
    item_id: &str,
    files: &[FileEntry],
    details: ArcLinkDetails,
    key: &SigningKey,
    publisher_name: Option<&str>,
    signed_at: &str,
) -> Result<ArcLink, TrustError> {
    if !safe_id(item_id) {
        return Err(TrustError::InvalidItemId(item_id.to_string()));
    }
    validate_signed_at(signed_at)?;
    let canonical_files = canonical_files_from_entries(files)?;
    let root = from_entries(files)?;
    let mut link = ArcLink {
        schema: ARCALINK_SCHEMA,
        kind: ARCALINK_KIND.to_string(),
        item_id: item_id.to_string(),
        content_root: root.as_prefixed(),
        publisher: ArcLinkPublisher {
            key_id: key.key_id().to_string(),
            name: publisher_name
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string),
        },
        source: details.source,
        license: details.license,
        gated: details.gated,
        redistributable: details.redistributable,
        files: canonical_files,
        signed_at: signed_at.to_string(),
        algorithm: SIGNATURE_ALGORITHM.to_string(),
        signature: String::new(),
    };
    let envelope = arc_link_signing_envelope(&link)?;
    link.signature = key.sign_canonical(SigningDomain::ArcLink, &envelope)?;
    Ok(link)
}

pub fn build_arcalink_for_item(
    volume_root: &Path,
    lock: &Lock,
    item: Option<&ManifestItem>,
    key: &SigningKey,
    publisher_name: Option<&str>,
    signed_at: &str,
) -> Result<ArcLink, TrustError> {
    if !safe_id(&lock.id) {
        return Err(TrustError::InvalidItemId(lock.id.clone()));
    }
    verify_item_content_root(volume_root, lock)?;
    let repo_raw = if !lock.repo.trim().is_empty() {
        lock.repo.trim()
    } else {
        item.map(|item| item.repo.trim()).unwrap_or("")
    };
    let repo = sanitize_portable_repo(repo_raw);
    let revision = if !lock.commit.trim().is_empty() {
        lock.commit.trim().to_string()
    } else {
        lock.revision_requested.trim().to_string()
    };
    let source = ArcLinkSource {
        repo: repo.clone(),
        revision,
        url: portable_url(lock, repo_raw),
    };
    let license = effective_license(item, lock);
    let gated = effective_gated(item, lock);
    let redistributable = item
        .map(|item| redistributable_label(&item.redistributable))
        .unwrap_or_else(|| "unknown".to_string());
    build_arcalink(
        &lock.id,
        &lock.files,
        ArcLinkDetails {
            source,
            license,
            gated,
            redistributable,
        },
        key,
        publisher_name,
        signed_at,
    )
}

pub fn verify_arcalink_for_item(
    volume_root: &Path,
    lock: &Lock,
    public_key: &PublicKey,
    link: &ArcLink,
) -> Result<ContentRoot, TrustError> {
    let root = verify_arcalink(link, public_key)?;
    if link.item_id != lock.id {
        return Err(TrustError::Mismatch(format!(
            "arcalink item id {} does not match lock id {}",
            link.item_id, lock.id
        )));
    }
    let expected_files = canonical_files_from_entries(&lock.files)?;
    let mut link_files = link.files.clone();
    link_files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    if link_files != expected_files {
        return Err(TrustError::Mismatch(
            "arcalink file list differs from lock".to_string(),
        ));
    }
    if !link.source.repo.is_empty() && !lock.repo.is_empty() && link.source.repo != lock.repo {
        return Err(TrustError::Mismatch(
            "arcalink source repo differs from lock".to_string(),
        ));
    }
    let lock_revision = if !lock.commit.trim().is_empty() {
        lock.commit.trim()
    } else {
        lock.revision_requested.trim()
    };
    if !link.source.revision.is_empty()
        && !lock_revision.is_empty()
        && link.source.revision != lock_revision
    {
        return Err(TrustError::Mismatch(
            "arcalink source revision differs from lock".to_string(),
        ));
    }
    let disk_root = verify_item_content_root(volume_root, lock)?;
    if disk_root != root {
        return Err(TrustError::Mismatch(
            "files on disk do not match the arcalink content root".to_string(),
        ));
    }
    Ok(root)
}

pub fn parse_arcalink(raw: &str) -> Result<ArcLink, TrustError> {
    let raw = raw.trim_start_matches('\u{feff}');
    serde_json::from_str(raw)
        .map_err(|error| TrustError::InvalidEnvelope(format!("malformed arcalink: {error}")))
}

pub fn read_arcalink_file(path: &Path) -> Result<ArcLink, TrustError> {
    let raw = std::fs::read_to_string(path)?;
    parse_arcalink(&raw)
}

pub fn write_arcalink_file(path: &Path, link: &ArcLink) -> Result<(), TrustError> {
    validate_arcalink(link)?;
    let mut data = serde_json::to_vec_pretty(link).map_err(|error| {
        TrustError::InvalidEnvelope(format!("cannot serialize arcalink: {error}"))
    })?;
    data.push(b'\n');
    write_atomic(path, &data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{FileEntry, Lock};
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
            source_url: "https://huggingface.co/demo/tiny".to_string(),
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

    fn demo_item() -> ManifestItem {
        serde_json::from_value(serde_json::json!({
            "id": "demo",
            "kind": "model",
            "repo": "demo/tiny",
            "license": "apache-2.0",
            "gated": false,
            "redistributable": "unknown",
            "target": "01_modelli/demo"
        }))
        .unwrap()
    }

    fn signed_link_for_item() -> (std::path::PathBuf, Lock, ArcLink) {
        let root = temp_root("arcalink-item");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        let item = demo_item();
        let link = build_arcalink_for_item(
            &root,
            &lock,
            Some(&item),
            test_key(),
            Some("Demo Publisher"),
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        (root, lock, link)
    }

    #[test]
    fn golden_arcalink_signing_envelope_is_frozen_and_excludes_unsigned_fields() {
        let link = ArcLink {
            schema: 1,
            kind: "arcalink".to_string(),
            item_id: "demo".to_string(),
            content_root: "sha256:94dba217665e6fa890195091298740612e3c3f27069072728c6e484d5807b826"
                .to_string(),
            publisher: ArcLinkPublisher {
                key_id: "rsa4096:da0a853458760d19328c14061e64b4fbcb0897b900e46fb04e1decd326eac0f1"
                    .to_string(),
                name: Some("ignored label".to_string()),
            },
            source: ArcLinkSource {
                repo: "demo/tiny".to_string(),
                revision: "abc123".to_string(),
                url: "https://huggingface.co/demo/tiny".to_string(),
            },
            license: "apache-2.0".to_string(),
            gated: false,
            redistributable: "unknown".to_string(),
            files: vec![TrustFile {
                path: "a.txt".to_string(),
                size: 3,
                sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                    .to_string(),
            }],
            signed_at: "2026-12-24T00:00:00Z".to_string(),
            algorithm: SIGNATURE_ALGORITHM.to_string(),
            signature: String::new(),
        };
        let envelope = arc_link_signing_envelope(&link).unwrap();
        let bytes = crate::trust::to_canonical_bytes(&envelope).unwrap();
        let expected = concat!(
            r#"{"content_root":"sha256:94dba217665e6fa890195091298740612e3c3f27069072728c6e484d5807b826","#,
            r#""files":[{"path":"a.txt","sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","size":3}],"#,
            r#""gated":false,"item_id":"demo","kind":"arcalink","license":"apache-2.0","#,
            r#""publisher":{"key_id":"rsa4096:da0a853458760d19328c14061e64b4fbcb0897b900e46fb04e1decd326eac0f1"},"#,
            r#""redistributable":"unknown","schema":1,"signed_at":"2026-12-24T00:00:00Z","#,
            r#""source":{"repo":"demo/tiny","revision":"abc123","url":"https://huggingface.co/demo/tiny"}}"#
        );
        assert_eq!(String::from_utf8(bytes).unwrap(), expected);
        assert!(!expected.contains("ignored label"));
        assert!(!expected.contains("algorithm"));
        assert!(!expected.contains("signature"));
    }

    #[test]
    fn roundtrip_write_read_verify_and_item_match() {
        let (root, lock, link) = signed_link_for_item();
        let path = root.join("demo.arcalink");
        write_arcalink_file(&path, &link).unwrap();
        let loaded = read_arcalink_file(&path).unwrap();
        assert_eq!(loaded, link);
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("01_modelli/demo"));
        assert!(!raw.contains(&root.display().to_string()));
        assert!(!raw.contains("PRIVATE KEY"));
        assert_eq!(
            verify_arcalink(&loaded, test_key().public_key()).unwrap(),
            ContentRoot::parse(&link.content_root).unwrap()
        );
        verify_arcalink_for_item(&root, &lock, test_key().public_key(), &loaded).unwrap();
        assert_eq!(link.license, "apache-2.0");
        assert!(!link.gated);
        assert_eq!(link.redistributable, "unknown");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_fields_and_publisher_name_are_tolerated() {
        let (root, _, link) = signed_link_for_item();
        let mut value: serde_json::Value = serde_json::to_value(&link).unwrap();
        value["unknown"] = serde_json::json!({"ignored": [1, 2, 3]});
        value["publisher"]["extra"] = serde_json::json!("ignored");
        value["source"]["extra"] = serde_json::json!("ignored");
        value["files"][0]["extra"] = serde_json::json!("ignored");
        value["publisher"]["name"] = serde_json::json!("Changed Label");
        let parsed: ArcLink = serde_json::from_value(value).unwrap();
        verify_arcalink(&parsed, test_key().public_key()).unwrap();
        let _ = fs::remove_dir_all(&root);
        let _ = link;
    }

    #[test]
    fn malformed_missing_and_mismatched_descriptors_fail_closed() {
        let (root, lock, link) = signed_link_for_item();
        let key = test_key().public_key();

        assert!(parse_arcalink("{not json").is_err());
        let mut value: serde_json::Value = serde_json::to_value(&link).unwrap();
        value.as_object_mut().unwrap().remove("signature");
        assert!(serde_json::from_value::<ArcLink>(value).is_err());

        let mut wrong_gated: serde_json::Value = serde_json::to_value(&link).unwrap();
        wrong_gated["gated"] = serde_json::json!("false");
        assert!(serde_json::from_value::<ArcLink>(wrong_gated).is_err());

        let mut bad_algorithm = link.clone();
        bad_algorithm.algorithm = "ed25519".to_string();
        assert!(verify_arcalink(&bad_algorithm, key).is_err());

        let mut bad_root = link.clone();
        bad_root.content_root = format!("sha256:{}", "0".repeat(64));
        assert!(verify_arcalink(&bad_root, key).is_err());

        let mut changed_source = link.clone();
        changed_source.source.revision = "def456".to_string();
        assert!(matches!(
            verify_arcalink(&changed_source, key),
            Err(TrustError::InvalidSignature(_))
        ));

        let mut changed_files = link.clone();
        changed_files.files[0].size = 4;
        assert!(verify_arcalink(&changed_files, key).is_err());

        let other = SigningKey::generate().unwrap();
        assert!(matches!(
            verify_arcalink(&link, other.public_key()),
            Err(TrustError::KeyMismatch { .. })
        ));

        let mut wrong_item = lock.clone();
        wrong_item.commit = "def456".to_string();
        assert!(verify_arcalink_for_item(&root, &wrong_item, key, &link).is_err());

        write_file(&root, "01_modelli/demo/a.txt", b"abd");
        assert!(verify_arcalink_for_item(&root, &lock, key, &link).is_err());

        let raw = serde_json::to_string(&link).unwrap();
        assert!(parse_arcalink(&raw[..raw.len() / 2]).is_err());

        let mut reordered = link.clone();
        reordered.files[0].path = "dir/a.txt".to_string();
        assert!(verify_arcalink(&reordered, key).is_err());

        let mut unsafe_path = link.clone();
        unsafe_path.files[0].path = "../escape.txt".to_string();
        assert!(verify_arcalink(&unsafe_path, key).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn descriptor_excludes_local_source_paths() {
        let root = temp_root("arcalink-local");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let mut lock = demo_lock(vec![entry("a.txt", b"abc")]);
        lock.repo = root.join("local-source").display().to_string();
        lock.source_url = root.join("local-source").display().to_string();
        let link =
            build_arcalink_for_item(&root, &lock, None, test_key(), None, "2026-12-24T00:00:00Z")
                .unwrap();
        assert!(link.source.repo.is_empty());
        assert!(link.source.url.is_empty());
        let raw = serde_json::to_string(&link).unwrap();
        assert!(!raw.contains(&root.display().to_string()));
        verify_arcalink(&link, test_key().public_key()).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn gated_boolean_true_roundtrips() {
        let root = temp_root("arcalink-gated");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        let link = build_arcalink(
            "demo",
            &lock.files,
            ArcLinkDetails {
                source: ArcLinkSource {
                    repo: "demo/tiny".to_string(),
                    revision: "abc123".to_string(),
                    url: String::new(),
                },
                license: "apache-2.0".to_string(),
                gated: true,
                redistributable: "conditional".to_string(),
            },
            test_key(),
            None,
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        assert!(link.gated);
        let raw = serde_json::to_string(&link).unwrap();
        assert!(raw.contains(r#""gated":true"#));
        let parsed = parse_arcalink(&raw).unwrap();
        verify_arcalink(&parsed, test_key().public_key()).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lock_domain_signature_is_rejected_in_arcalink_domain() {
        let root = temp_root("arcalink-domain");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        let link =
            build_arcalink_for_item(&root, &lock, None, test_key(), None, "2026-12-24T00:00:00Z")
                .unwrap();
        let envelope = arc_link_signing_envelope(&link).unwrap();
        let bytes = crate::trust::to_canonical_bytes(&envelope).unwrap();
        let lock_domain_signature = test_key().sign_bytes(SigningDomain::Lock, &bytes).unwrap();
        let mut cross_domain = link.clone();
        cross_domain.signature = lock_domain_signature;
        assert!(matches!(
            verify_arcalink(&cross_domain, test_key().public_key()),
            Err(TrustError::InvalidSignature(_))
        ));
        let _ = fs::remove_dir_all(&root);
    }
}
