use crate::archive::{
    gated_flag, is_declared_license, is_documentation_path, FileEntry, ManifestItem, RepoMetadata,
};
use crate::sharing::state::LicenseAck;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Bump when the decision rules or the fingerprint inputs change. A stored
/// acknowledgement from an older policy no longer satisfies the current one.
pub const POLICY_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Redistribution {
    Allowed,
    Conditional,
    Blocked,
    Unknown,
}

impl Redistribution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Conditional => "conditional",
            Self::Blocked => "blocked",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    AckRequired,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyFacts {
    /// License as declared in the manifest or captured from the source.
    pub license: String,
    pub license_declared: bool,
    /// `manifest`, `repository`, or empty when no declaration was found.
    pub license_source: String,
    /// Documentation files archived with the item (README, LICENSE, NOTICE).
    pub license_files: Vec<String>,
    pub gated: bool,
    pub redistribution: Redistribution,
    /// Stable digest of the inputs that a licence acknowledgement covers.
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyCheck {
    pub decision: Decision,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub facts: PolicyFacts,
    pub warnings: Vec<String>,
}

impl PolicyCheck {
    pub fn ack_required(&self) -> bool {
        self.decision == Decision::AckRequired
    }
}

/// Error returned when an item can be shared on the LAN only after the
/// operator accepts the licence/access risk. It is structured so the admin
/// API can answer with a stable `license_ack_required` code.
#[derive(Debug, Clone, Serialize)]
pub struct LicenseAckRequired {
    pub reason: String,
    pub facts: PolicyFacts,
    pub warnings: Vec<String>,
}

impl std::fmt::Display for LicenseAckRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "license acknowledgement required: {}", self.reason)?;
        if !self.warnings.is_empty() {
            write!(f, ". {}", self.warnings.join(" "))?;
        }
        write!(
            f,
            ". Re-run with --accept-license-risk only if you have the right to share this item"
        )
    }
}

impl std::error::Error for LicenseAckRequired {}

/// Error returned when policy forbids sharing the item in the current mode.
/// Acknowledgement cannot override this block.
#[derive(Debug, Clone, Serialize)]
pub struct SharingBlocked {
    pub reason: String,
    pub facts: PolicyFacts,
    pub warnings: Vec<String>,
}

impl std::fmt::Display for SharingBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "sharing blocked by policy: {}", self.reason)?;
        if !self.warnings.is_empty() {
            write!(f, ". {}", self.warnings.join(" "))?;
        }
        Ok(())
    }
}

impl std::error::Error for SharingBlocked {}

/// Evaluate the redistribution policy for one item.
///
/// `item` is the manifest entry, or `None` when the item exists only as a lock
/// (for example after a metadata download). `files` comes from the lock and is
/// used only for advisory warnings. `wide` is true when `sharing.mode` is
/// `wide`; a wide scope never accepts gated or unverified licence terms.
pub fn evaluate(
    item: Option<&ManifestItem>,
    repo_meta: Option<&RepoMetadata>,
    files: &[FileEntry],
    wide: bool,
    ack: Option<&LicenseAck>,
) -> PolicyCheck {
    let facts = facts(item, repo_meta, files);
    let mut warnings = Vec::new();

    if let Some(warning) = pickle_warning(files) {
        warnings.push(warning);
    }
    if !facts.license_declared {
        warnings.push(
            "License not declared: redistribution terms are unknown; check the source before sharing."
                .to_string(),
        );
    } else if facts.redistribution == Redistribution::Conditional {
        warnings.push(
            "Conditional redistribution: verify the license terms before sharing or mirroring."
                .to_string(),
        );
    } else if facts.redistribution == Redistribution::Unknown {
        warnings.push(
            "Redistribution status could not be verified: treat the item as not redistributable until checked."
                .to_string(),
        );
    }
    if facts.license_declared && facts.license_files.is_empty() {
        warnings.push(
            "No README or licence file is archived: the declaration comes from metadata only."
                .to_string(),
        );
    }
    if facts.gated {
        warnings.push(
            "Gated item: the source repository requires accepting its terms; sharing may violate them."
                .to_string(),
        );
    }

    if facts.redistribution == Redistribution::Blocked {
        return blocked(
            "the item is marked not redistributable (redistributable = false)",
            facts,
            warnings,
        );
    }
    if wide && facts.gated {
        return blocked("gated items cannot be shared in wide mode", facts, warnings);
    }
    if wide && !facts.license_declared {
        return blocked(
            "items without a declared license cannot be shared in wide mode",
            facts,
            warnings,
        );
    }
    if wide && facts.license_files.is_empty() {
        return blocked(
            "items without an archived README or licence file cannot be shared in wide mode",
            facts,
            warnings,
        );
    }
    if wide && facts.redistribution != Redistribution::Allowed {
        return blocked(
            "only items with clearly allowed redistribution can be shared in wide mode",
            facts,
            warnings,
        );
    }

    let needs_ack =
        facts.gated || !facts.license_declared || facts.redistribution != Redistribution::Allowed;
    if needs_ack && !ack.is_some_and(|ack| ack_covers(ack, &facts)) {
        let reason = if facts.gated {
            "the item is gated"
        } else if !facts.license_declared {
            "the item has no declared license"
        } else if facts.redistribution == Redistribution::Conditional {
            "the license is conditional"
        } else {
            "the redistribution status is unverified"
        };
        return PolicyCheck {
            decision: Decision::AckRequired,
            reason: Some(reason.to_string()),
            facts,
            warnings,
        };
    }

    PolicyCheck {
        decision: Decision::Allow,
        reason: None,
        facts,
        warnings,
    }
}

pub fn acknowledgement(facts: &PolicyFacts, wide: bool) -> LicenseAck {
    LicenseAck {
        fingerprint: facts.fingerprint.clone(),
        accepted_at: chrono::Local::now().to_rfc3339(),
        scope: if wide { "wide" } else { "lan" }.to_string(),
        policy_version: POLICY_VERSION,
    }
}

pub fn ack_covers(ack: &LicenseAck, facts: &PolicyFacts) -> bool {
    ack.policy_version == POLICY_VERSION
        && !ack.fingerprint.is_empty()
        && ack.fingerprint == facts.fingerprint
}

fn blocked(reason: &str, facts: PolicyFacts, warnings: Vec<String>) -> PolicyCheck {
    PolicyCheck {
        decision: Decision::Block,
        reason: Some(reason.to_string()),
        facts,
        warnings,
    }
}

fn facts(
    item: Option<&ManifestItem>,
    repo_meta: Option<&RepoMetadata>,
    files: &[FileEntry],
) -> PolicyFacts {
    let manifest_license = item
        .map(|item| item.license.trim().to_string())
        .unwrap_or_default();
    let source_license = repo_meta
        .map(|meta| meta.license.trim().to_string())
        .unwrap_or_default();
    let (license, license_source) = if is_declared_license(&manifest_license) {
        (manifest_license, "manifest".to_string())
    } else if is_declared_license(&source_license) {
        (source_license, "repository".to_string())
    } else if !manifest_license.is_empty() {
        (manifest_license, String::new())
    } else {
        (source_license, String::new())
    };
    let license_declared = is_declared_license(&license);
    let gated = item.map(|item| is_gated(&item.gated)).unwrap_or(false)
        || repo_meta.map(|meta| is_gated(&meta.gated)).unwrap_or(false);
    let redistribution = item
        .map(|item| parse_redistribution(&item.redistributable))
        .unwrap_or(Redistribution::Unknown);
    let mut license_files: Vec<String> = repo_meta
        .map(|meta| meta.documentation.clone())
        .unwrap_or_default();
    if license_files.is_empty() {
        license_files = files
            .iter()
            .filter(|file| is_documentation_path(&file.path))
            .map(|file| file.path.clone())
            .collect();
    }
    license_files.sort();
    license_files.dedup();
    let present = item.is_some() || repo_meta.is_some();
    PolicyFacts {
        license: license.clone(),
        license_declared,
        license_source: license_source.clone(),
        fingerprint: fingerprint(
            present,
            &license,
            &license_source,
            gated,
            redistribution,
            !license_files.is_empty(),
        ),
        license_files,
        gated,
        redistribution,
    }
}

fn fingerprint(
    present: bool,
    license: &str,
    license_source: &str,
    gated: bool,
    redistribution: Redistribution,
    license_file_present: bool,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "arca-sharing-policy-v{POLICY_VERSION}|present={present}|license={license}|source={license_source}|gated={gated}|redistribution={}|license_file={license_file_present}",
            redistribution.as_str()
        )
        .as_bytes(),
    );
    format!("v{POLICY_VERSION}:{}", hex::encode(hasher.finalize()))
}

fn is_gated(value: &Value) -> bool {
    gated_flag(value)
}

fn parse_redistribution(value: &Value) -> Redistribution {
    match value {
        Value::Bool(true) => Redistribution::Allowed,
        Value::Bool(false) => Redistribution::Blocked,
        Value::String(value) => match value.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "allowed" | "redistributable" => Redistribution::Allowed,
            "false" | "no" | "blocked" | "prohibited" | "not redistributable" => {
                Redistribution::Blocked
            }
            "conditional" | "ask" => Redistribution::Conditional,
            _ => Redistribution::Unknown,
        },
        Value::Null => Redistribution::Unknown,
        Value::Number(number) => match number.as_i64() {
            Some(1) => Redistribution::Allowed,
            Some(0) => Redistribution::Blocked,
            _ => Redistribution::Unknown,
        },
        Value::Array(_) | Value::Object(_) => Redistribution::Unknown,
    }
}

const PICKLE_EXTENSIONS: &[&str] = &[
    "pkl", "pickle", "pt", "pth", "ckpt", "joblib", "npy", "npz", "bin",
];

/// Advisory only: a warning never changes the decision. Loading a
/// pickle-based checkpoint can execute code even when the file hash matches.
fn pickle_warning(files: &[FileEntry]) -> Option<String> {
    let mut count = 0usize;
    let mut examples = Vec::new();
    for file in files {
        let name = file
            .path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&file.path)
            .to_ascii_lowercase();
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);
        if extension.is_some_and(|extension| PICKLE_EXTENSIONS.contains(&extension)) {
            count += 1;
            if examples.len() < 3 {
                examples.push(file.path.clone());
            }
        }
    }
    if count == 0 {
        return None;
    }
    Some(format!(
        "{count} file(s) may use pickle-based serialization (for example {}); loading them can execute code. Prefer safetensors and load only from sources you trust.",
        examples.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest_item(license: &str, gated: Value, redistributable: Value) -> ManifestItem {
        serde_json::from_value(json!({
            "id": "demo",
            "license": license,
            "gated": gated,
            "redistributable": redistributable,
        }))
        .unwrap()
    }

    fn allowed() -> ManifestItem {
        manifest_item("apache-2.0", json!(false), json!(true))
    }

    fn file(path: &str) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size: 1,
            sha256: String::new(),
        }
    }

    #[test]
    fn clear_license_allows_lan_without_ack() {
        let check = evaluate(Some(&allowed()), None, &[], false, None);
        assert_eq!(check.decision, Decision::Allow);
        assert!(!check.facts.gated);
        assert_eq!(check.facts.redistribution, Redistribution::Allowed);
    }

    #[test]
    fn non_redistributable_is_blocked_even_with_ack() {
        let item = manifest_item("mit", json!(false), json!(false));
        let check = evaluate(Some(&item), None, &[], false, None);
        let ack = acknowledgement(&check.facts, false);
        let check = evaluate(Some(&item), None, &[], false, Some(&ack));
        assert_eq!(check.decision, Decision::Block);
        assert!(check.facts.license_declared);
    }

    #[test]
    fn gated_lan_requires_ack_and_accepts_matching_one() {
        let item = manifest_item("mit", json!("auto"), json!(true));
        let check = evaluate(Some(&item), None, &[], false, None);
        assert_eq!(check.decision, Decision::AckRequired);
        let ack = acknowledgement(&check.facts, false);
        let check = evaluate(Some(&item), None, &[], false, Some(&ack));
        assert_eq!(check.decision, Decision::Allow);
    }

    #[test]
    fn conditional_and_undeclared_licenses_require_ack() {
        for item in [
            manifest_item("cc-by-nc-4.0", json!(false), json!("conditional")),
            manifest_item("", json!(false), json!(true)),
            manifest_item("unknown", json!(false), json!(true)),
        ] {
            let check = evaluate(Some(&item), None, &[], false, None);
            assert_eq!(check.decision, Decision::AckRequired);
        }
    }

    #[test]
    fn stale_ack_does_not_cover_changed_metadata() {
        let item = manifest_item("mit", json!(false), json!(true));
        let check = evaluate(Some(&item), None, &[], false, None);
        let ack = acknowledgement(&check.facts, false);
        let changed = manifest_item("cc-by-nc-4.0", json!(false), json!("conditional"));
        let check = evaluate(Some(&changed), None, &[], false, Some(&ack));
        assert_eq!(check.facts.license, "cc-by-nc-4.0");
        assert_ne!(ack.fingerprint, check.facts.fingerprint);
        assert_eq!(check.decision, Decision::AckRequired);
    }

    #[test]
    fn wide_mode_blocks_gated_unlicensed_and_conditional_items() {
        for item in [
            manifest_item("mit", json!(true), json!(true)),
            manifest_item("", json!(false), json!(true)),
            manifest_item("cc-by-4.0", json!(false), json!("conditional")),
        ] {
            let check = evaluate(Some(&item), None, &[], true, None);
            assert_eq!(check.decision, Decision::Block);
        }
        let check = evaluate(Some(&allowed()), None, &[file("README.md")], true, None);
        assert_eq!(check.decision, Decision::Allow);
        let no_docs = evaluate(
            Some(&allowed()),
            None,
            &[file("weights.safetensors")],
            true,
            None,
        );
        assert_eq!(no_docs.decision, Decision::Block);
    }

    #[test]
    fn repository_metadata_fills_an_empty_manifest_license() {
        let item = manifest_item("", json!(false), json!(true));
        let meta = RepoMetadata {
            license: "apache-2.0".to_string(),
            license_source: "huggingface-card".to_string(),
            gated: json!(false),
            documentation: vec!["README.md".to_string()],
            ..Default::default()
        };
        let check = evaluate(Some(&item), Some(&meta), &[file("README.md")], false, None);
        assert_eq!(check.facts.license, "apache-2.0");
        assert_eq!(check.facts.license_source, "repository");
        assert_eq!(check.facts.license_files, vec!["README.md"]);
        assert_eq!(check.decision, Decision::Allow);
    }

    #[test]
    fn repository_gated_flag_cannot_be_hidden_by_the_manifest() {
        let item = manifest_item("mit", json!(false), json!(true));
        let meta = RepoMetadata {
            license: "mit".to_string(),
            license_source: "huggingface-card".to_string(),
            gated: json!("auto"),
            documentation: vec!["README.md".to_string()],
            ..Default::default()
        };
        let check = evaluate(Some(&item), Some(&meta), &[file("README.md")], false, None);
        assert!(check.facts.gated);
        assert_eq!(check.decision, Decision::AckRequired);
    }

    #[test]
    fn missing_manifest_entry_is_unknown_and_needs_ack_on_lan() {
        let check = evaluate(None, None, &[], false, None);
        assert_eq!(check.decision, Decision::AckRequired);
        assert_eq!(check.facts.redistribution, Redistribution::Unknown);
        assert!(!check.facts.license_declared);
        let ack = acknowledgement(&check.facts, false);
        assert_eq!(
            evaluate(None, None, &[], false, Some(&ack)).decision,
            Decision::Allow
        );
        assert_eq!(
            evaluate(None, None, &[], true, None).decision,
            Decision::Block
        );
    }

    #[test]
    fn pickle_formats_are_warned_about_but_not_blocked() {
        let files = [
            file("README.md"),
            file("model.pytorch_model.bin"),
            file("weights.safetensors"),
        ];
        let check = evaluate(Some(&allowed()), None, &files, false, None);
        assert_eq!(check.decision, Decision::Allow);
        assert_eq!(check.warnings.len(), 1);
        assert!(check.warnings[0].contains("pickle"), "{:?}", check.warnings);

        let clean = evaluate(
            Some(&allowed()),
            None,
            &[
                file("README.md"),
                file("weights.safetensors"),
                file("config.json"),
            ],
            false,
            None,
        );
        assert!(clean.warnings.is_empty());
    }

    #[test]
    fn gated_value_shapes_are_conservative() {
        let cases = [
            (json!(true), true),
            (json!("auto"), true),
            (json!("manual"), true),
            (json!("false"), false),
            (json!(""), false),
            (json!(false), false),
            (json!(null), false),
        ];
        for (value, expected) in cases {
            assert_eq!(is_gated(&value), expected, "{value}");
        }
    }

    #[test]
    fn redistributable_value_shapes_are_parsed() {
        let cases = [
            (json!(true), Redistribution::Allowed),
            (json!("true"), Redistribution::Allowed),
            (json!(false), Redistribution::Blocked),
            (json!("false"), Redistribution::Blocked),
            (json!("conditional"), Redistribution::Conditional),
            (json!("check"), Redistribution::Unknown),
            (json!(null), Redistribution::Unknown),
        ];
        for (value, expected) in cases {
            assert_eq!(parse_redistribution(&value), expected, "{value}");
        }
    }
}
