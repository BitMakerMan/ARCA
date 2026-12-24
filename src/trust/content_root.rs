use crate::archive::{safe_relative, FileEntry};
use crate::metainfo::canonical::{canonical_layout, normalize_path};
use crate::trust::TrustError;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

pub const CONTENT_ROOT_DOMAIN_PREFIX: &[u8] = b"arca.content-root.v1\n";

/// SHA-256 of the header-only empty file list (`D32`).
pub const EMPTY_CONTENT_ROOT_HEX: &str =
    "5486843c7df73a95702c0e339eefcd78d3ecee9e753666895bade540fe56af52";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ContentRoot(String);

impl ContentRoot {
    pub fn from_hex(value: &str) -> Result<Self, TrustError> {
        let hex = value.trim();
        if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(TrustError::InvalidContentRoot(
                "expected 64 hexadecimal characters".to_string(),
            ));
        }
        Ok(Self(hex.to_ascii_lowercase()))
    }

    pub fn parse(value: &str) -> Result<Self, TrustError> {
        let raw = value.trim();
        let hex = raw.strip_prefix("sha256:").ok_or_else(|| {
            TrustError::InvalidContentRoot("content root must start with sha256:".to_string())
        })?;
        Self::from_hex(hex)
    }

    pub fn empty() -> Self {
        Self(EMPTY_CONTENT_ROOT_HEX.to_string())
    }

    pub fn as_hex(&self) -> &str {
        &self.0
    }

    pub fn as_prefixed(&self) -> String {
        format!("sha256:{}", self.0)
    }
}

impl fmt::Display for ContentRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sha256:{}", self.0)
    }
}

pub(crate) fn normalize_entry_sha256(raw: &str, path: &str) -> Result<String, TrustError> {
    let value = raw.trim();
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(TrustError::InvalidSha256(path.to_string()));
    }
    Ok(value.to_ascii_lowercase())
}

pub(crate) fn validate_normalized_path(path: &str, raw: &str) -> Result<(), TrustError> {
    if !safe_relative(Path::new(path)) {
        return Err(TrustError::UnsafePath(raw.to_string()));
    }
    Ok(())
}

pub fn from_entries(entries: &[FileEntry]) -> Result<ContentRoot, TrustError> {
    let layout = canonical_layout(entries)?;
    let mut hashes = BTreeMap::new();
    for entry in entries {
        let normalized = normalize_path(&entry.path)?;
        validate_normalized_path(&normalized, &entry.path)?;
        let sha256 = normalize_entry_sha256(&entry.sha256, &entry.path)?;
        hashes.insert(normalized, sha256);
    }

    let mut hasher = Sha256::new();
    hasher.update(CONTENT_ROOT_DOMAIN_PREFIX);
    for file in &layout.files {
        let sha256 = hashes.get(&file.path).ok_or_else(|| {
            TrustError::InvalidContentRoot("canonical layout and entry list disagree".to_string())
        })?;
        hasher.update(file.path.as_bytes());
        hasher.update(b"\0");
        hasher.update(file.size.to_string().as_bytes());
        hasher.update(b"\0");
        hasher.update(sha256.as_bytes());
        hasher.update(b"\n");
    }
    Ok(ContentRoot(hex::encode(hasher.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::FileEntry;

    fn entry(path: &str, size: u64, sha256: &str) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size,
            sha256: sha256.to_string(),
        }
    }

    const ABC_SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const EMPTY_SHA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const HELLO_SHA: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    const Z_SHA: &str = "594e519ae499312b29433b7dd8a97ff068defcba9755b6d5d00e84c524d67b06";

    #[test]
    fn single_file_golden_vector() {
        let root = from_entries(&[entry("a.txt", 3, ABC_SHA)]).unwrap();
        assert_eq!(
            root.as_hex(),
            "94dba217665e6fa890195091298740612e3c3f27069072728c6e484d5807b826"
        );
        assert_eq!(
            root.as_prefixed(),
            "sha256:94dba217665e6fa890195091298740612e3c3f27069072728c6e484d5807b826"
        );
    }

    #[test]
    fn multi_file_golden_vector_is_order_independent() {
        let files = [
            entry("z.bin", 1, Z_SHA),
            entry("dir/data.bin", 5, HELLO_SHA),
            entry("a.txt", 3, ABC_SHA),
        ];
        let reversed: Vec<FileEntry> = files.iter().rev().cloned().collect();
        let root = from_entries(&files).unwrap();
        assert_eq!(root, from_entries(&reversed).unwrap());
        assert_eq!(
            root.as_hex(),
            "ec513d1f8f68b7d2febbdfb3a71d650330e7d4a2cb4dfa554aa4551c42164216"
        );
    }

    #[test]
    fn unicode_path_golden_vector() {
        let root = from_entries(&[entry("Modèles/é.txt", 5, HELLO_SHA)]).unwrap();
        assert_eq!(
            root.as_hex(),
            "bac3c0f9388486915bdc67395e6d1c03e815a45225f1f4907d6af67f85cfd8d8"
        );
    }

    #[test]
    fn empty_file_golden_vector() {
        let root = from_entries(&[entry("empty", 0, EMPTY_SHA)]).unwrap();
        assert_eq!(
            root.as_hex(),
            "d8bc8fddcf27f14a4e47f4cdc72b3a4284d3fe420e1199d75f52413ad971ce84"
        );
    }

    #[test]
    fn empty_git_file_list_uses_header_only_root() {
        let root = from_entries(&[]).unwrap();
        assert_eq!(
            root.as_hex(),
            "5486843c7df73a95702c0e339eefcd78d3ecee9e753666895bade540fe56af52"
        );
        assert_eq!(root, ContentRoot::empty());
        assert_eq!(&root.as_hex()[..16], &EMPTY_CONTENT_ROOT_HEX[..16]);
    }

    #[test]
    fn normalizes_paths_and_hashes_case() {
        let backslash = entry("a\\b.txt", 3, &ABC_SHA.to_ascii_uppercase());
        let slash = entry("./a//b.txt", 3, ABC_SHA);
        let first = from_entries(&[backslash]).unwrap();
        let second = from_entries(&[slash]).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn rejects_unsafe_duplicate_colliding_or_hashless_entries() {
        assert!(matches!(
            from_entries(&[entry("../a.txt", 1, ABC_SHA)]),
            Err(TrustError::Metainfo(_))
        ));
        assert!(matches!(
            from_entries(&[entry("CON", 1, ABC_SHA)]),
            Err(TrustError::UnsafePath(_))
        ));
        assert!(matches!(
            from_entries(&[entry("a.txt", 3, ABC_SHA), entry("./a.txt", 3, ABC_SHA)]),
            Err(TrustError::Metainfo(_))
        ));
        assert!(matches!(
            from_entries(&[
                entry("Readme.md", 3, ABC_SHA),
                entry("README.md", 3, ABC_SHA)
            ]),
            Err(TrustError::Metainfo(_))
        ));
        assert!(matches!(
            from_entries(&[entry("a.txt", 3, "")]),
            Err(TrustError::InvalidSha256(_))
        ));
        assert!(matches!(
            from_entries(&[entry("a.txt", 3, "xyz")]),
            Err(TrustError::InvalidSha256(_))
        ));
    }

    #[test]
    fn content_root_parsing_is_strict() {
        let root = ContentRoot::parse(&format!("sha256:{}", "A".repeat(64))).unwrap();
        assert_eq!(root.as_hex(), "a".repeat(64));
        assert!(ContentRoot::from_hex(&"a".repeat(63)).is_err());
        assert!(ContentRoot::parse(&"a".repeat(64)).is_err());
        assert!(ContentRoot::parse("sha256:zz").is_err());
    }
}
