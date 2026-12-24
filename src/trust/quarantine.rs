use crate::trust::TrustError;
use anyhow::{bail, Context, Result};
use chrono::{Local, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

pub const TRUST_STATE_SCHEMA: u32 = 1;
pub const TRUST_STATE_FILE: &str = "trust-state.json";
pub const TRUST_AUDIT_FILE: &str = "trust-audit.jsonl";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedItem {
    pub item_id: String,
    pub reason: String,
    #[serde(default)]
    pub key_id: Option<String>,
    #[serde(default)]
    pub content_root: Option<String>,
    pub recorded_at: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub destination: Option<String>,
    #[serde(default)]
    pub volume: Option<String>,
    #[serde(default)]
    pub volume_root: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TrustStateFile {
    #[serde(default = "default_schema")]
    schema: u32,
    #[serde(default)]
    items: Vec<BlockedItem>,
}

fn default_schema() -> u32 {
    TRUST_STATE_SCHEMA
}

#[derive(Debug, Clone)]
pub struct TrustStore {
    state_dir: PathBuf,
    items: BTreeMap<String, BlockedItem>,
}

impl TrustStore {
    pub fn path(state_dir: &Path) -> PathBuf {
        state_dir.join(TRUST_STATE_FILE)
    }

    pub fn audit_path(state_dir: &Path) -> PathBuf {
        state_dir.join(TRUST_AUDIT_FILE)
    }

    pub fn load(state_dir: &Path) -> Result<Self> {
        let path = Self::path(state_dir);
        if !path.exists() {
            return Ok(Self {
                state_dir: state_dir.to_path_buf(),
                items: BTreeMap::new(),
            });
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read trust state {}", path.display()))?;
        let raw = raw.trim_start_matches('\u{feff}');
        let file: TrustStateFile = serde_json::from_str(raw)
            .with_context(|| format!("invalid trust state: {}", path.display()))?;
        if file.schema != TRUST_STATE_SCHEMA {
            bail!(
                "unsupported trust state schema {} (expected {})",
                file.schema,
                TRUST_STATE_SCHEMA
            );
        }
        let mut items = BTreeMap::new();
        for item in file.items {
            if item.item_id.trim().is_empty() {
                continue;
            }
            items.insert(item.item_id.clone(), item);
        }
        Ok(Self {
            state_dir: state_dir.to_path_buf(),
            items,
        })
    }

    pub fn save(&self) -> Result<()> {
        let file = TrustStateFile {
            schema: TRUST_STATE_SCHEMA,
            items: self.items.values().cloned().collect(),
        };
        let data = serde_json::to_vec_pretty(&file).context("serializing trust state")?;
        crate::control::write_atomic(&Self::path(&self.state_dir), &data)
    }

    pub fn get(&self, item_id: &str) -> Option<&BlockedItem> {
        self.items.get(item_id)
    }

    pub fn is_blocked(&self, item_id: &str) -> bool {
        self.items.contains_key(item_id)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn entries(&self) -> impl Iterator<Item = &BlockedItem> {
        self.items.values()
    }

    pub fn insert(&mut self, item: BlockedItem) -> Result<()> {
        self.items.insert(item.item_id.clone(), item);
        self.save()
    }

    pub fn remove(&mut self, item_id: &str) -> Option<BlockedItem> {
        self.items.remove(item_id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustAuditEvent {
    pub timestamp: String,
    pub action: String,
    pub item_id: String,
    pub reason: String,
    #[serde(default)]
    pub key_id: Option<String>,
    #[serde(default)]
    pub content_root: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub destination: Option<String>,
    #[serde(default)]
    pub volume: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}

pub fn append_audit(state_dir: &Path, event: &TrustAuditEvent) -> Result<()> {
    std::fs::create_dir_all(state_dir)
        .with_context(|| format!("cannot create {}", state_dir.display()))?;
    let path = TrustStore::audit_path(state_dir);
    let mut line = serde_json::to_string(event).context("serializing trust audit event")?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("cannot open trust audit {}", path.display()))?;
    file.write_all(line.as_bytes())
        .with_context(|| format!("cannot append trust audit {}", path.display()))?;
    file.flush().ok();
    Ok(())
}

pub struct QuarantineRequest<'a> {
    pub state_dir: &'a Path,
    pub volume_root: &'a Path,
    pub volume_id: Option<&'a str>,
    pub read_only: bool,
    pub enabled: bool,
    pub item_id: &'a str,
    pub target: &'a str,
    pub reason: &'a str,
    pub key_id: Option<&'a str>,
    pub content_root: Option<&'a str>,
    pub detail: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct QuarantineOutcome {
    pub entry: BlockedItem,
    pub renamed: bool,
}

fn timestamp_now() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn quarantine_item(req: &QuarantineRequest<'_>) -> Result<QuarantineOutcome> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    quarantine_item_at(req, &stamp)
}

pub(crate) fn quarantine_item_at(
    req: &QuarantineRequest<'_>,
    stamp: &str,
) -> Result<QuarantineOutcome> {
    let store = TrustStore::load(req.state_dir)?;
    if let Some(existing) = store.get(req.item_id) {
        let renamed = existing
            .destination
            .as_deref()
            .is_some_and(|path| Path::new(path).exists());
        return Ok(QuarantineOutcome {
            entry: existing.clone(),
            renamed,
        });
    }
    let target_relative = req.target.trim().replace('\\', "/");
    if !crate::archive::safe_relative(Path::new(&target_relative)) {
        let detail = format!("unsafe quarantine target {target_relative:?}");
        let entry = record_blocked(
            req,
            None,
            None,
            Some(detail.clone()),
            "quarantine_blocked",
            detail,
        )?;
        return Ok(QuarantineOutcome {
            entry,
            renamed: false,
        });
    }
    let target_path = req.volume_root.join(&target_relative);
    if !req.enabled || req.read_only {
        let detail = if req.read_only {
            "volume is read-only: files left in place and item blocked"
        } else {
            "quarantine disabled: files left in place and item blocked"
        };
        let entry = record_blocked(
            req,
            Some(target_relative),
            None,
            Some(detail.to_string()),
            "quarantine_blocked",
            detail.to_string(),
        )?;
        return Ok(QuarantineOutcome {
            entry,
            renamed: false,
        });
    }
    if !target_path.exists() {
        let detail = "item target is not present on disk; item blocked".to_string();
        let entry = record_blocked(
            req,
            Some(target_relative),
            None,
            Some(detail.clone()),
            "quarantine_blocked",
            detail,
        )?;
        return Ok(QuarantineOutcome {
            entry,
            renamed: false,
        });
    }
    let mut destination = suffix_path(&target_path, &format!(".trust-bad-{stamp}"));
    let mut counter = 1u32;
    while destination.exists() {
        destination = suffix_path(&target_path, &format!(".trust-bad-{stamp}-{counter}"));
        counter = counter.saturating_add(1);
    }
    match std::fs::rename(&target_path, &destination) {
        Ok(()) => {
            let destination_string = destination.display().to_string();
            let entry = record_blocked(
                req,
                Some(target_relative),
                Some(destination_string.clone()),
                req.detail.map(str::to_string),
                "quarantine",
                format!("moved to {destination_string}"),
            )?;
            Ok(QuarantineOutcome {
                entry,
                renamed: true,
            })
        }
        Err(error) => {
            let detail = format!(
                "cannot move target to quarantine ({error}); files left in place and item blocked"
            );
            let entry = record_blocked(
                req,
                Some(target_relative),
                None,
                Some(detail.clone()),
                "quarantine_blocked",
                detail,
            )?;
            Ok(QuarantineOutcome {
                entry,
                renamed: false,
            })
        }
    }
}

fn suffix_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn record_blocked(
    req: &QuarantineRequest<'_>,
    target: Option<String>,
    destination: Option<String>,
    detail: Option<String>,
    action: &str,
    outcome_detail: String,
) -> Result<BlockedItem> {
    let entry = BlockedItem {
        item_id: req.item_id.to_string(),
        reason: req.reason.to_string(),
        key_id: req.key_id.map(str::to_string),
        content_root: req.content_root.map(str::to_string),
        recorded_at: timestamp_now(),
        target,
        destination,
        volume: req.volume_id.map(str::to_string),
        volume_root: Some(req.volume_root.display().to_string()),
        detail: detail.or_else(|| Some(outcome_detail.clone())),
    };
    let mut store = TrustStore::load(req.state_dir)?;
    store.insert(entry.clone())?;
    let event = TrustAuditEvent {
        timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        action: action.to_string(),
        item_id: req.item_id.to_string(),
        reason: req.reason.to_string(),
        key_id: req.key_id.map(str::to_string),
        content_root: req.content_root.map(str::to_string),
        target: entry.target.clone(),
        destination: entry.destination.clone(),
        volume: req.volume_id.map(str::to_string),
        detail: Some(outcome_detail),
    };
    append_audit(req.state_dir, &event)?;
    Ok(entry)
}

pub fn record_denial(
    state_dir: &Path,
    outcome: &crate::trust::policy::PolicyOutcome,
    action: &str,
) -> Result<()> {
    let event = TrustAuditEvent {
        timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        action: action.to_string(),
        item_id: outcome.item_id.clone(),
        reason: outcome.reason.as_str().to_string(),
        key_id: outcome.key_id.clone(),
        content_root: outcome.content_root.clone(),
        target: None,
        destination: None,
        volume: None,
        detail: outcome.detail.clone(),
    };
    append_audit(state_dir, &event)
}

pub fn append_lifecycle_audit(
    state_dir: &Path,
    action: &str,
    item_id: Option<&str>,
    key_id: Option<&str>,
    reason: &str,
    content_root: Option<&str>,
    detail: Option<&str>,
) -> Result<()> {
    let event = TrustAuditEvent {
        timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        action: action.to_string(),
        item_id: item_id.unwrap_or("").to_string(),
        reason: reason.to_string(),
        key_id: key_id.map(str::to_string),
        content_root: content_root.map(str::to_string),
        target: None,
        destination: None,
        volume: None,
        detail: detail.map(str::to_string),
    };
    append_audit(state_dir, &event)
}

pub fn recover_item(state_dir: &Path, item_id: &str, restore: bool) -> Result<Option<BlockedItem>> {
    let mut store = TrustStore::load(state_dir)?;
    let Some(entry) = store.remove(item_id) else {
        return Ok(None);
    };
    let mut detail = String::new();
    let mut destination = entry.destination.clone();
    if restore {
        match (
            entry.volume_root.as_deref(),
            entry.target.as_deref(),
            entry.destination.as_deref(),
        ) {
            (Some(volume_root), Some(target), Some(quarantined)) => {
                let target_path = Path::new(volume_root).join(target);
                let destination_path = Path::new(quarantined);
                if destination_path.exists() && !target_path.exists() {
                    std::fs::rename(destination_path, &target_path).with_context(|| {
                        format!(
                            "cannot restore {} to {}",
                            destination_path.display(),
                            target_path.display()
                        )
                    })?;
                    detail = format!("restored to {}", target_path.display());
                    destination = Some(target_path.display().to_string());
                } else {
                    detail =
                        "restore skipped: quarantined or target path is unavailable".to_string();
                }
            }
            _ => {
                detail = "restore skipped: quarantine paths are not recorded".to_string();
            }
        }
    }
    store.save()?;
    let event = TrustAuditEvent {
        timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        action: "recover".to_string(),
        item_id: entry.item_id.clone(),
        reason: entry.reason.clone(),
        key_id: entry.key_id.clone(),
        content_root: entry.content_root.clone(),
        target: entry.target.clone(),
        destination,
        volume: entry.volume.clone(),
        detail: if detail.is_empty() {
            None
        } else {
            Some(detail)
        },
    };
    append_audit(state_dir, &event)?;
    Ok(Some(entry))
}

pub fn audit_events(state_dir: &Path) -> Result<Vec<TrustAuditEvent>> {
    let path = TrustStore::audit_path(state_dir);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("cannot read trust audit {}", path.display()))?;
    let mut events = Vec::new();
    for (index, line) in raw.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let event = serde_json::from_str::<TrustAuditEvent>(line).with_context(|| {
            format!(
                "invalid trust audit event at {}:{}",
                path.display(),
                index + 1
            )
        })?;
        events.push(event);
    }
    Ok(events)
}

pub fn load_store(state_dir: &Path) -> Result<TrustStore, TrustError> {
    TrustStore::load(state_dir).map_err(|error| TrustError::InvalidEnvelope(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trust::test_support::temp_root;

    fn setup() -> (PathBuf, PathBuf) {
        let root = temp_root("quarantine");
        let state = root.join("state");
        let volume = root.join("volume");
        std::fs::create_dir_all(volume.join("01_modelli/demo")).unwrap();
        std::fs::create_dir_all(volume.join("00_meta/locks")).unwrap();
        std::fs::write(volume.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        std::fs::write(volume.join("00_meta/locks/demo.json"), b"lock-bytes").unwrap();
        std::fs::write(volume.join("manifest.json"), b"manifest-bytes").unwrap();
        (state, volume)
    }

    fn request<'a>(
        state: &'a Path,
        volume: &'a Path,
        read_only: bool,
        enabled: bool,
    ) -> QuarantineRequest<'a> {
        QuarantineRequest {
            state_dir: state,
            volume_root: volume,
            volume_id: Some("main"),
            read_only,
            enabled,
            item_id: "demo",
            target: "01_modelli/demo",
            reason: "content_mismatch",
            key_id: Some("rsa4096:test"),
            content_root: Some("sha256:abc"),
            detail: Some("tampered file"),
        }
    }

    #[test]
    fn quarantine_renames_audits_blocks_and_persists_without_touching_lock_or_manifest() {
        let (state, volume) = setup();
        let lock_before = std::fs::read(volume.join("00_meta/locks/demo.json")).unwrap();
        let manifest_before = std::fs::read(volume.join("manifest.json")).unwrap();
        let outcome =
            quarantine_item_at(&request(&state, &volume, false, true), "20261224-120000").unwrap();
        assert!(outcome.renamed);
        let destination = outcome.entry.destination.clone().unwrap();
        assert!(destination.ends_with("01_modelli/demo.trust-bad-20261224-120000"));
        assert!(!volume.join("01_modelli/demo").exists());
        assert!(Path::new(&destination).is_dir());
        assert_eq!(
            std::fs::read(volume.join("00_meta/locks/demo.json")).unwrap(),
            lock_before
        );
        assert_eq!(
            std::fs::read(volume.join("manifest.json")).unwrap(),
            manifest_before
        );

        let reloaded = TrustStore::load(&state).unwrap();
        assert!(reloaded.is_blocked("demo"));
        assert_eq!(
            reloaded.get("demo").unwrap().destination.as_deref(),
            Some(destination.as_str())
        );
        let events = audit_events(&state).unwrap();
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.item_id, "demo");
        assert_eq!(event.reason, "content_mismatch");
        assert_eq!(event.key_id.as_deref(), Some("rsa4096:test"));
        assert_eq!(event.content_root.as_deref(), Some("sha256:abc"));
        assert_eq!(event.destination.as_deref(), Some(destination.as_str()));
        assert!(!event.timestamp.is_empty());
        let _ = std::fs::remove_dir_all(state.parent().unwrap());
    }

    #[test]
    fn quarantine_collision_uses_counter_suffix() {
        let (state, volume) = setup();
        let first =
            quarantine_item_at(&request(&state, &volume, false, true), "20261224-120000").unwrap();
        assert!(first.renamed);
        std::fs::create_dir_all(volume.join("01_modelli/demo")).unwrap();
        std::fs::write(volume.join("01_modelli/demo/a.txt"), b"abc").unwrap();
        let mut store = TrustStore::load(&state).unwrap();
        store.remove("demo");
        store.save().unwrap();
        let mut req = request(&state, &volume, false, true);
        req.item_id = "demo2";
        let second = quarantine_item_at(&req, "20261224-120000").unwrap();
        assert!(second.renamed);
        assert!(second
            .entry
            .destination
            .unwrap()
            .ends_with("01_modelli/demo.trust-bad-20261224-120000-1"));
        let _ = std::fs::remove_dir_all(state.parent().unwrap());
    }

    #[test]
    fn read_only_and_disabled_fallbacks_audit_block_and_leave_files_in_place() {
        for (read_only, enabled, expected) in
            [(true, true, "read-only"), (false, false, "disabled")]
        {
            let (state, volume) = setup();
            let outcome = quarantine_item(&request(&state, &volume, read_only, enabled)).unwrap();
            assert!(!outcome.renamed);
            assert!(outcome.entry.destination.is_none());
            assert!(volume.join("01_modelli/demo/a.txt").exists());
            let store = TrustStore::load(&state).unwrap();
            assert!(store.is_blocked("demo"));
            let events = audit_events(&state).unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].action, "quarantine_blocked");
            assert!(events[0].destination.is_none());
            assert!(
                events[0].detail.as_deref().unwrap_or("").contains(expected),
                "{}",
                events[0].detail.as_deref().unwrap_or("")
            );
            let _ = std::fs::remove_dir_all(state.parent().unwrap());
        }
    }

    #[test]
    fn recovery_is_explicit_audited_and_restores_the_directory_when_requested() {
        let (state, volume) = setup();
        let outcome = quarantine_item(&request(&state, &volume, false, true)).unwrap();
        let destination = PathBuf::from(outcome.entry.destination.clone().unwrap());
        assert!(destination.exists());
        let recovered = recover_item(&state, "demo", true).unwrap().unwrap();
        assert_eq!(recovered.item_id, "demo");
        assert!(volume.join("01_modelli/demo/a.txt").exists());
        assert!(!destination.exists());
        assert!(!TrustStore::load(&state).unwrap().is_blocked("demo"));
        let events = audit_events(&state).unwrap();
        assert_eq!(events.last().unwrap().action, "recover");
        assert!(events
            .last()
            .unwrap()
            .destination
            .as_deref()
            .unwrap()
            .ends_with("01_modelli/demo"));
        let _ = std::fs::remove_dir_all(state.parent().unwrap());
    }

    #[test]
    fn second_quarantine_of_blocked_item_is_idempotent_and_does_not_duplicate_audit() {
        let (state, volume) = setup();
        let first = quarantine_item(&request(&state, &volume, false, true)).unwrap();
        let second = quarantine_item(&request(&state, &volume, false, true)).unwrap();
        assert_eq!(first.entry, second.entry);
        assert_eq!(audit_events(&state).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(state.parent().unwrap());
    }
}
