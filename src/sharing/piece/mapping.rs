use super::{PieceError, Result};
use crate::metainfo::{piece_count, CanonicalLayout, Metainfo, PROTOCOL_V1};
use std::path::{Path, PathBuf};

const ROOT_BYTES: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSpan {
    pub path: String,
    pub file_offset: u64,
    pub length: u32,
}

#[derive(Debug, Clone)]
pub struct PieceMap {
    layout: CanonicalLayout,
    file_starts: Vec<u64>,
    piece_size: u32,
    piece_count: u64,
    total_bytes: u64,
    roots: Vec<[u8; ROOT_BYTES]>,
}

impl PieceMap {
    pub fn new(layout: CanonicalLayout, metainfo: &Metainfo) -> Result<Self> {
        if metainfo.piece_size == 0 {
            return Err(PieceError::InvalidPieceSize);
        }
        if metainfo.protocol != PROTOCOL_V1 {
            return Err(PieceError::UnsupportedProtocol(metainfo.protocol.clone()));
        }
        let total_bytes = layout.total_bytes;
        let piece_count = piece_count(total_bytes, metainfo.piece_size);
        if piece_count > u32::MAX as u64 {
            return Err(PieceError::TooManyPieces(piece_count));
        }
        if metainfo.pieces.len() as u64 != piece_count {
            return Err(PieceError::PieceCountMismatch {
                expected: piece_count,
                actual: metainfo.pieces.len(),
            });
        }
        let mut roots = Vec::with_capacity(metainfo.pieces.len());
        for root in &metainfo.pieces {
            let decoded = hex::decode(root).map_err(|_| PieceError::InvalidRoot(root.clone()))?;
            if decoded.len() != ROOT_BYTES {
                return Err(PieceError::InvalidRoot(root.clone()));
            }
            let mut bytes = [0u8; ROOT_BYTES];
            bytes.copy_from_slice(&decoded);
            roots.push(bytes);
        }
        let mut file_starts = Vec::with_capacity(layout.files.len());
        let mut offset = 0u64;
        for file in &layout.files {
            file_starts.push(offset);
            offset = offset
                .checked_add(file.size)
                .ok_or(PieceError::IndexOutOfRange(offset))?;
        }
        Ok(Self {
            layout,
            file_starts,
            piece_size: metainfo.piece_size,
            piece_count,
            total_bytes,
            roots,
        })
    }

    pub fn layout(&self) -> &CanonicalLayout {
        &self.layout
    }

    pub fn piece_size(&self) -> u32 {
        self.piece_size
    }

    pub fn piece_count(&self) -> u64 {
        self.piece_count
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    pub fn roots(&self) -> &[[u8; ROOT_BYTES]] {
        &self.roots
    }

    pub fn root(&self, index: u64) -> Option<&[u8; ROOT_BYTES]> {
        self.roots.get(index as usize)
    }

    pub fn piece_offset(&self, index: u64) -> Result<u64> {
        if index >= self.piece_count {
            return Err(PieceError::IndexOutOfRange(index));
        }
        index
            .checked_mul(self.piece_size as u64)
            .ok_or(PieceError::IndexOutOfRange(index))
    }

    pub fn piece_len(&self, index: u64) -> Result<u32> {
        let start = self.piece_offset(index)?;
        let remaining = self.total_bytes - start;
        Ok(remaining.min(self.piece_size as u64) as u32)
    }

    pub fn block_count(&self, index: u64, block_size: u32) -> Result<u32> {
        if block_size == 0 {
            return Err(PieceError::InvalidBlockSize);
        }
        let len = self.piece_len(index)?;
        Ok(len.div_ceil(block_size))
    }

    pub fn block_len(&self, index: u64, block_index: u32, block_size: u32) -> Result<u32> {
        if block_size == 0 {
            return Err(PieceError::InvalidBlockSize);
        }
        let len = self.piece_len(index)?;
        let begin = block_index
            .checked_mul(block_size)
            .ok_or(PieceError::IndexOutOfRange(index))?;
        if begin >= len {
            return Err(PieceError::BlockRange {
                piece: index as u32,
                begin,
                length: 0,
            });
        }
        Ok((len - begin).min(block_size))
    }

    pub fn spans(&self, index: u64, begin: u32, length: u32) -> Result<Vec<FileSpan>> {
        let piece_len = self.piece_len(index)?;
        let end = begin.checked_add(length).ok_or(PieceError::BlockRange {
            piece: index as u32,
            begin,
            length,
        })?;
        if end > piece_len {
            return Err(PieceError::BlockRange {
                piece: index as u32,
                begin,
                length,
            });
        }
        if length == 0 {
            return Ok(Vec::new());
        }
        let mut absolute = self.piece_offset(index)? + begin as u64;
        let mut remaining = length as u64;
        let mut spans = Vec::new();
        while remaining > 0 {
            let file_index = self.file_index_at(absolute)?;
            let file = &self.layout.files[file_index];
            let within = absolute - self.file_starts[file_index];
            let available = file.size - within;
            let take = available.min(remaining);
            spans.push(FileSpan {
                path: file.path.clone(),
                file_offset: within,
                length: take as u32,
            });
            absolute += take;
            remaining -= take;
        }
        Ok(spans)
    }

    fn file_index_at(&self, absolute: u64) -> Result<usize> {
        if absolute >= self.total_bytes {
            return Err(PieceError::IndexOutOfRange(absolute));
        }
        let mut index = self.file_starts.partition_point(|start| *start <= absolute);
        if index == 0 {
            return Err(PieceError::IndexOutOfRange(absolute));
        }
        index -= 1;
        while index < self.layout.files.len() {
            let file = &self.layout.files[index];
            if file.size > 0 && self.file_starts[index] + file.size > absolute {
                return Ok(index);
            }
            index += 1;
        }
        Err(PieceError::IndexOutOfRange(absolute))
    }
}

pub fn resolve_item_root(root: &Path, target: &str) -> Result<PathBuf> {
    crate::engine::safe_join(root, target).map_err(|_| PieceError::UnsafePath(target.to_string()))
}

pub fn resolve_file(item_root: &Path, relative: &str) -> Result<PathBuf> {
    crate::engine::safe_join(item_root, relative)
        .map_err(|_| PieceError::UnsafePath(relative.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metainfo::{CanonicalFile, Metainfo};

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

    fn metainfo(piece_size: u32, pieces: usize) -> Metainfo {
        Metainfo {
            piece_size,
            pieces: (0..pieces).map(|_| "00".repeat(20)).collect(),
            protocol: PROTOCOL_V1.to_string(),
        }
    }

    fn map(files: &[(&str, u64)], piece_size: u32) -> PieceMap {
        let layout = layout(files);
        let pieces = piece_count(layout.total_bytes, piece_size) as usize;
        PieceMap::new(layout, &metainfo(piece_size, pieces)).unwrap()
    }

    #[test]
    fn spans_pieces_across_file_boundaries() {
        let map = map(&[("a", 2), ("b", 3)], 3);
        assert_eq!(map.piece_count(), 2);
        assert_eq!(
            map.spans(0, 0, 3).unwrap(),
            vec![
                FileSpan {
                    path: "a".to_string(),
                    file_offset: 0,
                    length: 2,
                },
                FileSpan {
                    path: "b".to_string(),
                    file_offset: 0,
                    length: 1,
                },
            ]
        );
        assert_eq!(
            map.spans(1, 0, 2).unwrap(),
            vec![FileSpan {
                path: "b".to_string(),
                file_offset: 1,
                length: 2,
            }]
        );
        assert_eq!(
            map.spans(0, 1, 2).unwrap(),
            vec![
                FileSpan {
                    path: "a".to_string(),
                    file_offset: 1,
                    length: 1,
                },
                FileSpan {
                    path: "b".to_string(),
                    file_offset: 0,
                    length: 1,
                },
            ]
        );
    }

    #[test]
    fn block_geometry_handles_multi_block_and_short_tail() {
        let map = map(&[("all", 9)], 4);
        assert_eq!(map.piece_count(), 3);
        assert_eq!(map.piece_len(0).unwrap(), 4);
        assert_eq!(map.piece_len(2).unwrap(), 1);
        assert_eq!(map.block_count(0, 2).unwrap(), 2);
        assert_eq!(map.block_len(0, 0, 2).unwrap(), 2);
        assert_eq!(map.block_len(0, 1, 2).unwrap(), 2);
        assert_eq!(map.block_count(2, 2).unwrap(), 1);
        assert_eq!(map.block_len(2, 0, 2).unwrap(), 1);
        assert_eq!(map.block_count(1, 3).unwrap(), 2);
        assert_eq!(map.block_len(1, 1, 3).unwrap(), 1);
    }

    #[test]
    fn short_tail_piece_spans_are_exact() {
        let map = map(&[("f", 6)], 4);
        assert_eq!(map.piece_len(1).unwrap(), 2);
        assert_eq!(
            map.spans(1, 0, 2).unwrap(),
            vec![FileSpan {
                path: "f".to_string(),
                file_offset: 4,
                length: 2,
            }]
        );
    }

    #[test]
    fn zero_length_files_are_skipped_when_mapping() {
        let map = map(&[("a", 0), ("b", 2), ("c", 0), ("d", 2)], 3);
        assert_eq!(
            map.spans(0, 0, 3).unwrap(),
            vec![
                FileSpan {
                    path: "b".to_string(),
                    file_offset: 0,
                    length: 2,
                },
                FileSpan {
                    path: "d".to_string(),
                    file_offset: 0,
                    length: 1,
                },
            ]
        );
    }

    #[test]
    fn out_of_range_blocks_and_pieces_are_rejected() {
        let map = map(&[("f", 5)], 3);
        assert!(matches!(
            map.piece_len(2),
            Err(PieceError::IndexOutOfRange(2))
        ));
        assert!(matches!(
            map.spans(0, 2, 2),
            Err(PieceError::BlockRange { .. })
        ));
        assert!(matches!(
            map.spans(1, 0, 3),
            Err(PieceError::BlockRange { .. })
        ));
        assert!(matches!(
            map.block_count(0, 0),
            Err(PieceError::InvalidBlockSize)
        ));
        assert!(matches!(
            map.block_len(0, 2, 3),
            Err(PieceError::BlockRange { .. })
        ));
    }

    #[test]
    fn root_count_and_shape_are_validated() {
        let layout = layout(&[("f", 3)]);
        let wrong_count = metainfo(262_144, 2);
        assert!(matches!(
            PieceMap::new(layout.clone(), &wrong_count),
            Err(PieceError::PieceCountMismatch { .. })
        ));

        let mut bad_root = metainfo(262_144, 1);
        bad_root.pieces[0] = "zz".to_string();
        assert!(matches!(
            PieceMap::new(layout.clone(), &bad_root),
            Err(PieceError::InvalidRoot(_))
        ));

        let zero = metainfo(0, 0);
        assert!(matches!(
            PieceMap::new(layout, &zero),
            Err(PieceError::InvalidPieceSize)
        ));
    }

    #[test]
    fn unsupported_protocol_is_rejected() {
        let layout = layout(&[("f", 3)]);
        let mut meta = metainfo(262_144, 1);
        meta.protocol = "v2".to_string();
        assert!(matches!(
            PieceMap::new(layout, &meta),
            Err(PieceError::UnsupportedProtocol(_))
        ));
    }

    #[test]
    fn safe_target_and_file_paths_are_enforced() {
        let root = Path::new("/tmp/arca-piece-map");
        assert!(resolve_item_root(root, "01_modelli/demo").is_ok());
        assert!(resolve_item_root(root, "../escape").is_err());
        assert!(resolve_item_root(root, "C:/escape").is_err());
        assert!(resolve_item_root(root, r"..\escape").is_err());
        assert!(resolve_file(root, "a/b.bin").is_ok());
        assert!(resolve_file(root, "a/../../b").is_err());
        assert!(resolve_file(root, r"a\..\..\b").is_err());
    }
}
