use crate::archive::{Lock, ManifestItem};
use crate::config::Config;
use crate::trust::policy::{
    PolicyOutcome, PolicyReason, TrustDenied, TrustMode, TrustPolicy, TrustScope,
};
use crate::trust::quarantine::{
    load_store, quarantine_item, record_denial, QuarantineRequest, TrustStore,
};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct TrustContext {
    pub policy: TrustPolicy,
    pub state_dir: PathBuf,
    pub volume_read_only: bool,
}

impl TrustContext {
    pub fn from_config(config: &Config, volume_read_only: bool) -> Result<Self> {
        let policy = TrustPolicy::from_config(config)
            .map_err(|error| anyhow::anyhow!("cannot load trust policy: {error}"))?;
        Ok(Self {
            policy,
            state_dir: config.state_dir().to_path_buf(),
            volume_read_only,
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub fn enforce_lock(
    config: &Config,
    volume_root: &Path,
    volume_id: Option<&str>,
    volume_read_only: bool,
    lock: &Lock,
    item: Option<&ManifestItem>,
    scope: TrustScope,
    verify_disk: bool,
) -> Result<PolicyOutcome> {
    let policy = TrustPolicy::from_config(config)
        .map_err(|error| anyhow::anyhow!("cannot load trust policy: {error}"))?;
    enforce_lock_with_policy(
        &policy,
        config.state_dir(),
        volume_root,
        volume_id,
        volume_read_only,
        lock,
        item,
        scope,
        verify_disk,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn enforce_lock_with_policy(
    policy: &TrustPolicy,
    state_dir: &Path,
    volume_root: &Path,
    volume_id: Option<&str>,
    volume_read_only: bool,
    lock: &Lock,
    item: Option<&ManifestItem>,
    scope: TrustScope,
    verify_disk: bool,
) -> Result<PolicyOutcome> {
    let store = load_store(state_dir).map_err(|error| anyhow::anyhow!(error))?;
    let blocked = store.get(&lock.id);
    let outcome = policy.evaluate_lock_at(volume_root, lock, item, scope, blocked, verify_disk);
    if outcome.allowed {
        return Ok(outcome);
    }
    deny_with_audit(
        policy,
        state_dir,
        volume_root,
        volume_id,
        volume_read_only,
        lock,
        &outcome,
    )?;
    Err(TrustDenied { outcome }.into())
}

pub fn enforce_outcome(
    policy: &TrustPolicy,
    state_dir: &Path,
    volume_root: Option<&Path>,
    volume_id: Option<&str>,
    volume_read_only: bool,
    target: Option<&str>,
    outcome: PolicyOutcome,
) -> Result<PolicyOutcome> {
    if outcome.allowed {
        return Ok(outcome);
    }
    if let (Some(volume_root), Some(target)) = (volume_root, target) {
        deny_with_audit_for_target(
            policy,
            state_dir,
            volume_root,
            volume_id,
            volume_read_only,
            target,
            &outcome,
        )?;
    } else {
        record_denial(state_dir, &outcome, "denied").map_err(|error| anyhow::anyhow!(error))?;
    }
    Err(TrustDenied { outcome }.into())
}

#[allow(clippy::too_many_arguments)]
fn deny_with_audit(
    policy: &TrustPolicy,
    state_dir: &Path,
    volume_root: &Path,
    volume_id: Option<&str>,
    volume_read_only: bool,
    lock: &Lock,
    outcome: &PolicyOutcome,
) -> Result<()> {
    deny_with_audit_for_target(
        policy,
        state_dir,
        volume_root,
        volume_id,
        volume_read_only,
        &lock.target,
        outcome,
    )
}

#[allow(clippy::too_many_arguments)]
fn deny_with_audit_for_target(
    policy: &TrustPolicy,
    state_dir: &Path,
    volume_root: &Path,
    volume_id: Option<&str>,
    volume_read_only: bool,
    target: &str,
    outcome: &PolicyOutcome,
) -> Result<()> {
    if outcome.reason == PolicyReason::Quarantined {
        return Ok(());
    }
    if outcome.quarantine_recommended() {
        quarantine_item(&QuarantineRequest {
            state_dir,
            volume_root,
            volume_id,
            read_only: volume_read_only,
            enabled: policy.quarantine(),
            item_id: &outcome.item_id,
            target,
            reason: outcome.reason.as_str(),
            key_id: outcome.key_id.as_deref(),
            content_root: outcome.content_root.as_deref(),
            detail: outcome.detail.as_deref(),
        })
        .context("trust quarantine failed")?;
        return Ok(());
    }
    record_denial(state_dir, outcome, "denied").map_err(|error| anyhow::anyhow!(error))?;
    Ok(())
}

pub fn evaluate_public_item(
    config: &Config,
    volume_root: Option<&Path>,
    lock: Option<&Lock>,
    item: Option<&ManifestItem>,
    item_id: &str,
) -> PolicyOutcome {
    let state_dir = config.state_dir();
    let policy = match TrustPolicy::from_config(config) {
        Ok(policy) => policy,
        Err(error) => {
            return PolicyOutcome {
                allowed: false,
                verified: false,
                blocked: true,
                reason: PolicyReason::MalformedDescriptor,
                item_id: item_id.to_string(),
                scope: TrustScope::Serving,
                mode: TrustMode::LocalOnly,
                key_id: None,
                content_root: None,
                detail: Some(format!("cannot load trust policy: {error}")),
            }
        }
    };
    let store = match TrustStore::load(state_dir) {
        Ok(store) => store,
        Err(error) => {
            return PolicyOutcome {
                allowed: false,
                verified: false,
                blocked: true,
                reason: PolicyReason::MalformedDescriptor,
                item_id: item_id.to_string(),
                scope: TrustScope::Serving,
                mode: policy.mode(),
                key_id: None,
                content_root: None,
                detail: Some(format!("cannot load trust state: {error}")),
            }
        }
    };
    let blocked = store.get(item_id);
    match (volume_root, lock) {
        (Some(root), Some(lock)) => {
            policy.evaluate_lock_at(root, lock, item, TrustScope::Serving, blocked, false)
        }
        _ => {
            if let Some(blocked) = blocked {
                let base = policy.evaluate_no_lock(item_id, TrustScope::Serving);
                let detail = format!(
                    "item was blocked by trust policy at {}: {}",
                    blocked.recorded_at, blocked.reason
                );
                let mut outcome = base;
                outcome.allowed = false;
                outcome.verified = false;
                outcome.blocked = true;
                outcome.reason = PolicyReason::Quarantined;
                outcome.key_id = blocked.key_id.clone();
                outcome.content_root = blocked.content_root.clone();
                outcome.detail = Some(detail);
                outcome
            } else {
                policy.evaluate_no_lock(item_id, TrustScope::Serving)
            }
        }
    }
}

pub fn public_visible(
    config: &Config,
    volume_root: Option<&Path>,
    lock: Option<&Lock>,
    item: Option<&ManifestItem>,
    item_id: &str,
) -> bool {
    let outcome = evaluate_public_item(config, volume_root, lock, item, item_id);
    outcome.allowed
        && !outcome.blocked
        && (outcome.mode == TrustMode::LocalOnly || outcome.verified)
}
