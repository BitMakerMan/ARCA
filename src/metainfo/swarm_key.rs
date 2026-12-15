use super::canonical::{canonical_layout, normalize_path};
use super::persist::{lock_status, Metainfo, MetainfoStatus};
use super::{MetainfoError, Result};
use crate::archive::Lock;
use serde::Serialize;
use sha1::{Digest, Sha1};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwarmKey([u8; 20]);

impl SwarmKey {
    pub fn from_bytes(bytes: [u8; 20]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 20] {
        &self.0
    }

    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }
}

impl AsRef<[u8]> for SwarmKey {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Serialize)]
struct InfoDict {
    files: Vec<InfoFile>,
    name: String,
    #[serde(rename = "piece length")]
    piece_length: u32,
    #[serde(serialize_with = "serialize_binary")]
    pieces: Vec<u8>,
}

#[derive(Serialize)]
struct InfoFile {
    length: u64,
    path: Vec<String>,
}

fn serialize_binary<S>(value: &[u8], serializer: S) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_bytes(value)
}

pub fn derive_swarm_key(lock: &Lock) -> Result<SwarmKey> {
    let info = encode_info_dict(lock)?;
    let digest = Sha1::digest(&info);
    Ok(SwarmKey(digest.into()))
}

fn encode_info_dict(lock: &Lock) -> Result<Vec<u8>> {
    let metainfo = complete_metainfo(lock)?;
    let layout = canonical_layout(&lock.files)?;
    let files = layout
        .files
        .iter()
        .map(|file| InfoFile {
            length: file.size,
            path: file.path.split('/').map(str::to_string).collect(),
        })
        .collect();
    let info = InfoDict {
        files,
        name: item_name(lock)?,
        piece_length: metainfo.piece_size,
        pieces: decode_roots(&metainfo.pieces)?,
    };
    serde_bencode::to_bytes(&info).map_err(|error| MetainfoError::Bencode(error.to_string()))
}

fn complete_metainfo(lock: &Lock) -> Result<Metainfo> {
    match lock_status(lock)? {
        MetainfoStatus::Complete(metainfo) => Ok(metainfo),
        MetainfoStatus::Missing | MetainfoStatus::Partial => Err(MetainfoError::MissingMetainfo),
    }
}

fn decode_roots(roots: &[String]) -> Result<Vec<u8>> {
    let mut pieces = Vec::with_capacity(roots.len() * 20);
    for root in roots {
        let decoded =
            hex::decode(root).map_err(|_| MetainfoError::InvalidPieceRoot(root.clone()))?;
        if decoded.len() != 20 {
            return Err(MetainfoError::InvalidPieceRoot(root.clone()));
        }
        pieces.extend_from_slice(&decoded);
    }
    Ok(pieces)
}

fn item_name(lock: &Lock) -> Result<String> {
    if lock.target.trim().is_empty() {
        return fallback_name(lock);
    }
    match normalize_path(&lock.target) {
        Ok(path) => Ok(path.rsplit('/').next().unwrap_or(&path).to_string()),
        Err(MetainfoError::EmptyPath) => fallback_name(lock),
        Err(error) => Err(error),
    }
}

fn fallback_name(lock: &Lock) -> Result<String> {
    if lock.id.trim().is_empty() {
        Err(MetainfoError::InvalidMetainfo(
            "item name is empty".to_string(),
        ))
    } else {
        Ok(lock.id.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::FileEntry;
    use sha1::{Digest as _, Sha1};

    const ABC_SHA1: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";

    fn entry(path: &str, size: u64) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size,
            sha256: String::new(),
        }
    }

    fn complete_lock(id: &str, target: &str, files: Vec<FileEntry>, pieces: Vec<String>) -> Lock {
        Lock {
            id: id.to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            target: target.to_string(),
            total_bytes: files.iter().map(|file| file.size).sum(),
            files,
            selection: None,
            piece_size: Some(262_144),
            pieces: Some(pieces),
            piece_protocol: Some("v1".to_string()),
        }
    }

    fn single_lock() -> Lock {
        complete_lock(
            "demo",
            "01_modelli/demo",
            vec![entry("a.txt", 3)],
            vec![ABC_SHA1.to_string()],
        )
    }

    #[test]
    fn known_answer_info_dict_and_swarm_key() {
        let lock = single_lock();
        let piece = hex::decode(ABC_SHA1).unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(
            b"d5:filesld6:lengthi3e4:pathl5:a.txteee4:name4:demo12:piece lengthi262144e6:pieces20:",
        );
        expected.extend_from_slice(&piece);
        expected.push(b'e');

        assert_eq!(encode_info_dict(&lock).unwrap(), expected);
        let key = derive_swarm_key(&lock).unwrap();
        assert_eq!(key.as_bytes(), &Sha1::digest(&expected)[..]);
        assert_eq!(key.to_hex(), "357d9e403d1dcfb48ed93fa89a8e34df931b6f1a");
    }

    #[test]
    fn key_is_deterministic_and_twenty_bytes() {
        let lock = single_lock();
        let first = derive_swarm_key(&lock).unwrap();
        let second = derive_swarm_key(&lock).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.as_bytes().len(), 20);
        assert_eq!(first.as_ref().len(), 20);
        assert_eq!(first.to_hex().len(), 40);
    }

    #[test]
    fn multi_file_paths_follow_canonical_order() {
        let lock = complete_lock(
            "demo",
            "01_modelli/demo",
            vec![entry("z/b.txt", 1), entry("a.txt", 1)],
            vec!["0".repeat(40)],
        );
        let mut expected = Vec::new();
        expected.extend_from_slice(
            b"d5:filesld6:lengthi1e4:pathl5:a.txteed6:lengthi1e4:pathl1:z5:b.txteee4:name4:demo12:piece lengthi262144e6:pieces20:",
        );
        expected.extend_from_slice(&[0u8; 20]);
        expected.push(b'e');

        assert_eq!(encode_info_dict(&lock).unwrap(), expected);
        assert_eq!(
            derive_swarm_key(&lock).unwrap().to_hex(),
            "c1799f3ad1ac9c4b7853143c20ae4acffe78946a"
        );
    }

    #[test]
    fn name_falls_back_to_lock_id_for_empty_or_dot_target() {
        for target in ["", ".", "./"] {
            let mut lock = single_lock();
            lock.target = target.to_string();
            lock.id = "demo-id".to_string();
            let bytes = encode_info_dict(&lock).unwrap();
            assert!(
                bytes
                    .windows(b"4:name7:demo-id".len())
                    .any(|window| window == b"4:name7:demo-id"),
                "target {target:?} should fall back to lock.id"
            );
        }
    }

    #[test]
    fn pieces_are_encoded_as_binary_not_ascii_hex() {
        let lock = single_lock();
        let bytes = encode_info_dict(&lock).unwrap();
        let piece = hex::decode(ABC_SHA1).unwrap();
        assert!(bytes.windows(piece.len()).any(|window| window == piece));
        assert!(!bytes
            .windows(ABC_SHA1.len())
            .any(|window| window == ABC_SHA1.as_bytes()));
    }

    #[test]
    fn invalid_roots_are_refused() {
        let mut short = single_lock();
        short.pieces = Some(vec!["abcd".to_string()]);
        assert!(matches!(
            derive_swarm_key(&short),
            Err(MetainfoError::InvalidPieceRoot(_))
        ));

        let mut non_hex = single_lock();
        non_hex.pieces = Some(vec!["z".repeat(40)]);
        assert!(matches!(
            derive_swarm_key(&non_hex),
            Err(MetainfoError::InvalidPieceRoot(_))
        ));
    }

    #[test]
    fn unsupported_protocol_and_missing_metainfo_are_refused() {
        let mut unsupported = single_lock();
        unsupported.piece_protocol = Some("v2".to_string());
        assert!(matches!(
            derive_swarm_key(&unsupported),
            Err(MetainfoError::UnsupportedProtocol(_))
        ));

        let mut missing = single_lock();
        missing.piece_size = None;
        missing.pieces = None;
        missing.piece_protocol = None;
        assert!(matches!(
            derive_swarm_key(&missing),
            Err(MetainfoError::MissingMetainfo)
        ));

        let mut partial = single_lock();
        partial.pieces = None;
        assert!(matches!(
            derive_swarm_key(&partial),
            Err(MetainfoError::MissingMetainfo)
        ));
    }
}
