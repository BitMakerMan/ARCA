use super::mapping::resolve_file;
use super::{PieceBitmap, PieceError, PieceMap, Result};
use crate::sharing::transport::wire::MAX_BLOCK_SIZE;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const PARTIAL_MARKER: &str = ".incomplete";

#[derive(Debug, Clone)]
pub struct StoreConfig {
    pub block_size: u32,
    pub max_assembling_pieces: usize,
    /// Location of the partial-download marker. It lives in the state
    /// directory, keyed by item and swarm, so a file named `.incomplete`
    /// inside the torrent can never be mistaken for the marker.
    pub marker_path: Option<PathBuf>,
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            block_size: MAX_BLOCK_SIZE as u32,
            max_assembling_pieces: 4,
            marker_path: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreStats {
    pub pieces_verified: u64,
    pub pieces_rejected: u64,
    pub blocks_written: u64,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PieceOutcome {
    Verified,
    Incomplete { received: usize, total: usize },
    Mismatch { expected: String, actual: String },
}

#[derive(Debug)]
struct Assembly {
    data: Vec<u8>,
    received: Vec<bool>,
    received_blocks: usize,
}

impl Assembly {
    fn new(len: u32, block_count: u32) -> Self {
        Self {
            data: vec![0u8; len as usize],
            received: vec![false; block_count as usize],
            received_blocks: 0,
        }
    }
}

pub struct PieceStore {
    item_root: PathBuf,
    map: PieceMap,
    present: PieceBitmap,
    assembling: HashMap<u32, Assembly>,
    config: StoreConfig,
    stats: StoreStats,
}

impl PieceStore {
    pub fn new(
        item_root: PathBuf,
        map: PieceMap,
        present: PieceBitmap,
        config: StoreConfig,
    ) -> Result<Self> {
        if config.block_size == 0 {
            return Err(PieceError::InvalidBlockSize);
        }
        if config.max_assembling_pieces == 0 {
            return Err(PieceError::StorageLimit);
        }
        if present.piece_count() != map.piece_count() {
            return Err(PieceError::PieceCountMismatch {
                expected: map.piece_count(),
                actual: present.piece_count() as usize,
            });
        }
        // Empty files occupy no bytes and therefore never appear in a piece
        // span. Create them up front so completion hashing and seeding see the
        // full layout.
        for file in &map.layout().files {
            if file.size == 0 {
                let path = resolve_file(&item_root, &file.path)?;
                if path.exists() {
                    continue;
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                OpenOptions::new().create(true).append(true).open(&path)?;
            }
        }
        Ok(Self {
            item_root,
            map,
            present,
            assembling: HashMap::new(),
            config,
            stats: StoreStats::default(),
        })
    }

    pub fn map(&self) -> &PieceMap {
        &self.map
    }

    pub fn present(&self) -> &PieceBitmap {
        &self.present
    }

    pub fn is_present(&self, index: u32) -> bool {
        self.present.get(index as u64)
    }

    pub fn is_complete(&self) -> bool {
        self.present.is_complete()
    }

    pub fn stats(&self) -> StoreStats {
        self.stats
    }

    pub fn item_root(&self) -> &Path {
        &self.item_root
    }

    pub fn begin_piece(&mut self, index: u32) -> Result<()> {
        if self.present.get(index as u64) {
            return Err(PieceError::AlreadyPresent(index));
        }
        if self.assembling.contains_key(&index) {
            return Ok(());
        }
        if self.assembling.len() >= self.config.max_assembling_pieces {
            return Err(PieceError::StorageLimit);
        }
        let len = self.map.piece_len(index as u64)?;
        let blocks = self.map.block_count(index as u64, self.config.block_size)?;
        self.assembling.insert(index, Assembly::new(len, blocks));
        Ok(())
    }

    pub fn write_block(&mut self, index: u32, begin: u32, data: &[u8]) -> Result<()> {
        if self.present.get(index as u64) {
            return Err(PieceError::AlreadyPresent(index));
        }
        if self.config.block_size == 0 {
            return Err(PieceError::InvalidBlockSize);
        }
        if !begin.is_multiple_of(self.config.block_size) {
            return Err(PieceError::BlockAlignment(begin));
        }
        let block_index = begin / self.config.block_size;
        let expected = self
            .map
            .block_len(index as u64, block_index, self.config.block_size)?;
        if data.len() != expected as usize {
            return Err(PieceError::BlockLength {
                expected: expected as usize,
                actual: data.len(),
            });
        }
        if !self.assembling.contains_key(&index) {
            self.begin_piece(index)?;
        }
        let assembly = self
            .assembling
            .get_mut(&index)
            .ok_or(PieceError::NotAssembled(index))?;
        let start = begin as usize;
        let end = start + data.len();
        assembly.data[start..end].copy_from_slice(data);
        if !assembly.received[block_index as usize] {
            assembly.received[block_index as usize] = true;
            assembly.received_blocks += 1;
        }
        self.stats.blocks_written += 1;
        Ok(())
    }

    pub fn finish_piece(&mut self, index: u32) -> Result<PieceOutcome> {
        let assembly = match self.assembling.remove(&index) {
            Some(assembly) => assembly,
            None => return Err(PieceError::NotAssembled(index)),
        };
        let total = assembly.received.len();
        if assembly.received_blocks != total {
            let received = assembly.received_blocks;
            self.assembling.insert(index, assembly);
            return Ok(PieceOutcome::Incomplete { received, total });
        }
        let expected = match self.map.root(index as u64) {
            Some(root) => *root,
            None => return Err(PieceError::IndexOutOfRange(index as u64)),
        };
        let actual = Sha1::digest(&assembly.data);
        if actual[..] != expected[..] {
            self.stats.pieces_rejected += 1;
            return Ok(PieceOutcome::Mismatch {
                expected: hex::encode(expected),
                actual: hex::encode(actual),
            });
        }
        self.write_spans(index, &assembly.data)?;
        self.present.set(index as u64)?;
        self.stats.pieces_verified += 1;
        Ok(PieceOutcome::Verified)
    }

    pub fn discard_piece(&mut self, index: u32) {
        self.assembling.remove(&index);
    }

    pub fn read_piece(&self, index: u32) -> Result<Vec<u8>> {
        if !self.present.get(index as u64) {
            return Err(PieceError::NotPresent(index));
        }
        let len = self.map.piece_len(index as u64)?;
        let spans = self.map.spans(index as u64, 0, len)?;
        let mut buffer = vec![0u8; len as usize];
        let mut cursor = 0usize;
        for span in spans {
            let path = resolve_file(&self.item_root, &span.path)?;
            let mut file = File::open(&path)?;
            file.seek(SeekFrom::Start(span.file_offset))?;
            let end = cursor + span.length as usize;
            file.read_exact(&mut buffer[cursor..end])?;
            cursor = end;
        }
        Ok(buffer)
    }

    pub fn read_block(&self, index: u32, begin: u32, length: u32) -> Result<Vec<u8>> {
        if !self.present.get(index as u64) {
            return Err(PieceError::NotPresent(index));
        }
        if self.config.block_size == 0 {
            return Err(PieceError::InvalidBlockSize);
        }
        if !begin.is_multiple_of(self.config.block_size) {
            return Err(PieceError::BlockAlignment(begin));
        }
        let block_index = begin / self.config.block_size;
        let expected = self
            .map
            .block_len(index as u64, block_index, self.config.block_size)?;
        if expected != length {
            return Err(PieceError::BlockRange {
                piece: index,
                begin,
                length,
            });
        }
        let spans = self.map.spans(index as u64, begin, length)?;
        let mut buffer = vec![0u8; length as usize];
        let mut cursor = 0usize;
        for span in spans {
            let path = resolve_file(&self.item_root, &span.path)?;
            let mut file = File::open(&path)?;
            file.seek(SeekFrom::Start(span.file_offset))?;
            let end = cursor + span.length as usize;
            file.read_exact(&mut buffer[cursor..end])?;
            cursor = end;
        }
        Ok(buffer)
    }

    pub fn mark_incomplete(&self) -> Result<()> {
        let path = self
            .config
            .marker_path
            .clone()
            .unwrap_or_else(|| self.item_root.join(PARTIAL_MARKER));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, [])?;
        Ok(())
    }

    pub fn clear_incomplete(&self) -> Result<()> {
        let path = self
            .config
            .marker_path
            .clone()
            .unwrap_or_else(|| self.item_root.join(PARTIAL_MARKER));
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(PieceError::Io(error)),
        }
    }

    pub fn has_incomplete(&self) -> bool {
        self.config
            .marker_path
            .clone()
            .unwrap_or_else(|| self.item_root.join(PARTIAL_MARKER))
            .is_file()
    }

    fn write_spans(&mut self, index: u32, data: &[u8]) -> Result<()> {
        self.mark_incomplete()?;
        let len = self.map.piece_len(index as u64)?;
        let spans = self.map.spans(index as u64, 0, len)?;
        let mut cursor = 0usize;
        for span in spans {
            let path = resolve_file(&self.item_root, &span.path)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)?;
            file.seek(SeekFrom::Start(span.file_offset))?;
            let end = cursor + span.length as usize;
            file.write_all(&data[cursor..end])?;
            file.flush()?;
            cursor = end;
        }
        self.stats.bytes_written += data.len() as u64;
        Ok(())
    }
}

pub fn is_partial_marker_name(name: &str) -> bool {
    name.ends_with(".arca-part") || name.ends_with(".incomplete")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metainfo::{piece_count, CanonicalFile, CanonicalLayout, Metainfo, PROTOCOL_V1};
    use std::path::PathBuf;

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("arca-piece-store-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn layout(files: &[(&str, u64)]) -> CanonicalLayout {
        let files: Vec<CanonicalFile> = files
            .iter()
            .map(|(path, size)| CanonicalFile {
                path: (*path).to_string(),
                size: *size,
            })
            .collect();
        CanonicalLayout {
            total_bytes: files.iter().map(|file| file.size).sum(),
            files,
        }
    }

    fn roots(files: &[(&str, &[u8])], piece_size: u32) -> Metainfo {
        let mut stream = Vec::new();
        for (_, data) in files {
            stream.extend_from_slice(data);
        }
        let pieces = stream
            .chunks(piece_size as usize)
            .map(|chunk| format!("{:x}", Sha1::digest(chunk)))
            .collect();
        Metainfo {
            piece_size,
            pieces,
            protocol: PROTOCOL_V1.to_string(),
        }
    }

    fn make_store(
        root: &Path,
        target: &str,
        files: &[(&str, &[u8])],
        piece_size: u32,
        block_size: u32,
    ) -> PieceStore {
        let layout = layout(
            &files
                .iter()
                .map(|(path, data)| (*path, data.len() as u64))
                .collect::<Vec<_>>(),
        );
        let meta = roots(files, piece_size);
        assert_eq!(
            meta.pieces.len() as u64,
            piece_count(layout.total_bytes, piece_size)
        );
        let map = PieceMap::new(layout.clone(), &meta).unwrap();
        let item_root = super::super::mapping::resolve_item_root(root, target).unwrap();
        let present = PieceBitmap::new(map.piece_count()).unwrap();
        PieceStore::new(
            item_root,
            map,
            present,
            StoreConfig {
                block_size,
                max_assembling_pieces: 4,
                marker_path: None,
            },
        )
        .unwrap()
    }

    fn make_store_with_marker(
        root: &Path,
        target: &str,
        files: &[(&str, &[u8])],
        piece_size: u32,
        block_size: u32,
        marker_path: Option<PathBuf>,
    ) -> PieceStore {
        let layout = layout(
            &files
                .iter()
                .map(|(path, data)| (*path, data.len() as u64))
                .collect::<Vec<_>>(),
        );
        let meta = roots(files, piece_size);
        let map = PieceMap::new(layout.clone(), &meta).unwrap();
        let item_root = super::super::mapping::resolve_item_root(root, target).unwrap();
        let present = PieceBitmap::new(map.piece_count()).unwrap();
        PieceStore::new(
            item_root,
            map,
            present,
            StoreConfig {
                block_size,
                max_assembling_pieces: 4,
                marker_path,
            },
        )
        .unwrap()
    }

    #[test]
    fn zero_length_files_are_created_without_pieces() {
        let root = temp_root("empty-files");
        let layout = layout(&[("empty.bin", 0), ("f", 3)]);
        let meta = roots(&[("f", b"abc")], 4);
        let map = PieceMap::new(layout, &meta).unwrap();
        let item_root = super::super::mapping::resolve_item_root(&root, "01_modelli/demo").unwrap();
        let present = PieceBitmap::new(map.piece_count()).unwrap();
        let store = PieceStore::new(
            item_root.clone(),
            map,
            present,
            StoreConfig {
                block_size: 4,
                max_assembling_pieces: 4,
                marker_path: Some(root.join("state/incomplete")),
            },
        )
        .unwrap();

        let empty = item_root.join("empty.bin");
        assert!(empty.is_file());
        assert_eq!(fs::metadata(&empty).unwrap().len(), 0);
        assert!(!store.has_incomplete());
    }

    #[test]
    fn marker_in_state_dir_never_collides_with_torrent_files() {
        let root = temp_root("marker-collision");
        let state = root.join("state/incomplete.marker");
        let mut store = make_store_with_marker(
            &root,
            "01_modelli/demo",
            &[(".incomplete", b"abc")],
            4,
            4,
            Some(state.clone()),
        );
        store.write_block(0, 0, b"abc").unwrap();
        assert_eq!(store.finish_piece(0).unwrap(), PieceOutcome::Verified);
        assert_eq!(
            fs::read(store.item_root().join(".incomplete")).unwrap(),
            b"abc".to_vec()
        );
        assert!(state.is_file());
        store.clear_incomplete().unwrap();
        assert!(!state.exists());
        assert_eq!(
            fs::read(store.item_root().join(".incomplete")).unwrap(),
            b"abc".to_vec()
        );
    }

    #[test]
    fn multi_block_pieces_verify_and_write_across_files() {
        let root = temp_root("multi-block");
        let mut store = make_store(
            &root,
            "01_modelli/demo",
            &[("a", b"abc"), ("b", b"def")],
            4,
            2,
        );
        assert_eq!(store.present().piece_count(), 2);
        assert!(!store.has_incomplete());
        store.write_block(0, 0, b"ab").unwrap();
        let outcome = store.finish_piece(0).unwrap();
        assert_eq!(
            outcome,
            PieceOutcome::Incomplete {
                received: 1,
                total: 2
            }
        );
        store.write_block(0, 2, b"cd").unwrap();
        assert_eq!(store.finish_piece(0).unwrap(), PieceOutcome::Verified);
        assert!(store.is_present(0));
        assert!(store.has_incomplete());
        assert_eq!(
            fs::read(store.item_root().join("a")).unwrap(),
            b"abc".to_vec()
        );
        assert_eq!(fs::read(store.item_root().join("b")).unwrap(), b"d");

        store.write_block(1, 0, b"ef").unwrap();
        assert_eq!(store.finish_piece(1).unwrap(), PieceOutcome::Verified);
        assert!(store.is_complete());
        assert_eq!(
            fs::read(store.item_root().join("b")).unwrap(),
            b"def".to_vec()
        );
        assert!(!root.join("00_meta/locks/demo.json").exists());
        assert_eq!(store.stats().pieces_verified, 2);
        assert_eq!(store.stats().blocks_written, 3);
        assert_eq!(store.stats().bytes_written, 6);
        store.clear_incomplete().unwrap();
        assert!(!store.has_incomplete());
    }

    #[test]
    fn short_tail_piece_is_assembled_and_verified() {
        let root = temp_root("tail");
        let mut store = make_store(&root, "01_modelli/demo", &[("f", b"abcdef")], 4, 4);
        store.write_block(0, 0, b"abcd").unwrap();
        assert_eq!(store.finish_piece(0).unwrap(), PieceOutcome::Verified);
        store.write_block(1, 0, b"ef").unwrap();
        assert_eq!(store.finish_piece(1).unwrap(), PieceOutcome::Verified);
        assert_eq!(
            fs::read(store.item_root().join("f")).unwrap(),
            b"abcdef".to_vec()
        );
    }

    #[test]
    fn hash_mismatch_discards_and_writes_nothing() {
        let root = temp_root("mismatch");
        let layout = layout(&[("f", 6)]);
        let mut meta = roots(&[("f", b"abcdef")], 4);
        meta.pieces[0] = "00".repeat(20);
        let map = PieceMap::new(layout, &meta).unwrap();
        let item_root = super::super::mapping::resolve_item_root(&root, "01_modelli/demo").unwrap();
        let present = PieceBitmap::new(map.piece_count()).unwrap();
        let mut store = PieceStore::new(
            item_root,
            map,
            present,
            StoreConfig {
                block_size: 4,
                max_assembling_pieces: 4,
                marker_path: None,
            },
        )
        .unwrap();
        store.write_block(0, 0, b"abcd").unwrap();
        let outcome = store.finish_piece(0).unwrap();
        assert!(matches!(outcome, PieceOutcome::Mismatch { .. }));
        assert!(!store.is_present(0));
        assert!(!store.has_incomplete());
        assert!(!store.item_root().join("f").exists());
        assert_eq!(store.stats().pieces_rejected, 1);
        assert_eq!(store.stats().pieces_verified, 0);
        assert!(matches!(
            store.finish_piece(0),
            Err(PieceError::NotAssembled(0))
        ));
    }

    #[test]
    fn reads_are_only_allowed_for_verified_pieces() {
        let root = temp_root("reads");
        let mut store = make_store(&root, "01_modelli/demo", &[("f", b"abcdef")], 4, 2);
        assert!(matches!(
            store.read_piece(0),
            Err(PieceError::NotPresent(0))
        ));
        assert!(matches!(
            store.read_block(0, 0, 2),
            Err(PieceError::NotPresent(0))
        ));
        store.write_block(0, 0, b"ab").unwrap();
        store.write_block(0, 2, b"cd").unwrap();
        store.finish_piece(0).unwrap();
        assert_eq!(store.read_piece(0).unwrap(), b"abcd");
        assert_eq!(store.read_block(0, 2, 2).unwrap(), b"cd");
    }

    #[test]
    fn block_bounds_and_alignment_are_enforced() {
        let root = temp_root("bounds");
        let mut store = make_store(&root, "01_modelli/demo", &[("f", b"abcdef")], 4, 2);
        assert!(matches!(
            store.write_block(0, 1, b"xx"),
            Err(PieceError::BlockAlignment(1))
        ));
        assert!(matches!(
            store.write_block(0, 0, b"x"),
            Err(PieceError::BlockLength {
                expected: 2,
                actual: 1
            })
        ));
        assert!(matches!(
            store.write_block(0, 4, b"xx"),
            Err(PieceError::BlockRange { .. })
        ));
        assert!(matches!(
            store.write_block(2, 0, b"xx"),
            Err(PieceError::IndexOutOfRange(2))
        ));
        store.write_block(0, 0, b"ab").unwrap();
        store.write_block(0, 2, b"cd").unwrap();
        store.finish_piece(0).unwrap();
        assert!(matches!(
            store.write_block(0, 0, b"ab"),
            Err(PieceError::AlreadyPresent(0))
        ));
    }

    #[test]
    fn assembling_piece_cap_is_bounded() {
        let root = temp_root("cap");
        let layout = layout(&[("f", 8)]);
        let meta = roots(&[("f", b"abcdefgh")], 4);
        let map = PieceMap::new(layout, &meta).unwrap();
        let item_root = super::super::mapping::resolve_item_root(&root, "01_modelli/demo").unwrap();
        let present = PieceBitmap::new(map.piece_count()).unwrap();
        let mut store = PieceStore::new(
            item_root,
            map,
            present,
            StoreConfig {
                block_size: 2,
                max_assembling_pieces: 1,
                marker_path: None,
            },
        )
        .unwrap();
        store.begin_piece(0).unwrap();
        assert!(matches!(
            store.begin_piece(1),
            Err(PieceError::StorageLimit)
        ));
        store.discard_piece(0);
        store.begin_piece(1).unwrap();
    }

    #[test]
    fn partial_marker_names_follow_the_archive_conventions() {
        assert!(is_partial_marker_name("model.gguf.arca-part"));
        assert!(is_partial_marker_name("dir/file.incomplete"));
        assert!(!is_partial_marker_name("model.gguf"));
    }
}
