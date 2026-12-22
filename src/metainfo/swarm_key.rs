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
    let info = info_dict_bytes(lock)?;
    let digest = Sha1::digest(&info);
    Ok(SwarmKey(digest.into()))
}

/// Returns the v1 info dictionary for the lock.
///
/// Locks completed by a peer download store the exact bytes received from the
/// swarm. Using them verbatim is required to announce the same infohash on a
/// re-seed, because a peer may have used a single-file layout, extra keys or a
/// non-canonical bencoding. Older locks fall back to the canonical encoding
/// derived from the piece fields.
pub fn info_dict_bytes(lock: &Lock) -> Result<Vec<u8>> {
    let _ = complete_metainfo(lock)?;
    match lock.info_dict.as_deref() {
        Some(raw) => hex::decode(raw).map_err(|_| {
            MetainfoError::InvalidMetainfo("info dictionary is not valid hex".to_string())
        }),
        None => encode_info_dict(lock),
    }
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
            source_url: String::new(),
            source_revision_url: String::new(),
            target: target.to_string(),
            total_bytes: files.iter().map(|file| file.size).sum(),
            files,
            selection: None,
            repo_meta: None,
            piece_size: Some(262_144),
            pieces: Some(pieces),
            piece_protocol: Some("v1".to_string()),
            info_dict: None,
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
    fn stored_raw_info_dict_is_used_verbatim() {
        let mut lock = single_lock();
        let piece = hex::decode(ABC_SHA1).unwrap();
        let mut raw = Vec::new();
        raw.extend_from_slice(b"d6:lengthi3e4:name4:demo12:piece lengthi262144e6:pieces20:");
        raw.extend_from_slice(&piece);
        raw.extend_from_slice(b"7:privatei1ee");
        lock.info_dict = Some(hex::encode(&raw));

        assert_eq!(info_dict_bytes(&lock).unwrap(), raw);
        assert_eq!(
            derive_swarm_key(&lock).unwrap().as_bytes(),
            &Sha1::digest(&raw)[..]
        );
        assert_ne!(
            derive_swarm_key(&lock).unwrap(),
            derive_swarm_key(&single_lock()).unwrap()
        );
    }

    #[test]
    fn non_canonical_multi_file_dict_survives_reseed() {
        let mut lock = complete_lock(
            "demo",
            "01_modelli/demo",
            vec![entry("z/b.txt", 1), entry("a.txt", 1)],
            vec!["0".repeat(40)],
        );
        let mut raw = Vec::new();
        raw.extend_from_slice(
            b"d5:filesld6:lengthi1e4:pathl1:z5:b.txteed6:lengthi1e4:pathl5:a.txteee4:name4:demo12:piece lengthi262144e6:pieces20:",
        );
        raw.extend_from_slice(&[0u8; 20]);
        raw.push(b'e');
        lock.info_dict = Some(hex::encode(&raw));

        assert_eq!(info_dict_bytes(&lock).unwrap(), raw);
        assert_eq!(
            derive_swarm_key(&lock).unwrap().as_bytes(),
            &Sha1::digest(&raw)[..]
        );
        assert_ne!(
            derive_swarm_key(&lock).unwrap(),
            derive_swarm_key(&complete_lock(
                "demo",
                "01_modelli/demo",
                vec![entry("z/b.txt", 1), entry("a.txt", 1)],
                vec!["0".repeat(40)],
            ))
            .unwrap()
        );
    }

    #[test]
    fn invalid_stored_info_dict_is_refused() {
        let mut lock = single_lock();
        lock.info_dict = Some("zz".to_string());
        assert!(matches!(
            info_dict_bytes(&lock),
            Err(MetainfoError::InvalidMetainfo(_))
        ));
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

    const ONE_TORRENT_HEX: &str = "64383a616e6e6f756e636533323a68747470733a2f2f747261636b65722e6578616d706c652f616e6e6f756e6365343a696e666f64353a66696c65736c64363a6c656e677468693365343a706174686c353a612e747874656565343a6e616d65343a64656d6f31323a7069656365206c656e6774686932363231343465363a70696563657332303aa9993e364706816aba3e25717850c26c9cd0d89d6565";
    const ONE_KEY: &str = "357d9e403d1dcfb48ed93fa89a8e34df931b6f1a";
    const ONE_PIECE: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";
    const MULTI_TORRENT_HEX: &str = "64383a616e6e6f756e636533323a68747470733a2f2f747261636b65722e6578616d706c652f616e6e6f756e6365343a696e666f64353a66696c65736c64363a6c656e677468693165343a706174686c353a612e747874656564363a6c656e677468693165343a706174686c313a7a353a622e747874656565343a6e616d6531303a64656d6f2d6d756c746931323a7069656365206c656e6774686932363231343465363a70696563657332303a06d945942aa26a61be18c3e22bf19bbca8dd2b5d6565";
    const MULTI_KEY: &str = "4240eacc4cbfd4f3ed4626202846db40294ecdcd";
    const MULTI_PIECE: &str = "06d945942aa26a61be18c3e22bf19bbca8dd2b5d";

    fn bytes_at(input: &[u8], pos: usize) -> (&[u8], usize) {
        assert!(
            input[pos].is_ascii_digit(),
            "expected a bencode byte string"
        );
        let colon = input[pos..]
            .iter()
            .position(|&byte| byte == b':')
            .map(|offset| pos + offset)
            .expect("byte string length");
        let len: usize = std::str::from_utf8(&input[pos..colon])
            .unwrap()
            .parse()
            .unwrap();
        let start = colon + 1;
        (&input[start..start + len], start + len)
    }

    fn value_end(input: &[u8], pos: usize) -> usize {
        match input[pos] {
            b'i' => {
                pos + 2
                    + input[pos + 1..]
                        .iter()
                        .position(|&byte| byte == b'e')
                        .unwrap()
            }
            b'l' | b'd' => {
                let mut cursor = pos + 1;
                while input[cursor] != b'e' {
                    cursor = value_end(input, cursor);
                }
                cursor + 1
            }
            b'0'..=b'9' => bytes_at(input, pos).1,
            other => panic!("unexpected bencode byte {other}"),
        }
    }

    fn dict_entries(input: &[u8]) -> Vec<(&[u8], usize, usize)> {
        assert_eq!(input.first(), Some(&b'd'));
        let mut entries = Vec::new();
        let mut cursor = 1;
        while input[cursor] != b'e' {
            let (key, value) = bytes_at(input, cursor);
            let start = value;
            let end = value_end(input, start);
            entries.push((key, start, end));
            cursor = end;
        }
        entries
    }

    fn info_slice(document: &[u8]) -> &[u8] {
        for (key, start, end) in dict_entries(document) {
            if key == b"info" {
                return &document[start..end];
            }
        }
        panic!("torrent has no info dictionary");
    }

    fn info_keys_and_pieces(info: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
        let mut keys = Vec::new();
        let mut pieces = Vec::new();
        for (key, start, _) in dict_entries(info) {
            keys.push(key.to_vec());
            if key == b"pieces" {
                pieces = bytes_at(info, start).0.to_vec();
            }
        }
        (keys, pieces)
    }

    fn fixture_lock(id: &str, target: &str, files: Vec<FileEntry>, piece: &str) -> Lock {
        Lock {
            id: id.to_string(),
            repo: "demo/tiny".to_string(),
            repo_type: "model".to_string(),
            commit: "abc123".to_string(),
            revision_requested: "main".to_string(),
            downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: target.to_string(),
            total_bytes: files.iter().map(|file| file.size).sum(),
            files,
            selection: None,
            repo_meta: None,
            piece_size: Some(262_144),
            pieces: Some(vec![piece.to_string()]),
            piece_protocol: Some("v1".to_string()),
            info_dict: None,
        }
    }

    fn assert_torrent_fixture(torrent_hex: &str, lock: Lock, expected_key: &str) {
        let torrent = hex::decode(torrent_hex).unwrap();
        let expected_info = info_slice(&torrent).to_vec();
        let actual_info = info_dict_bytes(&lock).unwrap();
        assert_eq!(actual_info, expected_info);

        let (keys, pieces) = info_keys_and_pieces(&expected_info);
        assert_eq!(
            keys,
            vec![
                b"files".to_vec(),
                b"name".to_vec(),
                b"piece length".to_vec(),
                b"pieces".to_vec()
            ]
        );
        let marker = expected_info
            .windows(b"6:pieces".len())
            .position(|window| window == b"6:pieces")
            .unwrap();
        assert!(expected_info[marker + b"6:pieces".len()].is_ascii_digit());
        assert_eq!(pieces.len(), 20);

        let key = derive_swarm_key(&lock).unwrap();
        assert_eq!(key.to_hex(), expected_key);
        assert_eq!(key.as_bytes(), &Sha1::digest(&expected_info)[..]);
    }

    #[test]
    fn one_file_torrent_fixture_matches_info_bytes_key_and_shape() {
        let lock = fixture_lock(
            "demo",
            "01_modelli/demo",
            vec![entry("a.txt", 3)],
            ONE_PIECE,
        );
        let torrent = hex::decode(ONE_TORRENT_HEX).unwrap();
        assert_eq!(
            info_slice(&torrent)[..],
            info_dict_bytes(&lock).unwrap()[..]
        );
        let (_, pieces) = info_keys_and_pieces(info_slice(&torrent));
        assert_eq!(pieces, hex::decode(ONE_PIECE).unwrap());
        assert_torrent_fixture(ONE_TORRENT_HEX, lock, ONE_KEY);
    }

    #[test]
    fn multi_file_torrent_fixture_matches_info_bytes_key_and_shape() {
        let lock = fixture_lock(
            "demo-multi",
            "01_modelli/demo-multi",
            vec![entry("a.txt", 1), entry("z/b.txt", 1)],
            MULTI_PIECE,
        );
        let torrent = hex::decode(MULTI_TORRENT_HEX).unwrap();
        assert_eq!(
            info_slice(&torrent)[..],
            info_dict_bytes(&lock).unwrap()[..]
        );
        let (_, pieces) = info_keys_and_pieces(info_slice(&torrent));
        assert_eq!(pieces, hex::decode(MULTI_PIECE).unwrap());
        assert_torrent_fixture(MULTI_TORRENT_HEX, lock, MULTI_KEY);
    }
}
