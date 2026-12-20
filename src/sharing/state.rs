use crate::config::Config;
use crate::control::write_atomic;
use anyhow::{Context, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SHARING_STATE_SCHEMA: u32 = 2;
pub const DEFAULT_ITEM_MODE: &str = "auto";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemMode {
    Auto,
    Download,
    Seed,
}

impl ItemMode {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(Self::Auto),
            "download" => Ok(Self::Download),
            "seed" => Ok(Self::Seed),
            other => {
                anyhow::bail!("sharing item mode must be auto, download or seed (got {other:?})")
            }
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Download => "download",
            Self::Seed => "seed",
        }
    }
}

/// Recorded operator acknowledgement of the license/redistribution risk for
/// one item. The fingerprint binds it to the manifest facts at acceptance time,
/// so a later license, gated or redistributable change invalidates it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseAck {
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub accepted_at: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub policy_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharingItem {
    pub id: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_item_mode")]
    pub mode: String,
    #[serde(default)]
    pub added_at: String,
    /// A paused item stays opted in but no session runs until Resume. The
    /// flag is persisted so a browser reload or process restart does not
    /// silently turn a pause into a fresh start.
    #[serde(default)]
    pub paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_ack: Option<LicenseAck>,
}

fn default_item_mode() -> String {
    DEFAULT_ITEM_MODE.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharingState {
    #[serde(default = "default_schema")]
    pub schema: u32,
    /// Global permission for every P2P action. This is intentionally separate
    /// from per-item opt-in: an opted-in item still cannot start when the
    /// master switch is off.
    #[serde(default)]
    pub master_enabled: bool,
    #[serde(default)]
    pub items: Vec<SharingItem>,
}

fn default_schema() -> u32 {
    SHARING_STATE_SCHEMA
}

impl Default for SharingState {
    fn default() -> Self {
        Self {
            schema: SHARING_STATE_SCHEMA,
            master_enabled: false,
            items: Vec::new(),
        }
    }
}

impl SharingState {
    pub fn path(state_dir: &Path) -> PathBuf {
        state_dir.join("sharing.json")
    }

    pub fn load(state_dir: &Path) -> Result<Self> {
        let path = Self::path(state_dir);
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let raw = raw.trim_start_matches('\u{feff}');
        let mut state: Self = serde_json::from_str(raw)
            .with_context(|| format!("invalid sharing state: {}", path.display()))?;
        if state.schema == 1 {
            // Schema 1 stored a sticky `enabled` flag that was set by the first
            // item opt-in and never cleared. It is not a trustworthy master
            // switch, so upgrade fail-closed: items are preserved, P2P is off.
            state.schema = SHARING_STATE_SCHEMA;
            state.master_enabled = false;
        } else if state.schema != SHARING_STATE_SCHEMA {
            anyhow::bail!(
                "unsupported sharing state schema {} (expected {})",
                state.schema,
                SHARING_STATE_SCHEMA
            );
        }
        let mut seen = std::collections::HashSet::new();
        state
            .items
            .retain(|item| !item.id.trim().is_empty() && seen.insert(item.id.clone()));
        Ok(state)
    }

    pub fn save(&self, state_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(state_dir)
            .with_context(|| format!("cannot create {}", state_dir.display()))?;
        let data = serde_json::to_vec_pretty(self).context("serializing sharing state")?;
        write_atomic(&Self::path(state_dir), &data)
    }

    pub fn item(&self, id: &str) -> Option<&SharingItem> {
        self.items.iter().find(|item| item.id == id)
    }

    pub fn item_mut(&mut self, id: &str) -> Option<&mut SharingItem> {
        self.items.iter_mut().find(|item| item.id == id)
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.item(id).map(|item| item.enabled).unwrap_or(false)
    }

    pub fn set_master(&mut self, enabled: bool) {
        self.master_enabled = enabled;
    }

    pub fn enable(&mut self, id: &str, mode: ItemMode) -> Result<()> {
        let id = id.trim();
        if id.is_empty() {
            anyhow::bail!("an item id is required");
        }
        let item = match self.item_mut(id) {
            Some(item) => item,
            None => {
                self.items.push(SharingItem {
                    id: id.to_string(),
                    enabled: false,
                    mode: default_item_mode(),
                    added_at: Local::now().to_rfc3339(),
                    paused: false,
                    license_ack: None,
                });
                self.items.last_mut().expect("item was just inserted")
            }
        };
        item.enabled = true;
        item.mode = mode.as_str().to_string();
        item.paused = false;
        Ok(())
    }

    pub fn set_paused(&mut self, id: &str, paused: bool) -> bool {
        match self.item_mut(id) {
            Some(item) => {
                item.paused = paused;
                true
            }
            None => false,
        }
    }

    pub fn set_license_ack(&mut self, id: &str, ack: LicenseAck) -> bool {
        match self.item_mut(id) {
            Some(item) => {
                item.license_ack = Some(ack);
                true
            }
            None => false,
        }
    }

    pub fn disable(&mut self, id: &str) -> bool {
        match self.item_mut(id) {
            Some(item) => {
                item.enabled = false;
                item.paused = false;
                true
            }
            None => false,
        }
    }

    pub fn enabled_items(&self) -> Vec<SharingItem> {
        self.items
            .iter()
            .filter(|item| item.enabled)
            .cloned()
            .collect()
    }
}

impl Config {
    pub fn sharing_state_path(&self) -> PathBuf {
        SharingState::path(self.state_dir())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arca-sharing-state-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn defaults_to_off_and_writes_atomically() {
        let dir = temp_dir("defaults");
        let state = SharingState::load(&dir).unwrap();
        assert!(!state.master_enabled);
        assert!(state.items.is_empty());

        let mut state = state;
        state.enable("demo", ItemMode::Seed).unwrap();
        state.save(&dir).unwrap();
        let reloaded = SharingState::load(&dir).unwrap();
        assert!(!reloaded.master_enabled);
        assert!(reloaded.is_enabled("demo"));
        assert_eq!(reloaded.item("demo").unwrap().mode, "seed");
        assert_eq!(reloaded.schema, SHARING_STATE_SCHEMA);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn master_switch_is_independent_from_item_opt_in() {
        let mut state = SharingState::default();
        state.enable("demo", ItemMode::Auto).unwrap();
        assert!(!state.master_enabled);
        state.set_master(true);
        assert!(state.master_enabled);
        state.disable("demo");
        assert!(state.master_enabled);
        assert!(!state.is_enabled("demo"));
    }

    #[test]
    fn pause_is_persisted_and_cleared_by_enable_and_disable() {
        let dir = temp_dir("pause");
        let mut state = SharingState::default();
        state.enable("demo", ItemMode::Auto).unwrap();
        assert!(state.set_paused("demo", true));
        state.save(&dir).unwrap();
        let reloaded = SharingState::load(&dir).unwrap();
        assert!(reloaded.item("demo").unwrap().paused);

        let mut reloaded = reloaded;
        reloaded.enable("demo", ItemMode::Seed).unwrap();
        assert!(!reloaded.item("demo").unwrap().paused);
        reloaded.set_paused("demo", true);
        assert!(reloaded.disable("demo"));
        assert!(!reloaded.item("demo").unwrap().paused);
        assert!(!reloaded.set_paused("missing", true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disable_keeps_history_but_removes_opt_in() {
        let mut state = SharingState::default();
        state.enable("demo", ItemMode::Auto).unwrap();
        assert!(state.disable("demo"));
        assert!(!state.is_enabled("demo"));
        assert_eq!(state.items.len(), 1);
        assert!(!state.disable("missing"));
    }

    #[test]
    fn rejects_unknown_schema_and_duplicate_items_are_dropped() {
        let dir = temp_dir("schema");
        std::fs::write(
            SharingState::path(&dir),
            r#"{"schema": 99, "enabled": true, "items": []}"#,
        )
        .unwrap();
        assert!(SharingState::load(&dir).is_err());

        std::fs::write(
            SharingState::path(&dir),
            r#"{"schema": 1, "enabled": true, "items": [
                {"id": "a", "enabled": true},
                {"id": "a", "enabled": false}
            ]}"#,
        )
        .unwrap();
        let state = SharingState::load(&dir).unwrap();
        assert_eq!(state.items.len(), 1);
        assert!(state.is_enabled("a"));
        assert!(!state.master_enabled);
        assert_eq!(state.schema, SHARING_STATE_SCHEMA);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn license_ack_roundtrips_and_old_state_still_loads() {
        let dir = temp_dir("ack");
        let mut state = SharingState::default();
        state.enable("demo", ItemMode::Seed).unwrap();
        let ack = LicenseAck {
            fingerprint: "v1:abc".to_string(),
            accepted_at: "2026-01-01T00:00:00+01:00".to_string(),
            scope: "lan".to_string(),
            policy_version: 1,
        };
        assert!(state.set_license_ack("demo", ack.clone()));
        state.save(&dir).unwrap();
        let reloaded = SharingState::load(&dir).unwrap();
        assert_eq!(reloaded.item("demo").unwrap().license_ack, Some(ack));
        let _ = std::fs::remove_dir_all(&dir);

        let legacy = temp_dir("legacy");
        std::fs::write(
            SharingState::path(&legacy),
            r#"{"schema":1,"enabled":true,"items":[{"id":"demo","enabled":true,"mode":"seed"}]}"#,
        )
        .unwrap();
        let loaded = SharingState::load(&legacy).unwrap();
        assert!(loaded.item("demo").unwrap().license_ack.is_none());
        assert!(!loaded.master_enabled);
        assert!(loaded.is_enabled("demo"));
        let _ = std::fs::remove_dir_all(&legacy);
    }

    #[test]
    fn item_mode_parses_case_insensitively() {
        assert_eq!(ItemMode::parse("SEED").unwrap(), ItemMode::Seed);
        assert_eq!(ItemMode::parse("").unwrap(), ItemMode::Auto);
        assert!(ItemMode::parse("nope").is_err());
    }
}
