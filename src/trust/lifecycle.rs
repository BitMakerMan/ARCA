use crate::trust::policy::{
    read_keys_file_model, validate_keys_file_model, KeyLifecycleEntry, KeyRecord, KeysFile,
    RevokedRecord, TrustKeys, TrustScope, TRUST_KEYS_SCHEMA,
};
use crate::trust::TrustError;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::{DateTime, SecondsFormat, Utc};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn empty_keys_file() -> KeysFile {
    KeysFile {
        schema: TRUST_KEYS_SCHEMA,
        keys: Vec::new(),
        revoked: Vec::new(),
    }
}

fn parse_timestamp(value: &str, label: &str) -> Result<String, TrustError> {
    let parsed = DateTime::parse_from_rfc3339(value.trim()).map_err(|_| {
        TrustError::InvalidEnvelope(format!("{label} has an invalid RFC3339 timestamp"))
    })?;
    Ok(parsed
        .with_timezone(&Utc)
        .to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn load_mutable(path: &Path) -> Result<KeysFile, TrustError> {
    match read_keys_file_model(path, false)? {
        Some(file) => {
            validate_keys_file_model(&file)?;
            Ok(file)
        }
        None => Ok(empty_keys_file()),
    }
}

fn serialize_keys_file(file: &KeysFile) -> Result<String, TrustError> {
    validate_keys_file_model(file)?;
    let mut body = toml::to_string(file).map_err(|error| {
        TrustError::InvalidEnvelope(format!("cannot serialize trust keys file: {error}"))
    })?;
    if !body.ends_with('\n') {
        body.push('\n');
    }
    if body.contains("PRIVATE KEY") || body.contains("-----BEGIN") {
        return Err(TrustError::InvalidKey(
            "refusing to write private key material to the trust keys policy file".to_string(),
        ));
    }
    Ok(body)
}

fn write_keys_file_atomic(path: &Path, body: &str) -> Result<(), TrustError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("trust-keys.toml");
    let tmp: PathBuf =
        path.with_file_name(format!(".{file_name}.tmp-{}-{counter}", std::process::id()));
    let result = (|| -> Result<(), TrustError> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        #[cfg(windows)]
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn save_keys_file(path: &Path, file: &KeysFile) -> Result<TrustKeys, TrustError> {
    let body = serialize_keys_file(file)?;
    write_keys_file_atomic(path, &body)?;
    validate_keys_file_model(file)
}

pub fn list_keys(
    keys_file: &Path,
    now: DateTime<Utc>,
) -> Result<Vec<KeyLifecycleEntry>, TrustError> {
    let keys = match read_keys_file_model(keys_file, false)? {
        Some(file) => validate_keys_file_model(&file)?,
        None => TrustKeys::default(),
    };
    Ok(keys.lifecycle_entries(now))
}

pub fn add_key(
    keys_file: &Path,
    public_key: &crate::trust::PublicKey,
    name: Option<&str>,
    scopes: &[TrustScope],
    not_after: Option<&str>,
) -> Result<KeyLifecycleEntry, TrustError> {
    if scopes.is_empty() {
        return Err(TrustError::InvalidKey(
            "at least one scope is required (seeding, runner, import)".to_string(),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut scope_names = Vec::new();
    for scope in scopes {
        if *scope == TrustScope::Serving {
            return Err(TrustError::InvalidKey(
                "serving is implicit for any trusted key; use seeding, runner or import"
                    .to_string(),
            ));
        }
        if !seen.insert(*scope) {
            return Err(TrustError::InvalidKey(format!(
                "duplicate scope {:?}",
                scope.as_str()
            )));
        }
        scope_names.push(scope.as_str().to_string());
    }
    let not_after = not_after
        .map(|value| parse_timestamp(value, "not_after"))
        .transpose()?;
    let mut file = load_mutable(keys_file)?;
    let key_id = public_key.key_id().to_string();
    if file
        .keys
        .iter()
        .any(|record| record.key_id.trim() == key_id)
    {
        return Err(TrustError::InvalidKey(format!(
            "trusted key {key_id} already exists in {}",
            keys_file.display()
        )));
    }
    file.keys.push(KeyRecord {
        key_id: key_id.clone(),
        public_key: BASE64.encode(public_key.spki_der()),
        name: name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        scopes: scope_names,
        not_after,
    });
    let keys = save_keys_file(keys_file, &file)?;
    let now = Utc::now();
    keys.lifecycle_entries(now)
        .into_iter()
        .find(|entry| entry.key_id == key_id)
        .ok_or_else(|| TrustError::InvalidEnvelope(format!("key {key_id} missing after write")))
}

pub fn revoke_key(
    keys_file: &Path,
    key_id: &str,
    effective: Option<&str>,
    reason: &str,
) -> Result<KeyLifecycleEntry, TrustError> {
    let key_id = key_id.trim();
    if key_id.is_empty() || !key_id.starts_with("rsa4096:") {
        return Err(TrustError::InvalidEnvelope(
            "revoked key_id must be a non-empty rsa4096: key id".to_string(),
        ));
    }
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(TrustError::InvalidEnvelope(
            "revocation requires a non-empty reason".to_string(),
        ));
    }
    let effective = match effective {
        Some(value) => parse_timestamp(value, "revocation effective")?,
        None => Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    };
    let mut file = load_mutable(keys_file)?;
    if file
        .revoked
        .iter()
        .any(|record| record.key_id.trim() == key_id)
    {
        return Err(TrustError::InvalidEnvelope(format!(
            "key {key_id} already has a revocation record"
        )));
    }
    file.revoked.push(RevokedRecord {
        key_id: key_id.to_string(),
        effective,
        reason: reason.to_string(),
    });
    let keys = save_keys_file(keys_file, &file)?;
    let now = Utc::now();
    keys.lifecycle_entries(now)
        .into_iter()
        .find(|entry| entry.key_id == key_id)
        .ok_or_else(|| {
            TrustError::InvalidEnvelope(format!("key {key_id} missing after revocation"))
        })
}

pub fn retire_key(
    keys_file: &Path,
    key_id: &str,
    not_after: Option<&str>,
) -> Result<KeyLifecycleEntry, TrustError> {
    let key_id = key_id.trim();
    if key_id.is_empty() || !key_id.starts_with("rsa4096:") {
        return Err(TrustError::InvalidEnvelope(
            "retired key_id must be a non-empty rsa4096: key id".to_string(),
        ));
    }
    let not_after = match not_after {
        Some(value) => parse_timestamp(value, "not_after")?,
        None => Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    };
    let mut file = load_mutable(keys_file)?;
    let record = file
        .keys
        .iter_mut()
        .find(|record| record.key_id.trim() == key_id)
        .ok_or_else(|| {
            TrustError::InvalidKey(format!(
                "key {key_id} is not present in {}; add the key before scheduling retirement",
                keys_file.display()
            ))
        })?;
    record.not_after = Some(not_after);
    let keys = save_keys_file(keys_file, &file)?;
    let now = Utc::now();
    keys.lifecycle_entries(now)
        .into_iter()
        .find(|entry| entry.key_id == key_id)
        .ok_or_else(|| {
            TrustError::InvalidEnvelope(format!("key {key_id} missing after retirement"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trust::test_support::{temp_root, test_key};

    fn key_toml() -> &'static crate::trust::SigningKey {
        test_key()
    }

    #[test]
    fn add_list_retire_revoke_preserve_existing_records_and_are_atomic() {
        let root = temp_root("lifecycle");
        let path = root.join("trust-keys.toml");
        let key = key_toml();

        let added = add_key(
            &path,
            key.public_key(),
            Some("Publisher"),
            &[TrustScope::Seeding, TrustScope::Import],
            Some("2099-01-01T00:00:00Z"),
        )
        .unwrap();
        assert_eq!(added.key_id, key.key_id());
        assert_eq!(
            added.state,
            crate::trust::KeyLifecycleState::ScheduledRetirement
        );
        assert!(added.active);
        assert!(!added.overlap);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("not_after = \"2099-01-01T00:00:00Z\""));
        assert!(!raw.contains("PRIVATE KEY"));
        assert!(!raw.contains("BEGIN"));
        assert!(!root.join(".trust-keys.toml.tmp").exists());
        assert_eq!(
            std::fs::read_dir(&root)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
                .count(),
            0
        );

        let entries = list_keys(&path, Utc::now()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].scopes, vec!["seeding", "import"]);

        let retired = retire_key(&path, key.key_id(), Some("2000-01-01T00:00:00Z")).unwrap();
        assert_eq!(retired.state, crate::trust::KeyLifecycleState::Retired);
        assert!(!retired.active);

        let revoked = revoke_key(
            &path,
            key.key_id(),
            Some("2000-01-01T00:00:00Z"),
            "compromised",
        )
        .unwrap();
        assert_eq!(revoked.state, crate::trust::KeyLifecycleState::Revoked);
        assert_eq!(revoked.revocation_reason.as_deref(), Some("compromised"));
        assert!(revoke_key(&path, key.key_id(), None, "again").is_err());
        assert!(add_key(&path, key.public_key(), None, &[TrustScope::Runner], None).is_err());

        let reloaded = TrustKeys::load(&path, true).unwrap();
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded.revocations().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn overlap_reports_multiple_active_keys_and_retirement_states() {
        let root = temp_root("lifecycle-overlap");
        let path = root.join("trust-keys.toml");
        let old = crate::trust::SigningKey::generate().unwrap();
        let new = crate::trust::SigningKey::generate().unwrap();
        add_key(
            &path,
            old.public_key(),
            Some("old"),
            &[TrustScope::Seeding],
            Some("2099-01-01T00:00:00Z"),
        )
        .unwrap();
        add_key(
            &path,
            new.public_key(),
            Some("new"),
            &[TrustScope::Seeding],
            Some("2099-06-01T00:00:00Z"),
        )
        .unwrap();
        let entries = list_keys(&path, Utc::now()).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|entry| entry.active && entry.overlap));
        let keys = TrustKeys::load(&path, true).unwrap();
        assert_eq!(keys.active_key_count(Utc::now()), 2);

        retire_key(&path, old.key_id(), Some("2000-01-01T00:00:00Z")).unwrap();
        let entries = list_keys(&path, Utc::now()).unwrap();
        let old_entry = entries
            .iter()
            .find(|entry| entry.key_id == old.key_id())
            .unwrap();
        let new_entry = entries
            .iter()
            .find(|entry| entry.key_id == new.key_id())
            .unwrap();
        assert_eq!(old_entry.state, crate::trust::KeyLifecycleState::Retired);
        assert!(!old_entry.overlap);
        assert!(new_entry.active);
        assert!(!new_entry.overlap);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_existing_content_is_rejected_without_rewriting_the_file() {
        let root = temp_root("lifecycle-invalid");
        let path = root.join("trust-keys.toml");
        let invalid = "schema = 1\n\n[[keys]]\nkey_id = \"rsa4096:bad\"\npublic_key = \"!!!\"\nscopes = [\"import\"]\n";
        std::fs::write(&path, invalid).unwrap();
        let err = add_key(
            &path,
            key_toml().public_key(),
            None,
            &[TrustScope::Import],
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("public_key"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);

        let private = "schema = 1\n# -----BEGIN PRIVATE KEY-----\n";
        std::fs::write(&path, private).unwrap();
        let err = list_keys(&path, Utc::now()).unwrap_err().to_string();
        assert!(err.contains("private keys are not allowed"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), private);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn not_after_and_revocation_timestamps_are_strictly_validated() {
        let root = temp_root("lifecycle-dates");
        let path = root.join("trust-keys.toml");
        let key = key_toml();
        assert!(add_key(
            &path,
            key.public_key(),
            None,
            &[TrustScope::Import],
            Some("not-a-date"),
        )
        .is_err());
        assert!(revoke_key(&path, key.key_id(), Some("not-a-date"), "compromised").is_err());
        assert!(revoke_key(&path, key.key_id(), None, "   ").is_err());
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
