use crate::archive::FileEntry;
use crate::metainfo::canonical::{canonical_layout, normalize_path};
use crate::trust::canonical_json::JsonValue;
use crate::trust::content_root::{
    from_entries, normalize_entry_sha256, validate_normalized_path, ContentRoot,
};
use crate::trust::TrustError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl TrustFile {
    pub fn to_entry(&self) -> FileEntry {
        FileEntry {
            path: self.path.clone(),
            size: self.size,
            sha256: self.sha256.clone(),
        }
    }
}

pub fn canonical_files_from_entries(entries: &[FileEntry]) -> Result<Vec<TrustFile>, TrustError> {
    let layout = canonical_layout(entries)?;
    let mut hashes = BTreeMap::new();
    for entry in entries {
        let normalized = normalize_path(&entry.path)?;
        validate_normalized_path(&normalized, &entry.path)?;
        let sha256 = normalize_entry_sha256(&entry.sha256, &entry.path)?;
        hashes.insert(normalized, sha256);
    }
    let mut files = Vec::with_capacity(layout.files.len());
    for file in layout.files {
        let sha256 = hashes.remove(&file.path).ok_or_else(|| {
            TrustError::InvalidContentRoot("canonical layout and entry list disagree".to_string())
        })?;
        files.push(TrustFile {
            path: file.path,
            size: file.size,
            sha256,
        });
    }
    Ok(files)
}

pub fn validate_trust_files(files: &[TrustFile]) -> Result<ContentRoot, TrustError> {
    let mut entries = Vec::with_capacity(files.len());
    for file in files {
        let normalized = normalize_path(&file.path)?;
        validate_normalized_path(&normalized, &file.path)?;
        if normalized != file.path {
            return Err(TrustError::InvalidContentRoot(format!(
                "file path is not canonical: {}",
                file.path
            )));
        }
        let sha256 = normalize_entry_sha256(&file.sha256, &file.path)?;
        if sha256 != file.sha256 {
            return Err(TrustError::InvalidSha256(file.path.clone()));
        }
        entries.push(
            TrustFile {
                path: file.path.clone(),
                size: file.size,
                sha256,
            }
            .to_entry(),
        );
    }
    from_entries(&entries)
}

pub fn files_json(files: &[TrustFile]) -> JsonValue {
    JsonValue::array(
        files
            .iter()
            .map(|file| {
                JsonValue::object([
                    ("path", JsonValue::string(&file.path)),
                    ("size", JsonValue::integer(file.size as i128)),
                    ("sha256", JsonValue::string(&file.sha256)),
                ])
            })
            .collect::<Result<Vec<_>, _>>()
            .expect("trust file objects have unique keys"),
    )
}

pub fn signed_at_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn validate_signed_at(value: &str) -> Result<(), TrustError> {
    if value.trim().is_empty() || chrono::DateTime::parse_from_rfc3339(value).is_err() {
        return Err(TrustError::InvalidEnvelope(
            "signed_at must be an RFC3339 timestamp".to_string(),
        ));
    }
    Ok(())
}

pub fn total_bytes(files: &[TrustFile]) -> Result<u64, TrustError> {
    files.iter().try_fold(0u64, |total, file| {
        total
            .checked_add(file.size)
            .ok_or_else(|| TrustError::InvalidContentRoot("file size overflow".to_string()))
    })
}

pub(crate) fn write_atomic(path: &std::path::Path, data: &[u8]) -> Result<(), TrustError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}
