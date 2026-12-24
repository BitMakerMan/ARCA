use crate::archive::{Lock, ManifestItem};
use crate::config::Config;
use crate::trust::policy::{PolicyOutcome, PolicyReason, TrustMode, TrustPolicy, TrustScope};
use crate::trust::quarantine::TrustStore;
use crate::trust::sidecar::{lock_sidecar_path, read_lock_sidecar, LockSidecar};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use std::path::Path;

/// The per-item trust state surfaced to operators and API clients. `Verified`
/// means a signature by a trusted key matched the lock and content root; it is
/// never derived from hash integrity alone (D19).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemTrustState {
    Unsigned,
    Unverified,
    Verified,
    Revoked,
    Retired,
    Tampered,
    Quarantined,
}

impl ItemTrustState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unsigned => "unsigned",
            Self::Unverified => "unverified",
            Self::Verified => "verified",
            Self::Revoked => "revoked",
            Self::Retired => "retired",
            Self::Tampered => "tampered",
            Self::Quarantined => "quarantined",
        }
    }

    pub fn from_reason(reason: &PolicyReason, verified: bool) -> Self {
        match reason {
            PolicyReason::Trusted => {
                if verified {
                    Self::Verified
                } else {
                    Self::Unverified
                }
            }
            PolicyReason::Unsigned => Self::Unsigned,
            PolicyReason::UnknownKey | PolicyReason::ScopeMismatch => Self::Unverified,
            PolicyReason::RevokedKey => Self::Revoked,
            PolicyReason::RetiredKey => Self::Retired,
            PolicyReason::SignatureMismatch
            | PolicyReason::ContentMismatch
            | PolicyReason::MalformedDescriptor
            | PolicyReason::FreshnessStale
            | PolicyReason::RevisionMismatch => Self::Tampered,
            PolicyReason::Quarantined => Self::Quarantined,
        }
    }
}

impl std::fmt::Display for ItemTrustState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Last check/verification time semantics:
///
/// * `checked_at` is computed live when this status is evaluated and is not
///   persisted anywhere. It means "this response evaluated the item at this
///   time", not "the item has been continuously verified since".
/// * `signed_at`, when present, is the persisted timestamp inside the signed
///   sidecar (it is part of the signed payload).
/// * `blocked_at`, when present, is the persisted timestamp recorded when the
///   quarantine/block entry was written to `state/trust-state.json`.
pub const CHECKED_AT_SOURCE: &str = "live";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemTrustStatus {
    pub item_id: String,
    pub state: ItemTrustState,
    pub verified: bool,
    pub trusted: bool,
    pub allowed: bool,
    pub blocked: bool,
    pub reason: PolicyReason,
    pub mode: TrustMode,
    pub scope: TrustScope,
    pub key_id: Option<String>,
    pub content_root: Option<String>,
    pub signed_at: Option<String>,
    pub sidecar_present: bool,
    pub checked_at: String,
    pub checked_at_source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ItemTrustStatus {
    pub fn from_outcome(
        outcome: PolicyOutcome,
        sidecar: Option<&LockSidecar>,
        sidecar_present: bool,
        blocked_at: Option<String>,
        now: DateTime<Utc>,
    ) -> Self {
        let state = ItemTrustState::from_reason(&outcome.reason, outcome.verified);
        let key_id = outcome
            .key_id
            .clone()
            .or_else(|| sidecar.map(|sidecar| sidecar.publisher.key_id.clone()));
        let content_root = outcome
            .content_root
            .clone()
            .or_else(|| sidecar.map(|sidecar| sidecar.content_root.clone()));
        let signed_at = sidecar.map(|sidecar| sidecar.payload.signed_at.clone());
        Self {
            item_id: outcome.item_id.clone(),
            state,
            verified: outcome.verified,
            trusted: outcome.verified,
            allowed: outcome.allowed,
            blocked: outcome.blocked,
            reason: outcome.reason,
            mode: outcome.mode,
            scope: outcome.scope,
            key_id,
            content_root,
            signed_at,
            sidecar_present,
            checked_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
            checked_at_source: CHECKED_AT_SOURCE,
            blocked_at,
            detail: outcome.detail,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ItemTrustCounts {
    pub total: usize,
    pub unsigned: usize,
    pub unverified: usize,
    pub verified: usize,
    pub revoked: usize,
    pub retired: usize,
    pub tampered: usize,
    pub quarantined: usize,
}

impl ItemTrustCounts {
    pub fn count(&mut self, state: ItemTrustState) {
        self.total = self.total.saturating_add(1);
        match state {
            ItemTrustState::Unsigned => self.unsigned = self.unsigned.saturating_add(1),
            ItemTrustState::Unverified => self.unverified = self.unverified.saturating_add(1),
            ItemTrustState::Verified => self.verified = self.verified.saturating_add(1),
            ItemTrustState::Revoked => self.revoked = self.revoked.saturating_add(1),
            ItemTrustState::Retired => self.retired = self.retired.saturating_add(1),
            ItemTrustState::Tampered => self.tampered = self.tampered.saturating_add(1),
            ItemTrustState::Quarantined => self.quarantined = self.quarantined.saturating_add(1),
        }
    }

    pub fn from_statuses<'a, I>(statuses: I) -> Self
    where
        I: IntoIterator<Item = &'a ItemTrustStatus>,
    {
        let mut counts = Self::default();
        for status in statuses {
            counts.count(status.state);
        }
        counts
    }
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_item_status_at(
    policy: &TrustPolicy,
    store: &TrustStore,
    volume_root: Option<&Path>,
    lock: Option<&Lock>,
    item: Option<&ManifestItem>,
    item_id: &str,
    scope: TrustScope,
    verify_disk: bool,
    now: DateTime<Utc>,
) -> ItemTrustStatus {
    let blocked = store.get(item_id);
    let outcome = match (volume_root, lock) {
        (Some(root), Some(lock)) => {
            policy.evaluate_lock_at(root, lock, item, scope, blocked, verify_disk)
        }
        _ => match blocked {
            Some(blocked) => {
                let mut outcome = policy.evaluate_no_lock(item_id, scope);
                outcome.allowed = false;
                outcome.verified = false;
                outcome.blocked = true;
                outcome.reason = PolicyReason::Quarantined;
                outcome.key_id = blocked.key_id.clone();
                outcome.content_root = blocked.content_root.clone();
                outcome.detail = Some(format!(
                    "item was blocked by trust policy at {}: {}",
                    blocked.recorded_at, blocked.reason
                ));
                outcome
            }
            None => policy.evaluate_no_lock(item_id, scope),
        },
    };
    let sidecar_present = volume_root
        .and_then(|root| lock_sidecar_path(root, item_id).ok())
        .is_some_and(|path| path.exists());
    let sidecar = volume_root.and_then(|root| read_lock_sidecar(root, item_id).ok().flatten());
    ItemTrustStatus::from_outcome(
        outcome,
        sidecar.as_ref(),
        sidecar_present,
        blocked.map(|entry| entry.recorded_at.clone()),
        now,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_item_status(
    policy: &TrustPolicy,
    store: &TrustStore,
    volume_root: Option<&Path>,
    lock: Option<&Lock>,
    item: Option<&ManifestItem>,
    item_id: &str,
    scope: TrustScope,
    verify_disk: bool,
) -> ItemTrustStatus {
    evaluate_item_status_at(
        policy,
        store,
        volume_root,
        lock,
        item,
        item_id,
        scope,
        verify_disk,
        Utc::now(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_item_status_for_config(
    config: &Config,
    volume_root: Option<&Path>,
    lock: Option<&Lock>,
    item: Option<&ManifestItem>,
    item_id: &str,
    scope: TrustScope,
    verify_disk: bool,
) -> ItemTrustStatus {
    evaluate_item_status_for_config_at(
        config,
        volume_root,
        lock,
        item,
        item_id,
        scope,
        verify_disk,
        Utc::now(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_item_status_for_config_at(
    config: &Config,
    volume_root: Option<&Path>,
    lock: Option<&Lock>,
    item: Option<&ManifestItem>,
    item_id: &str,
    scope: TrustScope,
    verify_disk: bool,
    now: DateTime<Utc>,
) -> ItemTrustStatus {
    let policy = match TrustPolicy::from_config(config) {
        Ok(policy) => policy,
        Err(error) => {
            return failure_status(
                item_id,
                scope,
                TrustMode::LocalOnly,
                format!("cannot load trust policy: {error}"),
                now,
            )
        }
    };
    let store = match TrustStore::load(config.state_dir()) {
        Ok(store) => store,
        Err(error) => {
            return failure_status(
                item_id,
                scope,
                policy.mode(),
                format!("cannot load trust state: {error}"),
                now,
            )
        }
    };
    evaluate_item_status_at(
        &policy,
        &store,
        volume_root,
        lock,
        item,
        item_id,
        scope,
        verify_disk,
        now,
    )
}

fn failure_status(
    item_id: &str,
    scope: TrustScope,
    mode: TrustMode,
    detail: String,
    now: DateTime<Utc>,
) -> ItemTrustStatus {
    let outcome = PolicyOutcome {
        allowed: false,
        verified: false,
        blocked: true,
        reason: PolicyReason::MalformedDescriptor,
        item_id: item_id.to_string(),
        scope,
        mode,
        key_id: None,
        content_root: None,
        detail: Some(detail),
    };
    ItemTrustStatus::from_outcome(outcome, None, false, None, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{FileEntry, ManifestItem};
    use crate::config::Config;
    use crate::trust::quarantine::BlockedItem;
    use crate::trust::test_support::{temp_root, test_key, write_keys_file};
    use crate::trust::verify::verify_item_content_root;
    use crate::trust::{sign_item, TrustState};
    use chrono::TimeZone;
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::path::PathBuf;

    fn entry(path: &str, bytes: &[u8]) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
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

    fn fixture(mode: &str) -> (PathBuf, Config) {
        let root = temp_root(&format!("status-{mode}"));
        let config_dir = root.join("config");
        let volume = root.join("volume");
        fs::create_dir_all(&config_dir).unwrap();
        fs::create_dir_all(volume.join("01_modelli/demo")).unwrap();
        fs::write(volume.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        let config_path = config_dir.join("arca.toml");
        fs::write(
            &config_path,
            format!(
                "[server]\nbind = \"127.0.0.1:0\"\n\n[admin]\nstate_dir = \"state\"\n\n[[volumes]]\nid = \"vol\"\nroot = \"../volume\"\n\n[trust]\nmode = \"{mode}\"\n"
            ),
        )
        .unwrap();
        write_keys_file(
            &config_dir.join("trust-keys.toml"),
            &["seeding", "runner", "import"],
        );
        let config = Config::load(&config_path).unwrap();
        (root, config)
    }

    fn manifest_item() -> ManifestItem {
        serde_json::from_value(serde_json::json!({
            "id": "demo",
            "kind": "model",
            "repo": "demo/tiny",
            "revision": "main",
            "target": "01_modelli/demo",
        }))
        .unwrap()
    }

    #[test]
    fn states_map_reasons_without_marking_unsigned_as_verified() {
        assert_eq!(
            ItemTrustState::from_reason(&PolicyReason::Unsigned, false),
            ItemTrustState::Unsigned
        );
        assert_eq!(
            ItemTrustState::from_reason(&PolicyReason::Trusted, true),
            ItemTrustState::Verified
        );
        assert_eq!(
            ItemTrustState::from_reason(&PolicyReason::UnknownKey, false),
            ItemTrustState::Unverified
        );
        assert_eq!(
            ItemTrustState::from_reason(&PolicyReason::RevokedKey, false),
            ItemTrustState::Revoked
        );
        assert_eq!(
            ItemTrustState::from_reason(&PolicyReason::RetiredKey, false),
            ItemTrustState::Retired
        );
        assert_eq!(
            ItemTrustState::from_reason(&PolicyReason::ContentMismatch, false),
            ItemTrustState::Tampered
        );
        assert_eq!(
            ItemTrustState::from_reason(&PolicyReason::Quarantined, false),
            ItemTrustState::Quarantined
        );
    }

    #[test]
    fn status_reports_unsigned_then_verified_with_key_root_and_live_check_time() {
        let (root, config) = fixture("local_only");
        let volume_root = config.volumes[0].root.clone();
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        let item = manifest_item();
        let now = Utc.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();
        let unsigned = evaluate_item_status_for_config_at(
            &config,
            Some(&volume_root),
            Some(&lock),
            Some(&item),
            "demo",
            TrustScope::Serving,
            true,
            now,
        );
        assert_eq!(unsigned.state, ItemTrustState::Unsigned);
        assert!(!unsigned.verified);
        assert!(!unsigned.trusted);
        assert!(unsigned.allowed);
        assert_eq!(unsigned.checked_at, "2026-12-24T10:00:00Z");
        assert_eq!(unsigned.checked_at_source, CHECKED_AT_SOURCE);
        assert_eq!(unsigned.key_id, None);
        assert!(!unsigned.sidecar_present);

        let (sidecar, _) = sign_item(
            &volume_root,
            true,
            &lock,
            test_key(),
            Some("Demo"),
            "2026-12-24T09:00:00Z",
        )
        .unwrap();
        let verified = evaluate_item_status_for_config_at(
            &config,
            Some(&volume_root),
            Some(&lock),
            Some(&item),
            "demo",
            TrustScope::Serving,
            true,
            now,
        );
        assert_eq!(verified.state, ItemTrustState::Verified);
        assert!(verified.verified);
        assert!(verified.trusted);
        assert!(verified.allowed);
        assert_eq!(verified.key_id.as_deref(), Some(test_key().key_id()));
        assert_eq!(
            verified.content_root.as_deref(),
            Some(sidecar.content_root.as_str())
        );
        assert_eq!(verified.signed_at.as_deref(), Some("2026-12-24T09:00:00Z"));
        assert!(verified.sidecar_present);
        assert_eq!(verified.checked_at, "2026-12-24T10:00:00Z");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn status_reports_tampered_revoked_retired_and_quarantined() {
        let (root, config) = fixture("strict");
        let volume_root = config.volumes[0].root.clone();
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        let item = manifest_item();
        sign_item(
            &volume_root,
            true,
            &lock,
            test_key(),
            None,
            "2026-12-24T09:00:00Z",
        )
        .unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();

        fs::write(volume_root.join("01_modelli/demo/a.txt"), b"abd").unwrap();
        let tampered = evaluate_item_status_for_config_at(
            &config,
            Some(&volume_root),
            Some(&lock),
            Some(&item),
            "demo",
            TrustScope::Serving,
            true,
            now,
        );
        assert_eq!(tampered.state, ItemTrustState::Tampered);
        assert!(!tampered.verified);
        assert!(!tampered.allowed);
        assert_eq!(tampered.reason, PolicyReason::ContentMismatch);

        // Drive revoked/retired/quarantined mappings directly from outcomes.
        let base = PolicyOutcome {
            allowed: false,
            verified: false,
            blocked: true,
            reason: PolicyReason::RevokedKey,
            item_id: "demo".to_string(),
            scope: TrustScope::Serving,
            mode: TrustMode::Strict,
            key_id: Some(test_key().key_id().to_string()),
            content_root: None,
            detail: Some("revoked".to_string()),
        };
        let revoked = ItemTrustStatus::from_outcome(base.clone(), None, true, None, now);
        assert_eq!(revoked.state, ItemTrustState::Revoked);
        let mut retired_outcome = base.clone();
        retired_outcome.reason = PolicyReason::RetiredKey;
        assert_eq!(
            ItemTrustStatus::from_outcome(retired_outcome, None, true, None, now).state,
            ItemTrustState::Retired
        );
        let mut store = TrustStore::load(config.state_dir()).unwrap();
        store
            .insert(BlockedItem {
                item_id: "demo".to_string(),
                reason: "content_mismatch".to_string(),
                key_id: Some(test_key().key_id().to_string()),
                content_root: None,
                recorded_at: "2026-12-24T09:30:00Z".to_string(),
                target: Some("01_modelli/demo".to_string()),
                destination: None,
                volume: Some("vol".to_string()),
                volume_root: Some(volume_root.display().to_string()),
                detail: Some("blocked".to_string()),
            })
            .unwrap();
        let policy = TrustPolicy::from_config(&config).unwrap();
        let quarantined = evaluate_item_status_at(
            &policy,
            &store,
            Some(&volume_root),
            Some(&lock),
            Some(&item),
            "demo",
            TrustScope::Serving,
            true,
            now,
        );
        assert_eq!(quarantined.state, ItemTrustState::Quarantined);
        assert!(!quarantined.allowed);
        assert!(quarantined.blocked);
        assert_eq!(
            quarantined.blocked_at.as_deref(),
            Some("2026-12-24T09:30:00Z")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn status_counts_are_derived_from_states() {
        let now = Utc.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();
        let mut statuses = Vec::new();
        for reason in [
            PolicyReason::Unsigned,
            PolicyReason::Trusted,
            PolicyReason::RevokedKey,
            PolicyReason::RetiredKey,
            PolicyReason::ContentMismatch,
            PolicyReason::Quarantined,
        ] {
            let outcome = PolicyOutcome {
                allowed: matches!(reason, PolicyReason::Unsigned),
                verified: matches!(reason, PolicyReason::Trusted),
                blocked: !matches!(reason, PolicyReason::Unsigned | PolicyReason::Trusted),
                reason,
                item_id: "demo".to_string(),
                scope: TrustScope::Serving,
                mode: TrustMode::LocalOnly,
                key_id: None,
                content_root: None,
                detail: None,
            };
            statuses.push(ItemTrustStatus::from_outcome(
                outcome, None, false, None, now,
            ));
        }
        let counts = ItemTrustCounts::from_statuses(&statuses);
        assert_eq!(counts.total, 6);
        assert_eq!(counts.unsigned, 1);
        assert_eq!(counts.verified, 1);
        assert_eq!(counts.revoked, 1);
        assert_eq!(counts.retired, 1);
        assert_eq!(counts.tampered, 1);
        assert_eq!(counts.quarantined, 1);
        assert_eq!(counts.unverified, 0);
    }

    #[test]
    fn sidecar_status_helper_still_agrees_for_disk_root() {
        let (root, config) = fixture("strict");
        let volume_root = config.volumes[0].root.clone();
        let lock = demo_lock(vec![entry("a.txt", b"abc")]);
        sign_item(
            &volume_root,
            true,
            &lock,
            test_key(),
            None,
            "2026-12-24T09:00:00Z",
        )
        .unwrap();
        assert_eq!(
            crate::trust::lock_trust_status(&volume_root, &lock, Some(test_key().public_key()))
                .unwrap()
                .state,
            TrustState::Verified
        );
        assert!(verify_item_content_root(&volume_root, &lock).is_ok());
        let _ = fs::remove_dir_all(&root);
    }
}
