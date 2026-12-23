use super::codec::{MAX_BENCODE_DEPTH, MAX_METADATA_SIZE};
use crate::archive::{FileEntry, Lock};
use crate::metainfo::{
    normalize_path, piece_count, CanonicalFile, CanonicalLayout, Metainfo, PROTOCOL_V1,
};
use anyhow::{anyhow, bail, Context, Result};
use bencode::BencodeDeserializer;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

const ROOT_BYTES: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionalItem {
    pub info_hash: [u8; 20],
    pub name: String,
    pub piece_size: u32,
    pub pieces: Vec<String>,
    pub layout: CanonicalLayout,
    pub total_bytes: u64,
    pub single_file: bool,
    /// Original info dictionary bytes, kept verbatim so a re-seed announces
    /// the same infohash even for non-canonical encodings.
    pub info_dict: Vec<u8>,
}

impl ProvisionalItem {
    pub fn metainfo(&self) -> Metainfo {
        Metainfo {
            piece_size: self.piece_size,
            pieces: self.pieces.clone(),
            protocol: PROTOCOL_V1.to_string(),
        }
    }

    pub fn provisional_lock(&self, id: impl Into<String>, target: impl Into<String>) -> Lock {
        let files = self
            .layout
            .files
            .iter()
            .map(|file| FileEntry {
                path: file.path.clone(),
                size: file.size,
                sha256: String::new(),
            })
            .collect();
        Lock {
            id: id.into(),
            repo: String::new(),
            repo_type: String::new(),
            commit: String::new(),
            revision_requested: String::new(),
            downloaded_at: crate::archive::now_iso(),
            source_url: String::new(),
            source_revision_url: String::new(),
            target: target.into(),
            total_bytes: self.total_bytes,
            files,
            selection: None,
            repo_meta: None,
            piece_size: Some(self.piece_size),
            pieces: Some(self.pieces.clone()),
            piece_protocol: Some(PROTOCOL_V1.to_string()),
            info_dict: Some(hex::encode(&self.info_dict)),
        }
    }
}

#[derive(Deserialize)]
struct RawInfo<'a> {
    name: &'a str,
    #[serde(rename = "piece length")]
    piece_length: i64,
    #[serde(borrow)]
    pieces: &'a [u8],
    #[serde(default)]
    length: Option<i64>,
    #[serde(default)]
    files: Option<Vec<RawFile<'a>>>,
}

#[derive(Deserialize)]
struct RawFile<'a> {
    length: i64,
    #[serde(borrow)]
    path: Vec<&'a str>,
}

pub fn parse_info_dict(metadata: &[u8], info_hash: [u8; 20]) -> Result<ProvisionalItem> {
    if metadata.is_empty() {
        bail!("v1 info dictionary is empty");
    }
    if metadata.len() > MAX_METADATA_SIZE {
        bail!(
            "v1 info dictionary is {} bytes, above the {MAX_METADATA_SIZE}-byte cap",
            metadata.len()
        );
    }
    crate::discovery::bencode::guard_bencode(metadata)?;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut deserializer =
            BencodeDeserializer::new_from_buf(metadata).with_max_depth(MAX_BENCODE_DEPTH);
        let raw = RawInfo::deserialize(&mut deserializer)
            .map_err(|error| anyhow!("cannot parse the v1 info dictionary: {error}"))?;
        let remaining = deserializer.into_remaining();
        Ok::<_, anyhow::Error>((raw, remaining))
    }));
    let (raw, remaining) = match parsed {
        Ok(result) => result?,
        Err(_) => bail!("bencode parser rejected malformed input"),
    };
    if !remaining.is_empty() {
        bail!("v1 info dictionary has {} trailing bytes", remaining.len());
    }

    let name = normalize_path(raw.name).context("v1 info dictionary name is unsafe")?;
    let piece_size = u32::try_from(raw.piece_length)
        .ok()
        .filter(|size| *size > 0)
        .ok_or_else(|| anyhow!("v1 info dictionary piece length is invalid"))?;

    let (files, total_bytes, single_file) = match (raw.length, raw.files) {
        (Some(_), Some(_)) => bail!("v1 info dictionary has both length and files"),
        (None, None) => bail!("v1 info dictionary has neither length nor files"),
        (Some(length), None) => {
            let size = non_negative_u64(length, "length")?;
            let file = CanonicalFile {
                path: name.clone(),
                size,
            };
            (vec![file], size, true)
        }
        (None, Some(raw_files)) => {
            if raw_files.is_empty() {
                bail!("v1 info dictionary files list is empty");
            }
            let mut files = Vec::with_capacity(raw_files.len());
            let mut total = 0u64;
            for raw_file in raw_files {
                let size = non_negative_u64(raw_file.length, "file length")?;
                if raw_file.path.is_empty() {
                    bail!("v1 info dictionary file path is empty");
                }
                let joined = raw_file.path.join("/");
                let path =
                    normalize_path(&joined).context("v1 info dictionary file path is unsafe")?;
                total = total
                    .checked_add(size)
                    .ok_or_else(|| anyhow!("v1 info dictionary item size overflows"))?;
                files.push(CanonicalFile { path, size });
            }
            (files, total, false)
        }
    };

    if total_bytes == 0 {
        bail!("v1 info dictionary item has zero bytes");
    }

    validate_paths(&files)?;

    let expected_pieces = piece_count(total_bytes, piece_size);
    let expected_bytes = expected_pieces
        .checked_mul(ROOT_BYTES as u64)
        .ok_or_else(|| anyhow!("v1 info dictionary piece count overflows"))?;
    if raw.pieces.len() as u64 != expected_bytes {
        bail!(
            "v1 info dictionary has {} piece bytes, expected {expected_bytes}",
            raw.pieces.len()
        );
    }
    let pieces = raw.pieces.chunks(ROOT_BYTES).map(hex::encode).collect();

    Ok(ProvisionalItem {
        info_hash,
        name,
        piece_size,
        pieces,
        layout: CanonicalLayout { files, total_bytes },
        total_bytes,
        single_file,
        info_dict: metadata.to_vec(),
    })
}

fn non_negative_u64(value: i64, field: &str) -> Result<u64> {
    u64::try_from(value).map_err(|_| anyhow!("v1 info dictionary {field} is negative"))
}

fn validate_paths(files: &[CanonicalFile]) -> Result<()> {
    let mut exact = HashSet::with_capacity(files.len());
    let mut folded: HashMap<String, &str> = HashMap::with_capacity(files.len());
    for file in files {
        if !exact.insert(file.path.clone()) {
            bail!("v1 info dictionary has duplicate path: {}", file.path);
        }
        let lower = file.path.to_lowercase();
        if let Some(previous) = folded.get(&lower) {
            bail!(
                "v1 info dictionary has a case-insensitive path collision: {} and {}",
                previous,
                file.path
            );
        }
        folded.insert(lower, &file.path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha1::{Digest, Sha1};

    #[derive(serde::Serialize)]
    struct TestInfo {
        name: String,
        #[serde(rename = "piece length")]
        piece_length: u32,
        #[serde(serialize_with = "serialize_binary")]
        pieces: Vec<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        length: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        files: Option<Vec<TestFile>>,
    }

    #[derive(serde::Serialize)]
    struct TestFile {
        length: u64,
        path: Vec<String>,
    }

    fn serialize_binary<S>(value: &[u8], serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_bytes(value)
    }

    fn roots(stream: &[u8], piece_size: u32) -> Vec<u8> {
        stream
            .chunks(piece_size as usize)
            .flat_map(|chunk| Sha1::digest(chunk).to_vec())
            .collect()
    }

    fn single(name: &str, data: &[u8], piece_size: u32) -> Vec<u8> {
        serde_bencode::to_bytes(&TestInfo {
            name: name.to_string(),
            piece_length: piece_size,
            pieces: roots(data, piece_size),
            length: Some(data.len() as u64),
            files: None,
        })
        .unwrap()
    }

    fn multi(name: &str, files: &[(&str, &[u8])], piece_size: u32) -> Vec<u8> {
        let mut stream = Vec::new();
        for (_, data) in files {
            stream.extend_from_slice(data);
        }
        serde_bencode::to_bytes(&TestInfo {
            name: name.to_string(),
            piece_length: piece_size,
            pieces: roots(&stream, piece_size),
            length: None,
            files: Some(
                files
                    .iter()
                    .map(|(path, data)| TestFile {
                        length: data.len() as u64,
                        path: path.split('/').map(str::to_string).collect(),
                    })
                    .collect(),
            ),
        })
        .unwrap()
    }

    fn hash(bytes: &[u8]) -> [u8; 20] {
        Sha1::digest(bytes).into()
    }

    fn parse_single(name: &str, data: &[u8], piece_size: u32) -> Result<ProvisionalItem> {
        let bytes = single(name, data, piece_size);
        parse_info_dict(&bytes, hash(&bytes))
    }

    fn parse_multi(
        name: &str,
        files: &[(&str, &[u8])],
        piece_size: u32,
    ) -> Result<ProvisionalItem> {
        let bytes = multi(name, files, piece_size);
        parse_info_dict(&bytes, hash(&bytes))
    }

    #[test]
    fn parses_single_file_metadata_with_known_roots_and_layout() {
        let item = parse_single("file.bin", b"abcdef", 4).unwrap();
        assert_eq!(item.info_hash, hash(&single("file.bin", b"abcdef", 4)));
        assert_eq!(item.name, "file.bin");
        assert_eq!(item.piece_size, 4);
        assert_eq!(item.total_bytes, 6);
        assert!(item.single_file);
        assert_eq!(
            item.pieces,
            vec![
                "81fe8bfe87576c3ecb22426f8e57847382917acf".to_string(),
                "f822051471957b7bbebb8ab088fe9bd6d14f4261".to_string(),
            ]
        );
        assert_eq!(
            item.layout.files,
            vec![CanonicalFile {
                path: "file.bin".to_string(),
                size: 6,
            }]
        );
        assert_eq!(
            item.metainfo(),
            Metainfo {
                piece_size: 4,
                pieces: item.pieces.clone(),
                protocol: PROTOCOL_V1.to_string(),
            }
        );
    }

    #[test]
    fn parses_multi_file_metadata_preserving_metadata_order() {
        let item = parse_multi("bundle", &[("z/b.txt", b"ab"), ("a.txt", b"cde")], 3).unwrap();
        assert_eq!(item.name, "bundle");
        assert!(!item.single_file);
        assert_eq!(item.total_bytes, 5);
        assert_eq!(item.piece_size, 3);
        assert_eq!(
            item.layout.files,
            vec![
                CanonicalFile {
                    path: "z/b.txt".to_string(),
                    size: 2,
                },
                CanonicalFile {
                    path: "a.txt".to_string(),
                    size: 3,
                },
            ]
        );
        assert_eq!(
            item.pieces,
            vec![
                "a9993e364706816aba3e25717850c26c9cd0d89d".to_string(),
                "600ccd1b71569232d01d110bc63e906beab04d8c".to_string(),
            ]
        );
    }

    #[test]
    fn normalizes_single_file_name_and_ignores_multi_file_name_for_layout() {
        let single_item = parse_single("dir\\file.bin", b"abc", 4).unwrap();
        assert_eq!(single_item.name, "dir/file.bin");
        assert_eq!(single_item.layout.files[0].path, "dir/file.bin");

        let multi_item = parse_multi("./bundle", &[("a.txt", b"abc")], 4).unwrap();
        assert_eq!(multi_item.name, "bundle");
        assert_eq!(multi_item.layout.files[0].path, "a.txt");
    }

    #[test]
    fn rejects_unsafe_names_and_paths() {
        for name in ["", ".", "/etc/passwd", "C:\\x", "..\\x", "a/../b"] {
            assert!(
                parse_single(name, b"abc", 4).is_err(),
                "name {name:?} should be rejected"
            );
        }
        for path in ["/abs", "C:/abs", "../x", "a/../b", "a//b/.."] {
            assert!(
                parse_multi("bundle", &[(path, b"abc")], 4).is_err(),
                "path {path:?} should be rejected"
            );
        }
        assert!(parse_multi("bundle", &[("", b"abc")], 4).is_err());
    }

    #[test]
    fn rejects_duplicate_and_case_colliding_paths() {
        assert!(parse_multi("bundle", &[("a.txt", b"ab"), ("a.txt", b"cd")], 4).is_err());
        assert!(parse_multi("bundle", &[("Readme.md", b"ab"), ("README.md", b"cd")], 4).is_err());
    }

    #[test]
    fn rejects_size_piece_count_and_root_length_mismatches() {
        assert!(parse_single("f", b"", 4).is_err());

        let mut wrong_piece_count = single("f", b"abcdef", 4);
        let mut value: serde_bencode::value::Value =
            serde_bencode::from_bytes(&wrong_piece_count).unwrap();
        if let serde_bencode::value::Value::Dict(ref mut entries) = value {
            entries.insert(
                b"pieces".to_vec(),
                serde_bencode::value::Value::Bytes(vec![0u8; 20]),
            );
        }
        wrong_piece_count = serde_bencode::to_bytes(&value).unwrap();
        assert!(parse_info_dict(&wrong_piece_count, [0u8; 20]).is_err());

        let mut short_root = single("f", b"abcdef", 4);
        let mut value: serde_bencode::value::Value =
            serde_bencode::from_bytes(&short_root).unwrap();
        if let serde_bencode::value::Value::Dict(ref mut entries) = value {
            entries.insert(
                b"pieces".to_vec(),
                serde_bencode::value::Value::Bytes(vec![0u8; 39]),
            );
        }
        short_root = serde_bencode::to_bytes(&value).unwrap();
        assert!(parse_info_dict(&short_root, [0u8; 20]).is_err());

        let negative = b"d4:name1:f6:lengthi-1e12:piece lengthi4e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
        assert!(parse_info_dict(negative, [0u8; 20]).is_err());
    }

    #[test]
    fn rejects_malformed_trailing_and_over_deep_bencode() {
        assert!(parse_info_dict(b"", [0u8; 20]).is_err());
        assert!(parse_info_dict(b"i1e", [0u8; 20]).is_err());
        assert!(parse_info_dict(b"d4:name1:f", [0u8; 20]).is_err());

        let mut trailing = single("f", b"abc", 4);
        trailing.push(0);
        assert!(parse_info_dict(&trailing, [0u8; 20]).is_err());

        let mut nested = Vec::new();
        nested.extend_from_slice(b"d");
        nested.extend_from_slice(b"4:name1:f");
        nested.extend_from_slice(b"6:lengthi3e");
        nested.extend_from_slice(b"12:piece lengthi4e");
        nested.extend_from_slice(b"6:pieces20:");
        nested.extend_from_slice(&[0u8; 20]);
        nested.extend_from_slice(b"1:x");
        nested.extend(vec![b'l'; MAX_BENCODE_DEPTH + 8]);
        nested.extend(vec![b'e'; MAX_BENCODE_DEPTH + 8]);
        nested.push(b'e');
        assert!(parse_info_dict(&nested, [0u8; 20]).is_err());
    }

    #[test]
    fn oversized_bencode_numbers_are_rejected_without_panicking() {
        assert!(parse_info_dict(b"d8:m_gtcy;555555555555555555555pei", [0u8; 20]).is_err());
    }

    #[test]
    fn provisional_lock_carries_piece_fields_and_empty_hashes() {
        let item = parse_multi("bundle", &[("a.txt", b"abc")], 4).unwrap();
        let lock = item.provisional_lock("demo", "01_modelli/demo");
        assert_eq!(lock.id, "demo");
        assert_eq!(lock.target, "01_modelli/demo");
        assert_eq!(lock.total_bytes, 3);
        assert_eq!(lock.piece_size, Some(4));
        assert_eq!(lock.pieces, Some(item.pieces.clone()));
        assert_eq!(lock.piece_protocol.as_deref(), Some(PROTOCOL_V1));
        assert_eq!(lock.files.len(), 1);
        assert_eq!(lock.files[0].path, "a.txt");
        assert_eq!(lock.files[0].size, 3);
        assert!(lock.files[0].sha256.is_empty());
    }
}
