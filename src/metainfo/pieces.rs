use super::canonical::{CanonicalFile, CanonicalLayout};
use super::{MetainfoError, Result};
use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const MIN_PIECE_SIZE: u32 = 256 * 1024;
pub const MAX_PIECE_SIZE: u32 = 32 * 1024 * 1024;
const TARGET_PIECES: u64 = 8192;
const READ_BUFFER: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PieceLayout {
    pub total_bytes: u64,
    pub piece_size: u32,
    pub piece_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceHashes {
    pub piece_size: u32,
    pub hashes: Vec<String>,
}

pub fn piece_size_for(total_bytes: u64) -> Result<u32> {
    if total_bytes == 0 {
        return Err(MetainfoError::EmptyItem);
    }
    let target = total_bytes / TARGET_PIECES;
    let clamped = target.clamp(MIN_PIECE_SIZE as u64, MAX_PIECE_SIZE as u64);
    let size = clamped.next_power_of_two();
    u32::try_from(size).map_err(|_| MetainfoError::SizeOverflow)
}

pub fn piece_count(total_bytes: u64, piece_size: u32) -> u64 {
    if total_bytes == 0 || piece_size == 0 {
        0
    } else {
        total_bytes.div_ceil(piece_size as u64)
    }
}

pub fn piece_layout(total_bytes: u64) -> Result<PieceLayout> {
    let piece_size = piece_size_for(total_bytes)?;
    Ok(PieceLayout {
        total_bytes,
        piece_size,
        piece_count: piece_count(total_bytes, piece_size),
    })
}

pub fn hash_item(root: &Path, layout: &CanonicalLayout) -> Result<PieceHashes> {
    let piece_size = piece_size_for(layout.total_bytes)?;
    let hashes = hash_files(root, &layout.files, piece_size)?;
    Ok(PieceHashes { piece_size, hashes })
}

pub fn hash_files(root: &Path, files: &[CanonicalFile], piece_size: u32) -> Result<Vec<String>> {
    if piece_size == 0 {
        return Err(MetainfoError::InvalidPieceSize);
    }
    let piece_size = piece_size as usize;
    let mut hasher = Sha1::new();
    let mut hashes = Vec::new();
    let mut filled = 0usize;
    let mut buffer = vec![0u8; READ_BUFFER];
    for file in files {
        let mut handle = File::open(root.join(&file.path))?;
        let mut actual = 0u64;
        loop {
            let read = handle.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            actual += read as u64;
            let mut chunk = &buffer[..read];
            while !chunk.is_empty() {
                let remaining = piece_size - filled;
                let take = remaining.min(chunk.len());
                hasher.update(&chunk[..take]);
                filled += take;
                chunk = &chunk[take..];
                if filled == piece_size {
                    hashes.push(render(&mut hasher));
                    filled = 0;
                }
            }
        }
        if actual != file.size {
            return Err(MetainfoError::SizeMismatch {
                path: file.path.clone(),
                declared: file.size,
                actual,
            });
        }
    }
    if filled > 0 {
        hashes.push(render(&mut hasher));
    }
    Ok(hashes)
}

fn render(hasher: &mut Sha1) -> String {
    format!("{:x}", hasher.finalize_reset())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::FileEntry;
    use std::path::{Path, PathBuf};

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-metainfo-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_file(root: &Path, path: &str, bytes: &[u8]) {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(target, bytes).unwrap();
    }

    fn entry(path: &str, size: u64) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size,
            sha256: String::new(),
        }
    }

    fn canonical(path: &str, size: u64) -> CanonicalFile {
        CanonicalFile {
            path: path.to_string(),
            size,
        }
    }

    #[test]
    fn piece_size_rejects_empty_item() {
        assert!(matches!(piece_size_for(0), Err(MetainfoError::EmptyItem)));
        assert!(matches!(piece_layout(0), Err(MetainfoError::EmptyItem)));
    }

    #[test]
    fn piece_size_follows_formula() {
        assert_eq!(piece_count(0, 262_144), 0);
        assert_eq!(piece_count(1, 0), 0);
        assert_eq!(piece_size_for(1).unwrap(), 262_144);
        assert_eq!(piece_layout(1).unwrap().piece_count, 1);
        assert_eq!(piece_size_for(1_048_576).unwrap(), 262_144);
        assert_eq!(piece_layout(1_048_576).unwrap().piece_count, 4);
        assert_eq!(piece_size_for(100_000_000_000).unwrap(), 16_777_216);
        assert_eq!(piece_layout(100_000_000_000).unwrap().piece_count, 5_961);
        assert_eq!(piece_size_for(1_000_000_000_000).unwrap(), 33_554_432);
        assert_eq!(piece_layout(1_000_000_000_000).unwrap().piece_count, 29_803);
    }

    #[test]
    fn piece_size_is_bounded_and_power_of_two() {
        for total in [1u64, 255, 256, 8192, 1_000, 1_000_000, 1 << 40] {
            let size = piece_size_for(total).unwrap();
            assert!((MIN_PIECE_SIZE..=MAX_PIECE_SIZE).contains(&size));
            assert!(size.is_power_of_two());
        }
    }

    #[test]
    fn single_piece_known_answer() {
        let root = temp_root("abc");
        write_file(&root, "file.txt", b"abc");
        let layout = super::super::canonical::canonical_layout(&[entry("file.txt", 3)]).unwrap();
        let hashes = hash_item(&root, &layout).unwrap();
        assert_eq!(hashes.piece_size, 262_144);
        assert_eq!(hashes.hashes, ["a9993e364706816aba3e25717850c26c9cd0d89d"]);
    }

    #[test]
    fn multi_piece_known_answers() {
        let root = temp_root("multipiece");
        write_file(&root, "f", b"abcdef");
        let hashes = hash_files(&root, &[canonical("f", 6)], 2).unwrap();
        assert_eq!(
            hashes,
            [
                "da23614e02469a0d7c7bd1bdab5c9c474b1904dc",
                "034778198a045c1ed80be271cdd029b76874f6fc",
                "f822051471957b7bbebb8ab088fe9bd6d14f4261",
            ]
        );
    }

    #[test]
    fn short_tail_piece_is_hashed_as_is() {
        let root = temp_root("tail");
        write_file(&root, "f", b"abcdef");
        let hashes = hash_files(&root, &[canonical("f", 6)], 4).unwrap();
        assert_eq!(
            hashes,
            [
                "81fe8bfe87576c3ecb22426f8e57847382917acf",
                "f822051471957b7bbebb8ab088fe9bd6d14f4261",
            ]
        );
    }

    #[test]
    fn pieces_span_file_boundaries() {
        let root = temp_root("span");
        write_file(&root, "a", b"ab");
        write_file(&root, "b", b"cde");
        let layout =
            super::super::canonical::canonical_layout(&[entry("a", 2), entry("b", 3)]).unwrap();
        let hashes = hash_files(&root, &layout.files, 3).unwrap();
        assert_eq!(
            hashes,
            [
                "a9993e364706816aba3e25717850c26c9cd0d89d",
                "600ccd1b71569232d01d110bc63e906beab04d8c",
            ]
        );
    }

    #[test]
    fn empty_files_add_no_bytes() {
        let root = temp_root("empty");
        write_file(&root, "data", b"abc");
        write_file(&root, "empty", b"");
        let layout =
            super::super::canonical::canonical_layout(&[entry("empty", 0), entry("data", 3)])
                .unwrap();
        let hashes = hash_files(&root, &layout.files, 2).unwrap();
        assert_eq!(
            hashes,
            [
                "da23614e02469a0d7c7bd1bdab5c9c474b1904dc",
                "84a516841ba77a5b4648de2cd0dfcb30ea46dbb4",
            ]
        );
    }

    #[test]
    fn empty_item_produces_no_pieces() {
        let root = temp_root("allempty");
        write_file(&root, "empty", b"");
        let layout = super::super::canonical::canonical_layout(&[entry("empty", 0)]).unwrap();
        assert!(matches!(
            hash_item(&root, &layout),
            Err(MetainfoError::EmptyItem)
        ));
    }

    #[test]
    fn declared_size_mismatch_is_an_error() {
        let root = temp_root("mismatch");
        write_file(&root, "f", b"abcd");
        let result = hash_files(&root, &[canonical("f", 3)], 2);
        assert!(matches!(
            result,
            Err(MetainfoError::SizeMismatch {
                declared: 3,
                actual: 4,
                ..
            })
        ));
    }

    #[test]
    fn hashing_is_deterministic() {
        let root = temp_root("deterministic");
        write_file(&root, "a", b"hello ");
        write_file(&root, "b", b"world");
        let layout =
            super::super::canonical::canonical_layout(&[entry("b", 5), entry("a", 6)]).unwrap();
        let first = hash_item(&root, &layout).unwrap();
        let second = hash_item(&root, &layout).unwrap();
        assert_eq!(first, second);
    }
}
