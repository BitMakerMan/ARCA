use super::{PieceError, Result};
use sha1::{Digest, Sha1};
use std::io;
use std::path::{Path, PathBuf};

const MAGIC: [u8; 8] = *b"ARCABITM";
const ROOT_BYTES: usize = 20;
const DIGEST_BYTES: usize = 20;
const HEADER_BYTES: usize = 30;
const MAX_BITMAP_BYTES: usize = 64 * 1024 * 1024;
const MAX_ITEM_ID_BYTES: usize = 4096;

pub const RESUME_VERSION: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceBitmap {
    piece_count: u64,
    bytes: Vec<u8>,
}

impl PieceBitmap {
    pub fn new(piece_count: u64) -> Result<Self> {
        let len_u64 = piece_count.div_ceil(8);
        let len = usize::try_from(len_u64).map_err(|_| PieceError::StorageLimit)?;
        if len > MAX_BITMAP_BYTES {
            return Err(PieceError::StorageLimit);
        }
        Ok(Self {
            piece_count,
            bytes: vec![0u8; len],
        })
    }

    pub fn from_raw(piece_count: u64, bytes: Vec<u8>) -> Result<Self> {
        let expected =
            usize::try_from(piece_count.div_ceil(8)).map_err(|_| PieceError::StorageLimit)?;
        if expected > MAX_BITMAP_BYTES {
            return Err(PieceError::StorageLimit);
        }
        if bytes.len() != expected {
            return Err(PieceError::BitmapShape {
                expected,
                actual: bytes.len(),
            });
        }
        Ok(Self { piece_count, bytes })
    }

    pub fn piece_count(&self) -> u64 {
        self.piece_count
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn get(&self, index: u64) -> bool {
        if index >= self.piece_count {
            return false;
        }
        let byte = (index / 8) as usize;
        let bit = (index % 8) as u8;
        self.bytes[byte] & (1 << bit) != 0
    }

    pub fn set(&mut self, index: u64) -> Result<()> {
        if index >= self.piece_count {
            return Err(PieceError::IndexOutOfRange(index));
        }
        let byte = (index / 8) as usize;
        let bit = (index % 8) as u8;
        self.bytes[byte] |= 1 << bit;
        Ok(())
    }

    pub fn clear(&mut self, index: u64) -> Result<()> {
        if index >= self.piece_count {
            return Err(PieceError::IndexOutOfRange(index));
        }
        let byte = (index / 8) as usize;
        let bit = (index % 8) as u8;
        self.bytes[byte] &= !(1 << bit);
        Ok(())
    }

    pub fn count(&self) -> u64 {
        self.bytes.iter().map(|byte| byte.count_ones() as u64).sum()
    }

    pub fn missing_count(&self) -> u64 {
        self.piece_count.saturating_sub(self.count())
    }

    pub fn is_complete(&self) -> bool {
        self.count() == self.piece_count
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeOutcome {
    Missing,
    Loaded,
    Recovered,
}

#[derive(Debug, Clone)]
pub struct ResumeBitmap {
    item_id: String,
    swarm_key: [u8; ROOT_BYTES],
    piece_size: u32,
    bitmap: PieceBitmap,
}

impl ResumeBitmap {
    pub fn new(
        item_id: impl Into<String>,
        swarm_key: [u8; ROOT_BYTES],
        piece_size: u32,
        piece_count: u64,
    ) -> Result<Self> {
        if piece_size == 0 {
            return Err(PieceError::InvalidPieceSize);
        }
        let item_id = item_id.into();
        validate_item_id(&item_id)?;
        Ok(Self {
            item_id,
            swarm_key,
            piece_size,
            bitmap: PieceBitmap::new(piece_count)?,
        })
    }

    pub fn with_bitmap(
        item_id: impl Into<String>,
        swarm_key: [u8; ROOT_BYTES],
        piece_size: u32,
        bitmap: PieceBitmap,
    ) -> Result<Self> {
        if piece_size == 0 {
            return Err(PieceError::InvalidPieceSize);
        }
        let item_id = item_id.into();
        validate_item_id(&item_id)?;
        Ok(Self {
            item_id,
            swarm_key,
            piece_size,
            bitmap,
        })
    }

    pub fn item_id(&self) -> &str {
        &self.item_id
    }

    pub fn swarm_key(&self) -> &[u8; ROOT_BYTES] {
        &self.swarm_key
    }

    pub fn piece_size(&self) -> u32 {
        self.piece_size
    }

    pub fn bitmap(&self) -> &PieceBitmap {
        &self.bitmap
    }

    pub fn bitmap_mut(&mut self) -> &mut PieceBitmap {
        &mut self.bitmap
    }

    pub fn is_present(&self, index: u64) -> bool {
        self.bitmap.get(index)
    }

    pub fn set_present(&mut self, index: u64) -> Result<()> {
        self.bitmap.set(index)
    }

    pub fn is_complete(&self) -> bool {
        self.bitmap.is_complete()
    }

    pub fn path(&self, state_dir: &Path) -> PathBuf {
        resume_path(state_dir, &self.item_id, &self.swarm_key)
    }

    pub fn save(&self, state_dir: &Path) -> Result<PathBuf> {
        let path = self.path(state_dir);
        let bytes = self.encode()?;
        crate::control::write_atomic(&path, &bytes)
            .map_err(|error| PieceError::Io(io::Error::other(error.to_string())))?;
        Ok(path)
    }

    pub fn load(
        state_dir: &Path,
        item_id: &str,
        swarm_key: &[u8; ROOT_BYTES],
    ) -> Result<Option<Self>> {
        validate_item_id(item_id)?;
        let path = resume_path(state_dir, item_id, swarm_key);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(PieceError::Io(error)),
        };
        let state = Self::decode(&bytes)?;
        if state.item_id != item_id || &state.swarm_key != swarm_key {
            return Err(PieceError::BitmapCorrupt(
                "resume state does not belong to this item and swarm".to_string(),
            ));
        }
        Ok(Some(state))
    }

    pub fn load_or_reset(
        state_dir: &Path,
        item_id: &str,
        swarm_key: &[u8; ROOT_BYTES],
        piece_size: u32,
        piece_count: u64,
    ) -> Result<(Self, ResumeOutcome)> {
        match Self::load(state_dir, item_id, swarm_key) {
            Ok(Some(state))
                if state.piece_size == piece_size && state.bitmap.piece_count() == piece_count =>
            {
                Ok((state, ResumeOutcome::Loaded))
            }
            Ok(Some(_)) => Ok((
                Self::new(item_id, *swarm_key, piece_size, piece_count)?,
                ResumeOutcome::Recovered,
            )),
            Ok(None) => Ok((
                Self::new(item_id, *swarm_key, piece_size, piece_count)?,
                ResumeOutcome::Missing,
            )),
            Err(PieceError::BitmapCorrupt(_))
            | Err(PieceError::BitmapVersion(_))
            | Err(PieceError::BitmapShape { .. }) => Ok((
                Self::new(item_id, *swarm_key, piece_size, piece_count)?,
                ResumeOutcome::Recovered,
            )),
            Err(error) => Err(error),
        }
    }

    fn encode(&self) -> Result<Vec<u8>> {
        let item_bytes = self.item_id.as_bytes();
        let item_len = u32::try_from(item_bytes.len()).map_err(|_| PieceError::InvalidItemId)?;
        let bitmap_len =
            u32::try_from(self.bitmap.bytes.len()).map_err(|_| PieceError::StorageLimit)?;
        let mut bytes = Vec::with_capacity(
            HEADER_BYTES + item_bytes.len() + ROOT_BYTES + self.bitmap.bytes.len() + DIGEST_BYTES,
        );
        bytes.extend_from_slice(&MAGIC);
        bytes.extend_from_slice(&RESUME_VERSION.to_le_bytes());
        bytes.extend_from_slice(&self.piece_size.to_le_bytes());
        bytes.extend_from_slice(&self.bitmap.piece_count.to_le_bytes());
        bytes.extend_from_slice(&item_len.to_le_bytes());
        bytes.extend_from_slice(&bitmap_len.to_le_bytes());
        bytes.extend_from_slice(item_bytes);
        bytes.extend_from_slice(&self.swarm_key);
        bytes.extend_from_slice(&self.bitmap.bytes);
        let digest = Sha1::digest(&bytes);
        bytes.extend_from_slice(&digest);
        Ok(bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_BYTES + DIGEST_BYTES {
            return Err(PieceError::BitmapCorrupt("file is truncated".to_string()));
        }
        if bytes[..MAGIC.len()] != MAGIC {
            return Err(PieceError::BitmapCorrupt("bad magic".to_string()));
        }
        let version = u16::from_le_bytes(read_array::<2>(bytes, 8)?);
        if version != RESUME_VERSION {
            return Err(PieceError::BitmapVersion(version));
        }
        let piece_size = u32::from_le_bytes(read_array::<4>(bytes, 10)?);
        if piece_size == 0 {
            return Err(PieceError::BitmapCorrupt("piece size is zero".to_string()));
        }
        let piece_count = u64::from_le_bytes(read_array::<8>(bytes, 14)?);
        let item_len = u32::from_le_bytes(read_array::<4>(bytes, 22)?) as usize;
        let bitmap_len = u32::from_le_bytes(read_array::<4>(bytes, 26)?) as usize;
        if item_len == 0 || item_len > MAX_ITEM_ID_BYTES {
            return Err(PieceError::BitmapCorrupt(
                "item id length is invalid".to_string(),
            ));
        }
        let body_len = HEADER_BYTES
            .checked_add(item_len)
            .and_then(|value| value.checked_add(ROOT_BYTES))
            .and_then(|value| value.checked_add(bitmap_len))
            .and_then(|value| value.checked_add(DIGEST_BYTES))
            .ok_or_else(|| PieceError::BitmapCorrupt("length overflows".to_string()))?;
        if body_len != bytes.len() {
            return Err(PieceError::BitmapCorrupt(
                "lengths do not match the file size".to_string(),
            ));
        }
        let digest_start = bytes.len() - DIGEST_BYTES;
        let expected = Sha1::digest(&bytes[..digest_start]);
        if expected[..] != bytes[digest_start..] {
            return Err(PieceError::BitmapCorrupt("checksum mismatch".to_string()));
        }
        let item_start = HEADER_BYTES;
        let key_start = item_start + item_len;
        let bitmap_start = key_start + ROOT_BYTES;
        let item_id = std::str::from_utf8(&bytes[item_start..key_start])
            .map_err(|_| PieceError::BitmapCorrupt("item id is not utf-8".to_string()))?
            .to_string();
        validate_item_id(&item_id)?;
        let mut swarm_key = [0u8; ROOT_BYTES];
        swarm_key.copy_from_slice(&bytes[key_start..bitmap_start]);
        let bitmap =
            PieceBitmap::from_raw(piece_count, bytes[bitmap_start..digest_start].to_vec())?;
        Ok(Self {
            item_id,
            swarm_key,
            piece_size,
            bitmap,
        })
    }
}

pub fn resume_path(state_dir: &Path, item_id: &str, swarm_key: &[u8; ROOT_BYTES]) -> PathBuf {
    let name = format!(
        "{}-{}.bitmap",
        hex::encode(item_id.as_bytes()),
        hex::encode(swarm_key)
    );
    state_dir.join("sharing").join("resume").join(name)
}

/// Partial-download marker for an item/swarm pair. Keeping it under the state
/// directory avoids collisions with a torrent file literally named
/// `.incomplete`.
pub fn incomplete_path(state_dir: &Path, item_id: &str, swarm_key: &[u8; ROOT_BYTES]) -> PathBuf {
    let name = format!(
        "{}-{}.incomplete",
        hex::encode(item_id.as_bytes()),
        hex::encode(swarm_key)
    );
    state_dir.join("sharing").join("resume").join(name)
}

fn validate_item_id(item_id: &str) -> Result<()> {
    if item_id.is_empty() || item_id.len() > MAX_ITEM_ID_BYTES {
        return Err(PieceError::InvalidItemId);
    }
    Ok(())
}

fn read_array<const N: usize>(bytes: &[u8], start: usize) -> Result<[u8; N]> {
    let end = start
        .checked_add(N)
        .ok_or_else(|| PieceError::BitmapCorrupt("offset overflows".to_string()))?;
    if end > bytes.len() {
        return Err(PieceError::BitmapCorrupt("file is truncated".to_string()));
    }
    let mut value = [0u8; N];
    value.copy_from_slice(&bytes[start..end]);
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arca-piece-bitmap-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_key(byte: u8) -> [u8; 20] {
        [byte; 20]
    }

    #[test]
    fn bitmap_tracks_bits_and_completion() {
        let mut bitmap = PieceBitmap::new(10).unwrap();
        assert_eq!(bitmap.piece_count(), 10);
        assert_eq!(bitmap.count(), 0);
        assert!(!bitmap.is_complete());
        bitmap.set(0).unwrap();
        bitmap.set(9).unwrap();
        assert!(bitmap.get(0));
        assert!(bitmap.get(9));
        assert!(!bitmap.get(5));
        assert!(!bitmap.get(10));
        assert_eq!(bitmap.count(), 2);
        assert_eq!(bitmap.missing_count(), 8);
        bitmap.clear(0).unwrap();
        assert!(!bitmap.get(0));
        for index in 0..10 {
            bitmap.set(index).unwrap();
        }
        assert!(bitmap.is_complete());
        assert_eq!(bitmap.missing_count(), 0);
        assert!(matches!(
            bitmap.set(10),
            Err(PieceError::IndexOutOfRange(10))
        ));
    }

    #[test]
    fn resume_bitmap_persists_and_restarts() {
        let state = temp_dir("restart");
        let key = make_key(7);
        let mut resume = ResumeBitmap::new("demo", key, 262_144, 12).unwrap();
        resume.set_present(0).unwrap();
        resume.set_present(5).unwrap();
        resume.set_present(11).unwrap();
        let path = resume.save(&state).unwrap();
        assert!(path.starts_with(state.join("sharing").join("resume")));
        assert!(path.exists());
        assert!(!path.with_extension("tmp").exists());

        let (loaded, outcome) =
            ResumeBitmap::load_or_reset(&state, "demo", &key, 262_144, 12).unwrap();
        assert_eq!(outcome, ResumeOutcome::Loaded);
        assert_eq!(loaded.bitmap(), resume.bitmap());
        assert_eq!(loaded.item_id(), "demo");
        assert_eq!(loaded.swarm_key(), &key);
        assert!(loaded.is_present(5));
        assert_eq!(loaded.bitmap().count(), 3);
    }

    #[test]
    fn missing_resume_state_returns_a_fresh_bitmap() {
        let state = temp_dir("missing");
        let (resume, outcome) =
            ResumeBitmap::load_or_reset(&state, "demo", &make_key(1), 262_144, 4).unwrap();
        assert_eq!(outcome, ResumeOutcome::Missing);
        assert_eq!(resume.bitmap().count(), 0);
        assert_eq!(resume.bitmap().piece_count(), 4);
    }

    #[test]
    fn corrupt_resume_state_is_recovered_fail_safe() {
        let state = temp_dir("corrupt");
        let key = make_key(2);
        let resume = ResumeBitmap::new("demo", key, 262_144, 8).unwrap();
        let path = resume.save(&state).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            ResumeBitmap::load(&state, "demo", &key),
            Err(PieceError::BitmapCorrupt(_))
        ));
        let (recovered, outcome) =
            ResumeBitmap::load_or_reset(&state, "demo", &key, 262_144, 8).unwrap();
        assert_eq!(outcome, ResumeOutcome::Recovered);
        assert_eq!(recovered.bitmap().count(), 0);

        let mut truncated = std::fs::read(&path).unwrap();
        truncated.truncate(HEADER_BYTES);
        std::fs::write(&path, &truncated).unwrap();
        assert!(matches!(
            ResumeBitmap::load(&state, "demo", &key),
            Err(PieceError::BitmapCorrupt(_))
        ));
    }

    #[test]
    fn unsupported_version_is_rejected() {
        let state = temp_dir("version");
        let key = make_key(3);
        let resume = ResumeBitmap::new("demo", key, 262_144, 2).unwrap();
        let path = resume.save(&state).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[8..10].copy_from_slice(&99u16.to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            ResumeBitmap::load(&state, "demo", &key),
            Err(PieceError::BitmapVersion(99))
        ));
    }

    #[test]
    fn shape_and_key_mismatch_do_not_reuse_state() {
        let state = temp_dir("shape");
        let key = make_key(4);
        let resume = ResumeBitmap::new("demo", key, 262_144, 2).unwrap();
        resume.save(&state).unwrap();
        let (recovered, outcome) =
            ResumeBitmap::load_or_reset(&state, "demo", &key, 262_144, 3).unwrap();
        assert_eq!(outcome, ResumeOutcome::Recovered);
        assert_eq!(recovered.bitmap().piece_count(), 3);

        let other = make_key(5);
        assert!(ResumeBitmap::load(&state, "demo", &other)
            .unwrap()
            .is_none());
    }

    #[test]
    fn tampered_item_identity_is_corrupt_and_invalid_ids_are_refused() {
        let state = temp_dir("identity");
        let key = make_key(6);
        let resume = ResumeBitmap::new("demo", key, 262_144, 2).unwrap();
        let path = resume.save(&state).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[HEADER_BYTES] = b'D';
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            ResumeBitmap::load(&state, "demo", &key),
            Err(PieceError::BitmapCorrupt(_))
        ));
        assert!(matches!(
            ResumeBitmap::new("", key, 262_144, 1),
            Err(PieceError::InvalidItemId)
        ));
    }

    #[test]
    fn invalid_raw_bitmap_length_is_rejected() {
        assert!(matches!(
            PieceBitmap::from_raw(10, vec![0u8; 1]),
            Err(PieceError::BitmapShape {
                expected: 2,
                actual: 1
            })
        ));
        assert!(PieceBitmap::from_raw(10, vec![0u8; 2]).is_ok());
    }
}
