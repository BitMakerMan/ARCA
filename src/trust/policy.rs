use crate::archive::{safe_id, Lock, ManifestItem};
use crate::config::Config;
use crate::trust::arcalink::{validate_arcalink, verify_arcalink_signature, ArcLink};
use crate::trust::content_root::{from_entries, validate_normalized_path};
use crate::trust::crypto::PublicKey;
use crate::trust::payload::{canonical_files_from_entries, validate_signed_at, TrustFile};
use crate::trust::quarantine::BlockedItem;
use crate::trust::sidecar::{
    read_lock_sidecar, validate_lock_sidecar_format, verify_lock_sidecar_signature,
    verify_sidecar_against_lock, LockSidecar,
};
use crate::trust::verify::verify_item_content_root;
use crate::trust::TrustError;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const TRUST_KEYS_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustMode {
    LocalOnly,
    LanTrusted,
    Strict,
}

impl TrustMode {
    pub fn parse(value: &str) -> Result<Self, TrustError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "local_only" => Ok(Self::LocalOnly),
            "lan_trusted" => Ok(Self::LanTrusted),
            "strict" => Ok(Self::Strict),
            other => Err(TrustError::InvalidEnvelope(format!(
                "trust.mode must be local_only, lan_trusted or strict (got {other:?})"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalOnly => "local_only",
            Self::LanTrusted => "lan_trusted",
            Self::Strict => "strict",
        }
    }

    pub fn requires_signatures(self) -> bool {
        !matches!(self, Self::LocalOnly)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustScope {
    Seeding,
    Runner,
    Import,
    Serving,
}

impl TrustScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Seeding => "seeding",
            Self::Runner => "runner",
            Self::Import => "import",
            Self::Serving => "serving",
        }
    }

    pub(crate) fn parse_policy_scope(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "seeding" => Some(Self::Seeding),
            "runner" => Some(Self::Runner),
            "import" => Some(Self::Import),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyReason {
    Trusted,
    Unsigned,
    UnknownKey,
    RevokedKey,
    RetiredKey,
    SignatureMismatch,
    ContentMismatch,
    MalformedDescriptor,
    Quarantined,
    FreshnessStale,
    RevisionMismatch,
    ScopeMismatch,
}

impl PolicyReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Unsigned => "unsigned",
            Self::UnknownKey => "unknown_key",
            Self::RevokedKey => "revoked_key",
            Self::RetiredKey => "retired_key",
            Self::SignatureMismatch => "signature_mismatch",
            Self::ContentMismatch => "content_mismatch",
            Self::MalformedDescriptor => "malformed_descriptor",
            Self::Quarantined => "quarantined",
            Self::FreshnessStale => "freshness_stale",
            Self::RevisionMismatch => "revision_mismatch",
            Self::ScopeMismatch => "scope_mismatch",
        }
    }

    pub fn requires_quarantine(&self) -> bool {
        matches!(
            self,
            Self::RevokedKey
                | Self::RetiredKey
                | Self::SignatureMismatch
                | Self::ContentMismatch
                | Self::MalformedDescriptor
                | Self::FreshnessStale
                | Self::RevisionMismatch
        )
    }
}

impl std::fmt::Display for PolicyReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyOutcome {
    pub allowed: bool,
    pub verified: bool,
    pub blocked: bool,
    pub reason: PolicyReason,
    pub item_id: String,
    pub scope: TrustScope,
    pub mode: TrustMode,
    pub key_id: Option<String>,
    pub content_root: Option<String>,
    pub detail: Option<String>,
}

impl PolicyOutcome {
    pub fn quarantine_recommended(&self) -> bool {
        self.reason.requires_quarantine()
    }

    fn deny(
        &self,
        reason: PolicyReason,
        key_id: Option<String>,
        content_root: Option<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            allowed: false,
            verified: false,
            blocked: reason == PolicyReason::Quarantined || reason.requires_quarantine(),
            reason,
            item_id: self.item_id.clone(),
            scope: self.scope,
            mode: self.mode,
            key_id,
            content_root,
            detail,
        }
    }

    fn allow(
        &self,
        reason: PolicyReason,
        verified: bool,
        key_id: Option<String>,
        content_root: Option<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            allowed: true,
            verified,
            blocked: false,
            reason,
            item_id: self.item_id.clone(),
            scope: self.scope,
            mode: self.mode,
            key_id,
            content_root,
            detail,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TrustDenied {
    pub outcome: PolicyOutcome,
}

impl std::fmt::Display for TrustDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "trust policy denied {} for item {}: {}",
            self.outcome.scope.as_str(),
            self.outcome.item_id,
            self.outcome.reason.as_str()
        )?;
        if let Some(key_id) = &self.outcome.key_id {
            write!(f, " (key {key_id})")?;
        }
        if let Some(detail) = &self.outcome.detail {
            write!(f, ": {detail}")?;
        }
        Ok(())
    }
}

impl std::error::Error for TrustDenied {}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeysFile {
    pub(crate) schema: u32,
    #[serde(default)]
    pub(crate) keys: Vec<KeyRecord>,
    #[serde(default)]
    pub(crate) revoked: Vec<RevokedRecord>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeyRecord {
    pub(crate) key_id: String,
    pub(crate) public_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
    pub(crate) scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) not_after: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RevokedRecord {
    pub(crate) key_id: String,
    pub(crate) effective: String,
    pub(crate) reason: String,
}

#[derive(Debug, Clone)]
pub struct TrustedKey {
    pub key_id: String,
    pub public_key: PublicKey,
    pub name: Option<String>,
    pub scopes: BTreeSet<TrustScope>,
    pub not_after: Option<DateTime<Utc>>,
}

impl TrustedKey {
    pub fn allows(&self, scope: TrustScope) -> bool {
        match scope {
            TrustScope::Serving => !self.scopes.is_empty(),
            _ => self.scopes.contains(&scope),
        }
    }

    pub fn is_retired(&self, now: DateTime<Utc>) -> bool {
        self.not_after.is_some_and(|not_after| now >= not_after)
    }

    pub fn scope_names(&self) -> Vec<&'static str> {
        self.scopes.iter().map(|scope| scope.as_str()).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyLifecycleState {
    Active,
    ScheduledRetirement,
    Retired,
    ScheduledRevocation,
    Revoked,
}

impl KeyLifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::ScheduledRetirement => "scheduled_retirement",
            Self::Retired => "retired",
            Self::ScheduledRevocation => "scheduled_revocation",
            Self::Revoked => "revoked",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyLifecycleEntry {
    pub key_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    pub public_key_present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_after: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revocation_effective: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revocation_reason: Option<String>,
    pub state: KeyLifecycleState,
    pub active: bool,
    pub overlap: bool,
}

#[derive(Debug, Clone)]
pub struct Revocation {
    pub key_id: String,
    pub effective: DateTime<Utc>,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct TrustKeys {
    keys: BTreeMap<String, TrustedKey>,
    revocations: BTreeMap<String, Revocation>,
}

pub(crate) fn read_keys_file_model(
    path: &Path,
    required: bool,
) -> Result<Option<KeysFile>, TrustError> {
    if !path.exists() {
        if required {
            return Err(TrustError::InvalidEnvelope(format!(
                "trust keys file {} is missing while the configured trust mode requires signatures",
                path.display()
            )));
        }
        return Ok(None);
    }
    let raw = std::fs::read_to_string(path)?;
    let raw = raw.trim_start_matches('\u{feff}');
    if raw.contains("PRIVATE KEY") || raw.contains("-----BEGIN") {
        return Err(TrustError::InvalidKey(
            "private keys are not allowed in trust keys policy files".to_string(),
        ));
    }
    let file: KeysFile = toml::from_str(raw).map_err(|error| {
        TrustError::InvalidEnvelope(format!(
            "invalid trust keys file {}: {error}",
            path.display()
        ))
    })?;
    Ok(Some(file))
}

pub(crate) fn validate_keys_file_model(file: &KeysFile) -> Result<TrustKeys, TrustError> {
    if file.schema != TRUST_KEYS_SCHEMA {
        return Err(TrustError::UnsupportedSchema {
            expected: TRUST_KEYS_SCHEMA,
            actual: file.schema,
        });
    }
    let mut keys = BTreeMap::new();
    for record in &file.keys {
        let key_id = record.key_id.trim().to_string();
        if key_id.is_empty() {
            return Err(TrustError::InvalidKey(
                "trust keys entry has an empty key_id".to_string(),
            ));
        }
        if !key_id.starts_with("rsa4096:") {
            return Err(TrustError::InvalidKey(format!(
                "key_id {key_id:?} must use the rsa4096: prefix"
            )));
        }
        if keys.contains_key(&key_id) {
            return Err(TrustError::InvalidKey(format!(
                "duplicate trusted key_id {key_id}"
            )));
        }
        let der = BASE64.decode(record.public_key.trim()).map_err(|_| {
            TrustError::InvalidKey(format!(
                "key {key_id} public_key is not valid standard base64 SPKI DER"
            ))
        })?;
        let public_key = PublicKey::from_spki_der(&der)
            .map_err(|error| TrustError::InvalidKey(format!("key {key_id}: {error}")))?;
        if public_key.key_id() != key_id {
            return Err(TrustError::InvalidKey(format!(
                "key_id {key_id} does not match SHA-256 of public_key SPKI DER ({})",
                public_key.key_id()
            )));
        }
        if record.scopes.is_empty() {
            return Err(TrustError::InvalidKey(format!(
                "key {key_id} must list at least one scope (seeding, runner, import)"
            )));
        }
        let mut scopes = BTreeSet::new();
        for scope in &record.scopes {
            let parsed = TrustScope::parse_policy_scope(scope).ok_or_else(|| {
                TrustError::InvalidKey(format!(
                    "key {key_id} has invalid scope {scope:?} (allowed: seeding, runner, import)"
                ))
            })?;
            if !scopes.insert(parsed) {
                return Err(TrustError::InvalidKey(format!(
                    "key {key_id} lists duplicate scope {scope:?}"
                )));
            }
        }
        let not_after = record
            .not_after
            .as_deref()
            .map(|value| {
                DateTime::parse_from_rfc3339(value.trim())
                    .map(|parsed| parsed.with_timezone(&Utc))
                    .map_err(|_| {
                        TrustError::InvalidEnvelope(format!(
                            "key {key_id} has an invalid RFC3339 not_after timestamp"
                        ))
                    })
            })
            .transpose()?;
        let name = record
            .name
            .as_deref()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        keys.insert(
            key_id.clone(),
            TrustedKey {
                key_id,
                public_key,
                name,
                scopes,
                not_after,
            },
        );
    }
    let mut revocations = BTreeMap::new();
    for record in &file.revoked {
        let key_id = record.key_id.trim().to_string();
        if key_id.is_empty() || !key_id.starts_with("rsa4096:") {
            return Err(TrustError::InvalidEnvelope(format!(
                "revoked key_id {key_id:?} must be a non-empty rsa4096: key id"
            )));
        }
        if revocations.contains_key(&key_id) {
            return Err(TrustError::InvalidEnvelope(format!(
                "duplicate revocation for key_id {key_id}"
            )));
        }
        let effective = DateTime::parse_from_rfc3339(record.effective.trim())
            .map_err(|_| {
                TrustError::InvalidEnvelope(format!(
                    "revocation for {key_id} has an invalid RFC3339 effective timestamp"
                ))
            })?
            .with_timezone(&Utc);
        let reason = record.reason.trim().to_string();
        if reason.is_empty() {
            return Err(TrustError::InvalidEnvelope(format!(
                "revocation for {key_id} requires a reason"
            )));
        }
        revocations.insert(
            key_id.clone(),
            Revocation {
                key_id,
                effective,
                reason,
            },
        );
    }
    Ok(TrustKeys { keys, revocations })
}

impl TrustKeys {
    pub fn load(path: &Path, required: bool) -> Result<Self, TrustError> {
        match read_keys_file_model(path, required)? {
            Some(file) => validate_keys_file_model(&file),
            None => Ok(Self::default()),
        }
    }

    pub fn key(&self, key_id: &str) -> Option<&TrustedKey> {
        self.keys.get(key_id)
    }

    pub fn revocation(&self, key_id: &str) -> Option<&Revocation> {
        self.revocations.get(key_id)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn active_key_count(&self, now: DateTime<Utc>) -> usize {
        self.keys
            .values()
            .filter(|key| {
                !key.is_retired(now)
                    && !self
                        .revocations
                        .get(&key.key_id)
                        .is_some_and(|revocation| now >= revocation.effective)
            })
            .count()
    }

    pub fn lifecycle_entries(&self, now: DateTime<Utc>) -> Vec<KeyLifecycleEntry> {
        let active_count = self.active_key_count(now);
        let mut entries = Vec::new();
        for key in self.keys.values() {
            let revocation = self.revocations.get(&key.key_id);
            let revoked_active = revocation.is_some_and(|record| now >= record.effective);
            let retirement_scheduled = key.not_after.is_some_and(|value| now < value);
            let state = if revoked_active {
                KeyLifecycleState::Revoked
            } else if key.is_retired(now) {
                KeyLifecycleState::Retired
            } else if revocation.is_some() {
                KeyLifecycleState::ScheduledRevocation
            } else if retirement_scheduled {
                KeyLifecycleState::ScheduledRetirement
            } else {
                KeyLifecycleState::Active
            };
            let active = !revoked_active && !key.is_retired(now);
            entries.push(KeyLifecycleEntry {
                key_id: key.key_id.clone(),
                name: key.name.clone(),
                scopes: key.scope_names().into_iter().map(str::to_string).collect(),
                public_key_present: true,
                not_after: key.not_after.map(|value| value.to_rfc3339()),
                revocation_effective: revocation.map(|value| value.effective.to_rfc3339()),
                revocation_reason: revocation.map(|value| value.reason.clone()),
                state,
                active,
                overlap: active && active_count > 1,
            });
        }
        for revocation in self.revocations.values() {
            if self.keys.contains_key(&revocation.key_id) {
                continue;
            }
            let active = now < revocation.effective;
            entries.push(KeyLifecycleEntry {
                key_id: revocation.key_id.clone(),
                name: None,
                scopes: Vec::new(),
                public_key_present: false,
                not_after: None,
                revocation_effective: Some(revocation.effective.to_rfc3339()),
                revocation_reason: Some(revocation.reason.clone()),
                state: if active {
                    KeyLifecycleState::ScheduledRevocation
                } else {
                    KeyLifecycleState::Revoked
                },
                active: false,
                overlap: false,
            });
        }
        entries.sort_by(|left, right| left.key_id.cmp(&right.key_id));
        entries
    }

    pub fn key_state(&self, key_id: &str, now: DateTime<Utc>) -> Option<KeyLifecycleState> {
        self.lifecycle_entries(now)
            .into_iter()
            .find(|entry| entry.key_id == key_id)
            .map(|entry| entry.state)
    }

    pub fn keys(&self) -> impl Iterator<Item = &TrustedKey> {
        self.keys.values()
    }

    pub fn revocations(&self) -> impl Iterator<Item = &Revocation> {
        self.revocations.values()
    }
}

#[derive(Debug, Clone)]
pub struct TrustPolicy {
    mode: TrustMode,
    keys_file: PathBuf,
    quarantine: bool,
    require_for_sharing: bool,
    require_for_runner: bool,
    max_signature_age_secs: Option<u64>,
    require_current_revision: bool,
    keys: TrustKeys,
}

impl TrustPolicy {
    pub fn from_config(config: &Config) -> Result<Self, TrustError> {
        let mode = TrustMode::parse(&config.trust.mode)?;
        let keys_file = config.trust.keys_file.clone();
        let keys = TrustKeys::load(&keys_file, mode.requires_signatures())?;
        let max_signature_age_secs = config
            .trust
            .max_signature_age_secs
            .filter(|seconds| *seconds > 0);
        Ok(Self {
            mode,
            keys_file,
            quarantine: config.trust.quarantine,
            require_for_sharing: config.trust.require_for_sharing,
            require_for_runner: config.trust.require_for_runner,
            max_signature_age_secs,
            require_current_revision: config.trust.require_current_revision,
            keys,
        })
    }

    pub fn local_only() -> Self {
        Self {
            mode: TrustMode::LocalOnly,
            keys_file: PathBuf::new(),
            quarantine: true,
            require_for_sharing: false,
            require_for_runner: false,
            max_signature_age_secs: None,
            require_current_revision: false,
            keys: TrustKeys::default(),
        }
    }

    pub fn mode(&self) -> TrustMode {
        self.mode
    }

    pub fn keys_file(&self) -> &Path {
        &self.keys_file
    }

    pub fn quarantine(&self) -> bool {
        self.quarantine
    }

    pub fn keys(&self) -> &TrustKeys {
        &self.keys
    }

    pub fn max_signature_age_secs(&self) -> Option<u64> {
        self.max_signature_age_secs
    }

    pub fn require_current_revision(&self) -> bool {
        self.require_current_revision
    }

    pub fn requires_signature(&self, scope: TrustScope) -> bool {
        if self.mode.requires_signatures() {
            return true;
        }
        match scope {
            TrustScope::Seeding => self.require_for_sharing,
            TrustScope::Runner => self.require_for_runner,
            TrustScope::Import | TrustScope::Serving => false,
        }
    }

    pub fn evaluate_no_lock(&self, item_id: &str, scope: TrustScope) -> PolicyOutcome {
        let base = self.base_outcome(item_id, scope);
        if self.requires_signature(scope) {
            base.deny(
                PolicyReason::Unsigned,
                None,
                None,
                Some("no signed lock sidecar is available".to_string()),
            )
        } else {
            base.allow(PolicyReason::Unsigned, false, None, None, None)
        }
    }

    pub fn evaluate_lock_at(
        &self,
        volume_root: &Path,
        lock: &Lock,
        item: Option<&ManifestItem>,
        scope: TrustScope,
        blocked: Option<&BlockedItem>,
        verify_disk: bool,
    ) -> PolicyOutcome {
        if let Some(blocked) = blocked {
            let base = self.base_outcome(&lock.id, scope);
            return base.deny(
                PolicyReason::Quarantined,
                blocked.key_id.clone(),
                blocked.content_root.clone(),
                Some(format!(
                    "item was blocked by trust policy at {}: {}",
                    blocked.recorded_at, blocked.reason
                )),
            );
        }
        let sidecar_result = read_lock_sidecar(volume_root, &lock.id);
        let (sidecar, parse_error) = match sidecar_result {
            Ok(sidecar) => (sidecar, None),
            Err(error) => (None, Some(error.to_string())),
        };
        let disk_root = verify_disk.then_some(volume_root);
        self.evaluate_sidecar_record(
            &lock.id,
            lock,
            item,
            sidecar.as_ref(),
            parse_error.as_deref(),
            scope,
            disk_root,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_with_sidecar(
        &self,
        item_id: &str,
        lock: &Lock,
        item: Option<&ManifestItem>,
        sidecar: Option<&LockSidecar>,
        parse_error: Option<&str>,
        scope: TrustScope,
        blocked: Option<&BlockedItem>,
        disk_root: Option<&Path>,
    ) -> PolicyOutcome {
        if let Some(blocked) = blocked {
            let base = self.base_outcome(item_id, scope);
            return base.deny(
                PolicyReason::Quarantined,
                blocked.key_id.clone(),
                blocked.content_root.clone(),
                Some(format!(
                    "item was blocked by trust policy at {}: {}",
                    blocked.recorded_at, blocked.reason
                )),
            );
        }
        self.evaluate_sidecar_record(item_id, lock, item, sidecar, parse_error, scope, disk_root)
    }

    pub fn evaluate_remote(
        &self,
        item_id: &str,
        lock: &Lock,
        sidecar_value: Option<&serde_json::Value>,
        parse_error: Option<&str>,
        scope: TrustScope,
        blocked: Option<&BlockedItem>,
    ) -> PolicyOutcome {
        if let Some(blocked) = blocked {
            let base = self.base_outcome(item_id, scope);
            return base.deny(
                PolicyReason::Quarantined,
                blocked.key_id.clone(),
                blocked.content_root.clone(),
                Some(format!(
                    "item was blocked by trust policy at {}: {}",
                    blocked.recorded_at, blocked.reason
                )),
            );
        }
        let (sidecar, parse_error) = match (sidecar_value, parse_error) {
            (Some(value), None) => match serde_json::from_value::<LockSidecar>(value.clone()) {
                Ok(sidecar) => (Some(sidecar), None),
                Err(error) => (
                    None,
                    Some(format!("malformed lock sidecar in remote item: {error}")),
                ),
            },
            (_, Some(error)) => (None, Some(error.to_string())),
            (None, None) => (None, None),
        };
        self.evaluate_sidecar_record(
            item_id,
            lock,
            None,
            sidecar.as_ref(),
            parse_error.as_deref(),
            scope,
            None,
        )
    }

    pub fn evaluate_arcalink(&self, link: &ArcLink, scope: TrustScope) -> PolicyOutcome {
        let base = self.base_outcome(&link.item_id, scope);
        let key_id = Some(link.publisher.key_id.clone()).filter(|value| !value.trim().is_empty());
        let content_root = Some(link.content_root.clone()).filter(|value| !value.trim().is_empty());
        if let Err(error) = validate_arcalink(link) {
            return base.deny(
                PolicyReason::MalformedDescriptor,
                key_id,
                content_root,
                Some(error.to_string()),
            );
        }
        let now = Utc::now();
        if let Some(revocation) = self.keys.revocation(&link.publisher.key_id) {
            if now >= revocation.effective {
                return base.deny(
                    PolicyReason::RevokedKey,
                    key_id,
                    content_root,
                    Some(format!(
                        "revoked since {}: {}",
                        revocation.effective.to_rfc3339(),
                        revocation.reason
                    )),
                );
            }
        }
        let trusted = self.keys.key(&link.publisher.key_id);
        let Some(trusted) = trusted else {
            if self.requires_signature(scope) {
                return base.deny(
                    PolicyReason::UnknownKey,
                    key_id,
                    content_root,
                    Some("publisher key is not in the trusted keys file".to_string()),
                );
            }
            return base.allow(PolicyReason::UnknownKey, false, key_id, content_root, None);
        };
        if let Some(not_after) = trusted.not_after {
            if now >= not_after {
                return base.deny(
                    PolicyReason::RetiredKey,
                    key_id,
                    content_root,
                    Some(format!(
                        "key was retired at {}; re-sign with an active key",
                        not_after.to_rfc3339()
                    )),
                );
            }
        }
        if !trusted.allows(scope) && self.requires_signature(scope) {
            return base.deny(
                PolicyReason::ScopeMismatch,
                key_id,
                content_root,
                Some(format!(
                    "key {} is not trusted for scope {}",
                    trusted.key_id,
                    scope.as_str()
                )),
            );
        }
        if let Some(max_age) = self.max_signature_age_secs {
            let signed_at = match DateTime::parse_from_rfc3339(link.signed_at.trim()) {
                Ok(value) => value.with_timezone(&Utc),
                Err(_) => {
                    return base.deny(
                        PolicyReason::MalformedDescriptor,
                        key_id,
                        content_root,
                        Some("signed_at is not a valid RFC3339 timestamp".to_string()),
                    )
                }
            };
            let age = now.signed_duration_since(signed_at).num_seconds();
            if age > max_age as i64 {
                return base.deny(
                    PolicyReason::FreshnessStale,
                    key_id,
                    content_root,
                    Some(format!(
                        "signature age {age}s exceeds max_signature_age_secs {max_age}"
                    )),
                );
            }
        }
        if let Err(error) = verify_arcalink_signature(link, &trusted.public_key) {
            return base.deny(
                PolicyReason::SignatureMismatch,
                key_id,
                content_root,
                Some(error.to_string()),
            );
        }
        base.allow(PolicyReason::Trusted, true, key_id, content_root, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_sidecar_record(
        &self,
        item_id: &str,
        lock: &Lock,
        item: Option<&ManifestItem>,
        sidecar: Option<&LockSidecar>,
        parse_error: Option<&str>,
        scope: TrustScope,
        disk_root: Option<&Path>,
    ) -> PolicyOutcome {
        let base = self.base_outcome(item_id, scope);
        if let Some(error) = parse_error {
            return base.deny(
                PolicyReason::MalformedDescriptor,
                None,
                None,
                Some(error.to_string()),
            );
        }
        let Some(sidecar) = sidecar else {
            if self.requires_signature(scope) {
                return base.deny(
                    PolicyReason::Unsigned,
                    None,
                    None,
                    Some("no signed lock sidecar is present".to_string()),
                );
            }
            return base.allow(PolicyReason::Unsigned, false, None, None, None);
        };
        let key_id = Some(sidecar.publisher.key_id.clone());
        let content_root = Some(sidecar.content_root.clone());
        if let Err(error) = validate_lock_sidecar_format(sidecar) {
            return base.deny(
                PolicyReason::MalformedDescriptor,
                key_id,
                content_root,
                Some(error.to_string()),
            );
        }
        if sidecar.publisher.key_id.trim().is_empty() {
            return base.deny(
                PolicyReason::MalformedDescriptor,
                key_id,
                content_root,
                Some("publisher.key_id is empty".to_string()),
            );
        }
        let now = Utc::now();
        if let Some(revocation) = self.keys.revocation(&sidecar.publisher.key_id) {
            if now >= revocation.effective {
                return base.deny(
                    PolicyReason::RevokedKey,
                    key_id,
                    content_root,
                    Some(format!(
                        "revoked since {}: {}",
                        revocation.effective.to_rfc3339(),
                        revocation.reason
                    )),
                );
            }
        }
        let trusted = self.keys.key(&sidecar.publisher.key_id);
        let Some(trusted) = trusted else {
            if self.requires_signature(scope) {
                return base.deny(
                    PolicyReason::UnknownKey,
                    key_id,
                    content_root,
                    Some("publisher key is not in the trusted keys file".to_string()),
                );
            }
            return match verify_sidecar_against_lock(lock, sidecar) {
                Ok(_) => base.allow(PolicyReason::UnknownKey, false, key_id, content_root, None),
                Err(error) => base.deny(
                    PolicyReason::ContentMismatch,
                    key_id,
                    content_root,
                    Some(error.to_string()),
                ),
            };
        };
        if let Some(not_after) = trusted.not_after {
            if now >= not_after {
                return base.deny(
                    PolicyReason::RetiredKey,
                    key_id,
                    content_root,
                    Some(format!(
                        "key was retired at {}; re-sign with an active key",
                        not_after.to_rfc3339()
                    )),
                );
            }
        }
        if !trusted.allows(scope) && self.requires_signature(scope) {
            return base.deny(
                PolicyReason::ScopeMismatch,
                key_id,
                content_root,
                Some(format!(
                    "key {} is not trusted for scope {}",
                    trusted.key_id,
                    scope.as_str()
                )),
            );
        }
        if let Some(max_age) = self.max_signature_age_secs {
            let signed_at = match DateTime::parse_from_rfc3339(sidecar.payload.signed_at.trim()) {
                Ok(value) => value.with_timezone(&Utc),
                Err(_) => {
                    return base.deny(
                        PolicyReason::MalformedDescriptor,
                        key_id,
                        content_root,
                        Some("signed_at is not a valid RFC3339 timestamp".to_string()),
                    )
                }
            };
            let age = now.signed_duration_since(signed_at).num_seconds();
            if age > max_age as i64 {
                return base.deny(
                    PolicyReason::FreshnessStale,
                    key_id,
                    content_root,
                    Some(format!(
                        "signature age {age}s exceeds max_signature_age_secs {max_age}"
                    )),
                );
            }
        }
        if let Err(error) = verify_lock_sidecar_signature(sidecar, &trusted.public_key) {
            return base.deny(
                PolicyReason::SignatureMismatch,
                key_id,
                content_root,
                Some(error.to_string()),
            );
        }
        if sidecar.item_id != lock.id || sidecar.payload.id != lock.id {
            return base.deny(
                PolicyReason::ContentMismatch,
                key_id,
                content_root,
                Some("sidecar item id does not match the lock".to_string()),
            );
        }
        if sidecar.payload.repo != lock.repo
            || sidecar.payload.commit != lock.commit
            || sidecar.payload.revision_requested != lock.revision_requested
        {
            return base.deny(
                PolicyReason::RevisionMismatch,
                key_id,
                content_root,
                Some("signed repo/commit/revision differs from the current lock".to_string()),
            );
        }
        if self.require_current_revision {
            if let Some(item) = item {
                if let Some(requested) = item
                    .revision
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    if requested != sidecar.payload.revision_requested
                        && requested != sidecar.payload.commit
                    {
                        return base.deny(
                            PolicyReason::RevisionMismatch,
                            key_id,
                            content_root,
                            Some(format!(
                                "manifest revision {requested} differs from signed revision {}",
                                sidecar.payload.revision_requested
                            )),
                        );
                    }
                }
            }
        }
        if let Err(error) = verify_sidecar_against_lock(lock, sidecar) {
            return base.deny(
                PolicyReason::ContentMismatch,
                key_id,
                content_root,
                Some(error.to_string()),
            );
        }
        if let Some(disk_root) = disk_root {
            match verify_item_content_root(disk_root, lock) {
                Ok(disk) => {
                    if disk.as_prefixed() != sidecar.content_root {
                        return base.deny(
                            PolicyReason::ContentMismatch,
                            key_id,
                            content_root,
                            Some("files on disk do not match the signed content root".to_string()),
                        );
                    }
                }
                Err(error) => {
                    return base.deny(
                        PolicyReason::ContentMismatch,
                        key_id,
                        content_root,
                        Some(format!("cannot verify item content root: {error}")),
                    );
                }
            }
        }
        base.allow(PolicyReason::Trusted, true, key_id, content_root, None)
    }

    fn base_outcome(&self, item_id: &str, scope: TrustScope) -> PolicyOutcome {
        PolicyOutcome {
            allowed: false,
            verified: false,
            blocked: false,
            reason: PolicyReason::Unsigned,
            item_id: item_id.to_string(),
            scope,
            mode: self.mode,
            key_id: None,
            content_root: None,
            detail: None,
        }
    }
}

pub fn key_id_from_lock_sidecar(sidecar: &LockSidecar) -> Option<String> {
    Some(sidecar.publisher.key_id.clone())
}

pub fn validate_policy_lock_shape(lock: &Lock) -> Result<(), TrustError> {
    if !safe_id(&lock.id) {
        return Err(TrustError::InvalidItemId(lock.id.clone()));
    }
    let files: Vec<TrustFile> = canonical_files_from_entries(&lock.files)?;
    let _ = from_entries(&files.iter().map(TrustFile::to_entry).collect::<Vec<_>>())?;
    for file in &files {
        validate_normalized_path(&file.path, &file.path)?;
        validate_signed_at("2026-01-01T00:00:00Z")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{FileEntry, Lock};
    use crate::config::{Config, TrustConfig};
    use crate::trust::arcalink::{build_arcalink, ArcLinkDetails, ArcLinkSource};
    use crate::trust::quarantine::{quarantine_item, recover_item, QuarantineRequest, TrustStore};
    use crate::trust::sidecar::{
        build_lock_sidecar, lock_signing_envelope, read_lock_sidecar, write_lock_sidecar,
    };
    use crate::trust::test_support::{temp_root, test_key, test_key_second};
    use crate::trust::verify::verify_item_content_root;
    use crate::trust::SigningDomain;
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

    fn signed_item() -> (PathBuf, Lock) {
        let root = temp_root("policy-signed");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        let content_root = verify_item_content_root(&root, &lock).unwrap();
        let sidecar = build_lock_sidecar(
            &lock,
            &content_root,
            test_key(),
            Some("Publisher"),
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        write_lock_sidecar(&root, true, &sidecar).unwrap();
        (root, lock)
    }

    fn policy(mode: TrustMode, keys: TrustKeys) -> TrustPolicy {
        TrustPolicy {
            mode,
            keys_file: PathBuf::new(),
            quarantine: true,
            require_for_sharing: false,
            require_for_runner: false,
            max_signature_age_secs: None,
            require_current_revision: false,
            keys,
        }
    }

    fn key_record(
        key: &crate::trust::SigningKey,
        scopes: &[&str],
        not_after: Option<&str>,
    ) -> KeyRecord {
        KeyRecord {
            key_id: key.key_id().to_string(),
            public_key: BASE64.encode(key.public_key().spki_der()),
            name: Some("Test".to_string()),
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
            not_after: not_after.map(str::to_string),
        }
    }

    fn keys_model(keys: Vec<KeyRecord>, revoked: Vec<RevokedRecord>) -> TrustKeys {
        validate_keys_file_model(&KeysFile {
            schema: 1,
            keys,
            revoked,
        })
        .unwrap()
    }

    fn keys_with_test_key(scopes: &[&str]) -> TrustKeys {
        let root = temp_root("policy-keys");
        let key = test_key();
        let der = BASE64.encode(key.public_key().spki_der());
        let scopes_toml = scopes
            .iter()
            .map(|scope| format!("\"{scope}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let body = format!(
            "schema = 1\n\n[[keys]]\nkey_id = \"{}\"\npublic_key = \"{}\"\nname = \"Test\"\nscopes = [{scopes_toml}]\n",
            key.key_id(),
            der
        );
        let path = root.join("trust-keys.toml");
        fs::write(&path, body).unwrap();
        let keys = TrustKeys::load(&path, true).unwrap();
        let _ = fs::remove_dir_all(&root);
        keys
    }

    #[test]
    fn keys_file_parses_and_derives_matching_key_id() {
        let keys = keys_with_test_key(&["seeding", "runner", "import"]);
        let key = keys.key(test_key().key_id()).expect("trusted key");
        assert_eq!(key.name.as_deref(), Some("Test"));
        assert!(key.allows(TrustScope::Seeding));
        assert!(key.allows(TrustScope::Runner));
        assert!(key.allows(TrustScope::Import));
        assert!(key.allows(TrustScope::Serving));
    }

    #[test]
    fn keys_file_rejects_bad_schema_mismatch_non_4096_private_and_scopes() {
        let root = temp_root("policy-bad-keys");
        let key = test_key();
        let der = BASE64.encode(key.public_key().spki_der());
        let path = root.join("trust-keys.toml");

        let cases = [
            (
                "schema = 2\n",
                "trust schema 2 not supported",
            ),
            (
                "schema = 1\n\n[[keys]]\nkey_id = \"rsa4096:deadbeef\"\npublic_key = \"!!!\"\nscopes = [\"import\"]\n",
                "public_key",
            ),
            (
                &format!(
                    "schema = 1\n\n[[keys]]\nkey_id = \"rsa4096:{}\"\npublic_key = \"{}\"\nscopes = [\"import\"]\n",
                    "0".repeat(64),
                    der
                ),
                "does not match",
            ),
            (
                &format!(
                    "schema = 1\n\n[[keys]]\nkey_id = \"{}\"\npublic_key = \"{}\"\nscopes = [\"bogus\"]\n",
                    key.key_id(),
                    der
                ),
                "invalid scope",
            ),
            (
                &format!(
                    "schema = 1\n\n[[keys]]\nkey_id = \"{}\"\npublic_key = \"{}\"\nscopes = []\n",
                    key.key_id(),
                    der
                ),
                "at least one scope",
            ),
            (
                &format!(
                    "schema = 1\n\n[[keys]]\nkey_id = \"{}\"\npublic_key = \"{}\"\nprivate_key = \"secret\"\nscopes = [\"import\"]\n",
                    key.key_id(),
                    der
                ),
                "invalid trust keys file",
            ),
            (
                "schema = 1\n# -----BEGIN PRIVATE KEY-----\n",
                "private keys are not allowed",
            ),
        ];
        for (body, expected) in cases {
            fs::write(&path, body).unwrap();
            let error = TrustKeys::load(&path, true).unwrap_err().to_string();
            assert!(error.contains(expected), "{expected}: {error}");
        }

        let mut rng = rand_core::OsRng;
        let small = rsa::RsaPrivateKey::new(&mut rng, 2048).unwrap();
        let public = rsa::RsaPublicKey::from(&small);
        use rsa::pkcs8::EncodePublicKey as _;
        let small_der = public.to_public_key_der().unwrap();
        let small_b64 = BASE64.encode(small_der.as_bytes());
        let small_id = format!(
            "rsa4096:{}",
            hex::encode(Sha256::digest(small_der.as_bytes()))
        );
        fs::write(
            &path,
            format!(
                "schema = 1\n\n[[keys]]\nkey_id = \"{small_id}\"\npublic_key = \"{small_b64}\"\nscopes = [\"import\"]\n"
            ),
        )
        .unwrap();
        let error = TrustKeys::load(&path, true).unwrap_err().to_string();
        assert!(error.contains("RSA-4096"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_keys_file_fails_only_when_policy_requires_signatures() {
        let root = temp_root("policy-missing");
        let missing = root.join("missing.toml");
        assert!(TrustKeys::load(&missing, false).unwrap().is_empty());
        assert!(TrustKeys::load(&missing, true).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn revocations_require_valid_rfc3339_and_reason() {
        let root = temp_root("policy-revoked");
        let path = root.join("trust-keys.toml");
        fs::write(
            &path,
            "schema = 1\n\n[[revoked]]\nkey_id = \"rsa4096:demo\"\neffective = \"not-a-date\"\nreason = \"compromised\"\n",
        )
        .unwrap();
        assert!(TrustKeys::load(&path, true).is_err());
        fs::write(
            &path,
            "schema = 1\n\n[[revoked]]\nkey_id = \"rsa4096:demo\"\neffective = \"2000-01-01T00:00:00Z\"\nreason = \"\"\n",
        )
        .unwrap();
        assert!(TrustKeys::load(&path, true).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn policy_allows_trusted_and_denies_unsigned_in_strict_modes() {
        let (root, lock) = signed_item();
        let strict = policy(TrustMode::Strict, keys_with_test_key(&["seeding"]));
        let allowed = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, true);
        assert!(allowed.allowed && allowed.verified, "{allowed:?}");
        assert_eq!(allowed.reason, PolicyReason::Trusted);
        assert_eq!(allowed.key_id.as_deref(), Some(test_key().key_id()));

        let local = policy(TrustMode::LocalOnly, TrustKeys::default());
        let unsigned = temp_root("policy-unsigned");
        write_file(&unsigned, "01_modelli/demo/a.txt", b"abc");
        let lock2 = demo_lock(vec![entry("a.txt", b"abc")]);
        let out = local.evaluate_lock_at(&unsigned, &lock2, None, TrustScope::Serving, None, false);
        assert!(out.allowed && !out.verified);
        assert_eq!(out.reason, PolicyReason::Unsigned);

        let strict_out =
            strict.evaluate_lock_at(&unsigned, &lock2, None, TrustScope::Serving, None, false);
        assert!(!strict_out.allowed && !strict_out.verified);
        assert_eq!(strict_out.reason, PolicyReason::Unsigned);

        let lan = policy(TrustMode::LanTrusted, keys_with_test_key(&["seeding"]));
        let out = lan.evaluate_lock_at(&root, &lock, None, TrustScope::Serving, None, false);
        assert!(out.allowed && out.verified);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&unsigned);
    }

    #[test]
    fn policy_structured_reasons_cover_unknown_revoked_scope_tamper_and_malformed() {
        let (root, lock) = signed_item();
        let key = test_key();

        let unknown = policy(TrustMode::Strict, TrustKeys::default());
        let out = unknown.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::UnknownKey);
        assert!(!out.allowed && !out.verified);

        let scoped = policy(TrustMode::Strict, keys_with_test_key(&["runner"]));
        let out = scoped.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::ScopeMismatch);
        assert!(!out.allowed);

        let revoked_keys = keys_with_test_key(&["seeding"]);
        let mut revoked = revoked_keys.clone();
        revoked.revocations.insert(
            key.key_id().to_string(),
            Revocation {
                key_id: key.key_id().to_string(),
                effective: DateTime::parse_from_rfc3339("2000-01-01T00:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                reason: "compromised".to_string(),
            },
        );
        let revoked_policy = policy(TrustMode::Strict, revoked);
        let out =
            revoked_policy.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::RevokedKey);
        assert!(out.blocked);
        assert!(out.detail.unwrap().contains("compromised"));

        let strict = policy(TrustMode::Strict, keys_with_test_key(&["seeding"]));
        write_file(&root, "01_modelli/demo/a.txt", b"abd");
        let out = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, true);
        assert_eq!(out.reason, PolicyReason::ContentMismatch);
        assert!(out.blocked);
        write_file(&root, "01_modelli/demo/a.txt", b"abc");

        let sidecar_path = crate::trust::lock_sidecar_path(&root, "demo").unwrap();
        fs::write(&sidecar_path, "{not json").unwrap();
        let out = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::MalformedDescriptor);
        assert!(out.blocked);

        let mut changed_lock = lock.clone();
        changed_lock.commit = "def456".to_string();
        let (root2, lock2) = signed_item();
        let out = strict.evaluate_lock_at(
            &root2,
            &changed_lock,
            None,
            TrustScope::Seeding,
            None,
            false,
        );
        assert_eq!(out.reason, PolicyReason::RevisionMismatch);
        let _ = lock2;
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&root2);
    }

    #[test]
    fn freshness_and_current_revision_policy_checks() {
        let (root, lock) = signed_item();
        let mut stale = policy(TrustMode::Strict, keys_with_test_key(&["seeding"]));
        stale.max_signature_age_secs = Some(1);
        let out = stale.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::FreshnessStale);
        assert!(out.blocked);

        let mut current = policy(TrustMode::Strict, keys_with_test_key(&["seeding"]));
        current.require_current_revision = true;
        let mut item: ManifestItem = serde_json::from_value(serde_json::json!({
            "id": "demo",
            "kind": "model",
            "repo": "demo/tiny",
            "target": "01_modelli/demo",
            "revision": "main"
        }))
        .unwrap();
        let out =
            current.evaluate_lock_at(&root, &lock, Some(&item), TrustScope::Seeding, None, false);
        assert!(out.allowed, "{out:?}");
        item.revision = Some("v2".to_string());
        let out =
            current.evaluate_lock_at(&root, &lock, Some(&item), TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::RevisionMismatch);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn config_old_file_defaults_to_local_only_and_validation_resolves_keys_file() {
        let root = temp_root("policy-config");
        let config_dir = root.join("config");
        fs::create_dir_all(&config_dir).unwrap();
        let path = config_dir.join("arca.toml");
        fs::write(&path, "[[volumes]]\nid = \"main\"\nroot = \"../data\"\n").unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.trust.mode, "local_only");
        assert_eq!(config.trust.keys_file, config_dir.join("trust-keys.toml"));
        assert!(config.trust.quarantine);
        assert!(!config.trust.require_current_revision);

        fs::write(
            &path,
            "[[volumes]]\nid = \"main\"\nroot = \"../data\"\n[trust]\nmode = \"STRICT\"\n",
        )
        .unwrap();
        let error = Config::load(&path).unwrap_err().to_string();
        assert!(error.contains("trust keys file"), "{error}");

        fs::write(
            &path,
            "[[volumes]]\nid = \"main\"\nroot = \"../data\"\n[trust]\nmode = \"galaxy\"\n",
        )
        .unwrap();
        let error = Config::load(&path).unwrap_err().to_string();
        assert!(error.contains("trust.mode"), "{error}");

        let der = BASE64.encode(test_key().public_key().spki_der());
        fs::write(
            config_dir.join("trust-keys.toml"),
            format!(
                "schema = 1\n\n[[keys]]\nkey_id = \"{}\"\npublic_key = \"{der}\"\nscopes = [\"seeding\"]\n",
                test_key().key_id()
            ),
        )
        .unwrap();
        fs::write(
            &path,
            "[[volumes]]\nid = \"main\"\nroot = \"../data\"\n[trust]\nmode = \"STRICT\"\nrequire_current_revision = true\n",
        )
        .unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.trust.mode, "strict");
        assert!(config.trust.require_current_revision);
        let _ = config.trust.clone();
        let _ = TrustConfig::default();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn local_only_require_flags_enforce_unsigned_seeding_and_runner() {
        let (root, lock) = signed_item();
        let mut local = policy(
            TrustMode::LocalOnly,
            keys_with_test_key(&["seeding", "runner"]),
        );
        local.require_for_sharing = true;
        let unsigned_root = temp_root("policy-local-flag");
        write_file(&unsigned_root, "01_modelli/demo/a.txt", b"abc");
        let lock2 = demo_lock(vec![entry("a.txt", b"abc")]);
        let out = local.evaluate_lock_at(
            &unsigned_root,
            &lock2,
            None,
            TrustScope::Seeding,
            None,
            false,
        );
        assert_eq!(out.reason, PolicyReason::Unsigned);
        assert!(!out.allowed);
        local.require_for_runner = true;
        let out = local.evaluate_lock_at(
            &unsigned_root,
            &lock2,
            None,
            TrustScope::Runner,
            None,
            false,
        );
        assert_eq!(out.reason, PolicyReason::Unsigned);
        let out = local.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert!(out.allowed && out.verified);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&unsigned_root);
    }

    #[test]
    fn blocked_state_denies_every_mode_and_scope() {
        let (root, lock) = signed_item();
        let blocked = BlockedItem {
            item_id: "demo".to_string(),
            reason: "signature_mismatch".to_string(),
            key_id: Some(test_key().key_id().to_string()),
            content_root: None,
            recorded_at: "2026-12-24T00:00:00Z".to_string(),
            target: None,
            destination: None,
            volume: None,
            volume_root: None,
            detail: None,
        };
        for mode in [
            TrustMode::LocalOnly,
            TrustMode::LanTrusted,
            TrustMode::Strict,
        ] {
            let policy = policy(
                mode,
                if mode == TrustMode::LocalOnly {
                    TrustKeys::default()
                } else {
                    keys_with_test_key(&["seeding"])
                },
            );
            let out = policy.evaluate_lock_at(
                &root,
                &lock,
                None,
                TrustScope::Serving,
                Some(&blocked),
                false,
            );
            assert_eq!(out.reason, PolicyReason::Quarantined);
            assert!(!out.allowed && out.blocked);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rotation_overlap_accepts_both_keys_and_retirement_fails_closed() {
        let (root, lock) = signed_item();
        let old = test_key();
        let new = test_key_second();
        let old_sidecar = read_lock_sidecar(&root, "demo").unwrap().unwrap();
        let content_root = verify_item_content_root(&root, &lock).unwrap();
        let new_sidecar = build_lock_sidecar(
            &lock,
            &content_root,
            new,
            Some("New"),
            "2026-12-24T00:00:00Z",
        )
        .unwrap();

        let overlap_keys = keys_model(
            vec![
                key_record(old, &["seeding"], Some("2099-01-01T00:00:00Z")),
                key_record(new, &["seeding"], Some("2099-06-01T00:00:00Z")),
            ],
            vec![],
        );
        assert_eq!(
            overlap_keys
                .lifecycle_entries(Utc::now())
                .iter()
                .filter(|entry| entry.active && entry.overlap)
                .count(),
            2
        );
        let overlap = policy(TrustMode::Strict, overlap_keys);

        let out = overlap.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, true);
        assert!(out.allowed && out.verified, "{out:?}");
        assert_eq!(out.key_id.as_deref(), Some(old.key_id()));

        write_lock_sidecar(&root, true, &new_sidecar).unwrap();
        let out = overlap.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, true);
        assert!(out.allowed && out.verified, "{out:?}");
        assert_eq!(out.key_id.as_deref(), Some(new.key_id()));

        write_lock_sidecar(&root, true, &old_sidecar).unwrap();
        let retired = policy(
            TrustMode::Strict,
            keys_model(
                vec![
                    key_record(old, &["seeding"], Some("2000-01-01T00:00:00Z")),
                    key_record(new, &["seeding"], Some("2099-01-01T00:00:00Z")),
                ],
                vec![],
            ),
        );
        let out = retired.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::RetiredKey);
        assert!(!out.allowed && out.blocked);
        assert!(out.detail.unwrap().contains("retired"));

        let future_revocation = policy(
            TrustMode::Strict,
            keys_model(
                vec![key_record(old, &["seeding"], None)],
                vec![RevokedRecord {
                    key_id: old.key_id().to_string(),
                    effective: "2099-01-01T00:00:00Z".to_string(),
                    reason: "planned".to_string(),
                }],
            ),
        );
        let out = future_revocation.evaluate_lock_at(
            &root,
            &lock,
            None,
            TrustScope::Seeding,
            None,
            false,
        );
        assert!(out.allowed && out.verified, "{out:?}");

        let past_revocation = policy(
            TrustMode::Strict,
            keys_model(
                vec![key_record(old, &["seeding"], None)],
                vec![RevokedRecord {
                    key_id: old.key_id().to_string(),
                    effective: "2000-01-01T00:00:00Z".to_string(),
                    reason: "compromised".to_string(),
                }],
            ),
        );
        let out =
            past_revocation.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::RevokedKey);
        assert!(!out.allowed && out.blocked);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replay_of_older_signed_lock_fails_on_revision_source_content_and_freshness() {
        let (root, lock) = signed_item();
        let strict = policy(TrustMode::Strict, keys_with_test_key(&["seeding"]));

        let mut changed_commit = lock.clone();
        changed_commit.commit = "def456".to_string();
        let out = strict.evaluate_lock_at(
            &root,
            &changed_commit,
            None,
            TrustScope::Seeding,
            None,
            false,
        );
        assert_eq!(out.reason, PolicyReason::RevisionMismatch);

        let mut changed_repo = lock.clone();
        changed_repo.repo = "other/repo".to_string();
        let out =
            strict.evaluate_lock_at(&root, &changed_repo, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::RevisionMismatch);

        let mut changed_requested = lock.clone();
        changed_requested.revision_requested = "v2".to_string();
        let out = strict.evaluate_lock_at(
            &root,
            &changed_requested,
            None,
            TrustScope::Seeding,
            None,
            false,
        );
        assert_eq!(out.reason, PolicyReason::RevisionMismatch);

        let mut changed_content = lock.clone();
        changed_content.files[0].size = 4;
        changed_content.total_bytes = 4;
        let out = strict.evaluate_lock_at(
            &root,
            &changed_content,
            None,
            TrustScope::Seeding,
            None,
            false,
        );
        assert_eq!(out.reason, PolicyReason::ContentMismatch);

        let content_root = verify_item_content_root(&root, &lock).unwrap();
        let now = chrono::Utc::now().to_rfc3339();
        let fresh = build_lock_sidecar(&lock, &content_root, test_key(), None, &now).unwrap();
        write_lock_sidecar(&root, true, &fresh).unwrap();
        let mut fresh_policy = policy(TrustMode::Strict, keys_with_test_key(&["seeding"]));
        fresh_policy.max_signature_age_secs = Some(3600);
        let out =
            fresh_policy.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert!(out.allowed && out.verified, "{out:?}");

        let stale = build_lock_sidecar(
            &lock,
            &content_root,
            test_key(),
            None,
            "2000-01-01T00:00:00Z",
        )
        .unwrap();
        write_lock_sidecar(&root, true, &stale).unwrap();
        let out =
            fresh_policy.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::FreshnessStale);
        assert!(!out.allowed && out.blocked);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn arcalink_policy_checks_revoked_retired_scope_freshness_wrong_key_and_malformed() {
        let (root, lock) = signed_item();
        let old = test_key();
        let new = test_key_second();
        let details = ArcLinkDetails {
            source: ArcLinkSource {
                repo: "demo/tiny".to_string(),
                revision: "abc123".to_string(),
                url: "https://example.invalid/demo/tiny".to_string(),
            },
            license: "apache-2.0".to_string(),
            gated: false,
            redistributable: "unknown".to_string(),
        };
        let link = build_arcalink(
            "demo",
            &lock.files,
            details,
            old,
            Some("Publisher"),
            "2026-12-24T00:00:00Z",
        )
        .unwrap();

        let overlap = policy(
            TrustMode::Strict,
            keys_model(
                vec![
                    key_record(old, &["seeding"], None),
                    key_record(new, &["seeding"], None),
                ],
                vec![],
            ),
        );
        let out = overlap.evaluate_arcalink(&link, TrustScope::Seeding);
        assert!(out.allowed && out.verified, "{out:?}");
        assert_eq!(out.reason, PolicyReason::Trusted);

        let retired = policy(
            TrustMode::Strict,
            keys_model(
                vec![key_record(old, &["seeding"], Some("2000-01-01T00:00:00Z"))],
                vec![],
            ),
        );
        assert_eq!(
            retired.evaluate_arcalink(&link, TrustScope::Seeding).reason,
            PolicyReason::RetiredKey
        );

        let revoked = policy(
            TrustMode::Strict,
            keys_model(
                vec![key_record(old, &["seeding"], None)],
                vec![RevokedRecord {
                    key_id: old.key_id().to_string(),
                    effective: "2000-01-01T00:00:00Z".to_string(),
                    reason: "compromised".to_string(),
                }],
            ),
        );
        assert_eq!(
            revoked.evaluate_arcalink(&link, TrustScope::Seeding).reason,
            PolicyReason::RevokedKey
        );

        let wrong_scope = policy(
            TrustMode::Strict,
            keys_model(vec![key_record(old, &["runner"], None)], vec![]),
        );
        assert_eq!(
            wrong_scope
                .evaluate_arcalink(&link, TrustScope::Seeding)
                .reason,
            PolicyReason::ScopeMismatch
        );

        let unknown = policy(TrustMode::Strict, TrustKeys::default());
        assert_eq!(
            unknown.evaluate_arcalink(&link, TrustScope::Seeding).reason,
            PolicyReason::UnknownKey
        );
        let local = policy(TrustMode::LocalOnly, TrustKeys::default());
        let out = local.evaluate_arcalink(&link, TrustScope::Serving);
        assert!(out.allowed && !out.verified);
        assert_eq!(out.reason, PolicyReason::UnknownKey);

        let mut stale_policy = overlap.clone();
        stale_policy.max_signature_age_secs = Some(1);
        assert_eq!(
            stale_policy
                .evaluate_arcalink(&link, TrustScope::Seeding)
                .reason,
            PolicyReason::FreshnessStale
        );

        let mut tampered = link.clone();
        tampered.source.revision = "def456".to_string();
        assert_eq!(
            overlap
                .evaluate_arcalink(&tampered, TrustScope::Seeding)
                .reason,
            PolicyReason::SignatureMismatch
        );

        let mut malformed = link.clone();
        malformed.algorithm = "ed25519".to_string();
        assert_eq!(
            overlap
                .evaluate_arcalink(&malformed, TrustScope::Seeding)
                .reason,
            PolicyReason::MalformedDescriptor
        );

        let mut unsafe_path = link.clone();
        unsafe_path.files[0].path = "../escape.txt".to_string();
        let envelope = crate::trust::arcalink::arc_link_signing_envelope(&unsafe_path).unwrap();
        unsafe_path.signature = old
            .sign_canonical(SigningDomain::ArcLink, &envelope)
            .unwrap();
        assert_eq!(
            overlap
                .evaluate_arcalink(&unsafe_path, TrustScope::Seeding)
                .reason,
            PolicyReason::MalformedDescriptor
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn tamper_matrix_modified_reordered_truncated_missing_and_unsafe_inputs() {
        let root = temp_root("policy-matrix");
        write_file(&root, "01_modelli/demo/a.txt", b"abc");
        write_file(&root, "01_modelli/demo/b.txt", b"hello");
        let entries = vec![entry("a.txt", b"abc"), entry("b.txt", b"hello")];
        let lock = demo_lock(entries);
        let content_root = verify_item_content_root(&root, &lock).unwrap();
        let sidecar = build_lock_sidecar(
            &lock,
            &content_root,
            test_key(),
            Some("Publisher"),
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        write_lock_sidecar(&root, true, &sidecar).unwrap();
        let strict = policy(TrustMode::Strict, keys_with_test_key(&["seeding"]));
        let allowed = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, true);
        assert!(allowed.allowed && allowed.verified, "{allowed:?}");

        write_file(&root, "01_modelli/demo/a.txt", b"abd");
        let modified = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, true);
        assert_eq!(modified.reason, PolicyReason::ContentMismatch);
        assert!(modified.blocked);
        write_file(&root, "01_modelli/demo/a.txt", b"abc");

        let mut reordered = read_lock_sidecar(&root, "demo").unwrap().unwrap();
        reordered.payload.files.reverse();
        write_lock_sidecar(&root, true, &reordered).unwrap();
        let out = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::SignatureMismatch);
        write_lock_sidecar(&root, true, &sidecar).unwrap();

        let mut unsafe_sidecar = sidecar.clone();
        unsafe_sidecar.payload.files[0].path = "../escape.txt".to_string();
        let envelope = lock_signing_envelope(&unsafe_sidecar).unwrap();
        unsafe_sidecar.signature = test_key()
            .sign_canonical(SigningDomain::Lock, &envelope)
            .unwrap();
        write_lock_sidecar(&root, true, &unsafe_sidecar).unwrap();
        let out = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::ContentMismatch);
        write_lock_sidecar(&root, true, &sidecar).unwrap();

        let sidecar_path = crate::trust::lock_sidecar_path(&root, "demo").unwrap();
        let raw = fs::read_to_string(&sidecar_path).unwrap();
        let mut missing_signature: serde_json::Value = serde_json::from_str(&raw).unwrap();
        missing_signature
            .as_object_mut()
            .unwrap()
            .remove("signature");
        fs::write(&sidecar_path, missing_signature.to_string()).unwrap();
        let out = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::MalformedDescriptor);

        fs::write(&sidecar_path, &raw[..raw.len() / 2]).unwrap();
        let out = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, None, false);
        assert_eq!(out.reason, PolicyReason::MalformedDescriptor);

        fs::write(&sidecar_path, "{not json").unwrap();
        assert!(crate::trust::read_lock_sidecar(&root, "demo").is_err());
        write_lock_sidecar(&root, true, &sidecar).unwrap();

        let mut unsafe_target = lock.clone();
        unsafe_target.target = "../escape".to_string();
        let out =
            strict.evaluate_lock_at(&root, &unsafe_target, None, TrustScope::Seeding, None, true);
        assert_eq!(out.reason, PolicyReason::ContentMismatch);
        assert!(!out.allowed && out.blocked);

        let lock_dir = root.join("00_meta/locks");
        fs::create_dir_all(&lock_dir).unwrap();
        fs::write(lock_dir.join("truncated.json"), r#"{"id":"truncated""#).unwrap();
        assert!(Lock::load(&root, "truncated").is_err());
        assert!(TrustMode::parse("unknown").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn quarantine_blocks_until_explicit_recovery_restores_trust() {
        let (root, lock) = signed_item();
        let state = temp_root("policy-quarantine-state");
        let strict = policy(TrustMode::Strict, keys_with_test_key(&["seeding"]));
        let outcome = quarantine_item(&QuarantineRequest {
            state_dir: &state,
            volume_root: &root,
            volume_id: Some("main"),
            read_only: false,
            enabled: true,
            item_id: "demo",
            target: "01_modelli/demo",
            reason: "content_mismatch",
            key_id: Some(test_key().key_id()),
            content_root: None,
            detail: Some("tampered"),
        })
        .unwrap();
        assert!(outcome.renamed);
        let store = TrustStore::load(&state).unwrap();
        let blocked = store.get("demo");
        let out = strict.evaluate_lock_at(&root, &lock, None, TrustScope::Seeding, blocked, false);
        assert_eq!(out.reason, PolicyReason::Quarantined);
        assert!(!out.allowed && out.blocked);

        assert!(recover_item(&state, "demo", true).unwrap().is_some());
        let store = TrustStore::load(&state).unwrap();
        assert!(store.get("demo").is_none());
        let out = strict.evaluate_lock_at(
            &root,
            &lock,
            None,
            TrustScope::Seeding,
            store.get("demo"),
            false,
        );
        assert!(out.allowed && out.verified, "{out:?}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&state);
    }
}
