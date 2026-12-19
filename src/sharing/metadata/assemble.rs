use super::codec::{expected_piece_len, piece_count, MetadataMessage};
use anyhow::{bail, Result};
use sha1::{Digest, Sha1};

#[derive(Debug)]
pub struct MetadataAssembler {
    metadata_size: usize,
    piece_count: usize,
    pieces: Vec<Option<Vec<u8>>>,
    received: usize,
}

impl MetadataAssembler {
    pub fn new(metadata_size: usize) -> Result<Self> {
        let piece_count = piece_count(metadata_size)?;
        Ok(Self {
            metadata_size,
            piece_count,
            pieces: vec![None; piece_count],
            received: 0,
        })
    }

    pub fn metadata_size(&self) -> usize {
        self.metadata_size
    }

    pub fn piece_count(&self) -> usize {
        self.piece_count
    }

    pub fn received(&self) -> usize {
        self.received
    }

    pub fn is_complete(&self) -> bool {
        self.received == self.piece_count
    }

    pub fn missing_pieces(&self) -> Vec<u32> {
        self.pieces
            .iter()
            .enumerate()
            .filter_map(|(index, piece)| {
                piece
                    .is_none()
                    .then_some(u32::try_from(index).unwrap_or(u32::MAX))
            })
            .collect()
    }

    pub fn insert(&mut self, piece: u32, total_size: usize, payload: &[u8]) -> Result<()> {
        if total_size != self.metadata_size {
            bail!(
                "piece {piece} reports a metadata size of {total_size}, expected {}",
                self.metadata_size
            );
        }
        let index = piece as usize;
        if index >= self.piece_count {
            bail!(
                "metadata piece index {piece} is out of range for {} pieces",
                self.piece_count
            );
        }
        let expected = expected_piece_len(self.metadata_size, index)?;
        if payload.len() != expected {
            bail!(
                "piece {piece} carries {} bytes, expected {expected}",
                payload.len()
            );
        }
        if self.pieces[index].is_some() {
            bail!("metadata piece {piece} was already received");
        }
        self.pieces[index] = Some(payload.to_vec());
        self.received += 1;
        Ok(())
    }

    pub fn insert_message(&mut self, message: &MetadataMessage) -> Result<()> {
        match message {
            MetadataMessage::Data {
                piece,
                total_size,
                payload,
            } => self.insert(*piece, *total_size, payload),
            _ => bail!("only metadata data messages carry pieces"),
        }
    }

    pub fn finalize(self, info_hash: &[u8; 20]) -> Result<Vec<u8>> {
        if !self.is_complete() {
            bail!(
                "metadata assembly is incomplete: {}/{} pieces",
                self.received,
                self.piece_count
            );
        }
        let mut bytes = Vec::with_capacity(self.metadata_size);
        for (index, piece) in self.pieces.into_iter().enumerate() {
            let Some(piece) = piece else {
                bail!("metadata piece {index} is missing");
            };
            bytes.extend_from_slice(&piece);
        }
        if bytes.len() != self.metadata_size {
            bail!(
                "assembled metadata is {} bytes, expected {}",
                bytes.len(),
                self.metadata_size
            );
        }
        let digest = Sha1::digest(&bytes);
        if digest.as_slice() != info_hash {
            bail!("assembled metadata SHA-1 does not match the info hash");
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::metadata::codec::{
        decode_message, encode_data, encode_reject, encode_request, METADATA_PIECE_SIZE,
    };

    fn metadata(total: usize) -> Vec<u8> {
        (0..total).map(|index| (index % 251) as u8).collect()
    }

    fn info_hash(bytes: &[u8]) -> [u8; 20] {
        Sha1::digest(bytes).into()
    }

    fn feed(assembler: &mut MetadataAssembler, bytes: &[u8]) {
        let total = bytes.len();
        for (index, chunk) in bytes.chunks(METADATA_PIECE_SIZE).enumerate() {
            let encoded = encode_data(index as u32, total, chunk).unwrap();
            let message = decode_message(&encoded).unwrap();
            assembler.insert_message(&message).unwrap();
        }
    }

    #[test]
    fn single_piece_assembles_and_verifies() {
        let bytes = metadata(37);
        let mut assembler = MetadataAssembler::new(bytes.len()).unwrap();
        assert_eq!(assembler.piece_count(), 1);
        feed(&mut assembler, &bytes);
        assert!(assembler.is_complete());
        assert!(assembler.missing_pieces().is_empty());
        assert_eq!(assembler.finalize(&info_hash(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn exact_piece_size_assembles_and_verifies() {
        let bytes = metadata(METADATA_PIECE_SIZE);
        let mut assembler = MetadataAssembler::new(bytes.len()).unwrap();
        assert_eq!(assembler.piece_count(), 1);
        feed(&mut assembler, &bytes);
        assert_eq!(assembler.finalize(&info_hash(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn multi_piece_metadata_assembles_out_of_order() {
        let bytes = metadata(METADATA_PIECE_SIZE * 2 + 5);
        let mut assembler = MetadataAssembler::new(bytes.len()).unwrap();
        assert_eq!(assembler.piece_count(), 3);
        let chunks: Vec<&[u8]> = bytes.chunks(METADATA_PIECE_SIZE).collect();
        for index in [2usize, 0, 1] {
            let message =
                decode_message(&encode_data(index as u32, bytes.len(), chunks[index]).unwrap())
                    .unwrap();
            assembler.insert_message(&message).unwrap();
        }
        assert!(assembler.is_complete());
        assert_eq!(assembler.received(), 3);
        assert_eq!(assembler.finalize(&info_hash(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn finalize_before_completion_is_refused() {
        let bytes = metadata(METADATA_PIECE_SIZE + 10);
        let mut assembler = MetadataAssembler::new(bytes.len()).unwrap();
        let first = &bytes[..METADATA_PIECE_SIZE];
        assembler.insert(0, bytes.len(), first).unwrap();
        assert!(!assembler.is_complete());
        assert_eq!(assembler.missing_pieces(), vec![1]);
        assert!(assembler.finalize(&info_hash(&bytes)).is_err());
    }

    #[test]
    fn short_final_piece_is_refused() {
        let bytes = metadata(METADATA_PIECE_SIZE + 10);
        let total = bytes.len();
        let mut assembler = MetadataAssembler::new(total).unwrap();
        assembler
            .insert(0, total, &bytes[..METADATA_PIECE_SIZE])
            .unwrap();
        assert!(assembler
            .insert(1, total, &bytes[METADATA_PIECE_SIZE..total - 1])
            .is_err());
        assert!(assembler
            .insert(1, total, &bytes[METADATA_PIECE_SIZE..])
            .is_ok());
        assert!(assembler.finalize(&info_hash(&bytes)).is_ok());
    }

    #[test]
    fn duplicate_pieces_are_refused() {
        let bytes = metadata(METADATA_PIECE_SIZE + 4);
        let total = bytes.len();
        let mut assembler = MetadataAssembler::new(total).unwrap();
        assembler
            .insert(0, total, &bytes[..METADATA_PIECE_SIZE])
            .unwrap();
        assert!(assembler
            .insert(0, total, &bytes[..METADATA_PIECE_SIZE])
            .is_err());
    }

    #[test]
    fn inconsistent_and_out_of_range_pieces_are_refused() {
        let bytes = metadata(METADATA_PIECE_SIZE + 4);
        let total = bytes.len();
        let mut assembler = MetadataAssembler::new(total).unwrap();
        assert!(assembler
            .insert(0, total + 1, &bytes[..METADATA_PIECE_SIZE])
            .is_err());
        assert!(assembler.insert(5, total, &bytes[..1]).is_err());
        assert!(assembler.insert(0, total, &bytes[..1]).is_err());
    }

    #[test]
    fn hash_mismatch_is_refused() {
        let bytes = metadata(METADATA_PIECE_SIZE + 3);
        let mut assembler = MetadataAssembler::new(bytes.len()).unwrap();
        feed(&mut assembler, &bytes);
        assert!(assembler.finalize(&[0u8; 20]).is_err());
    }

    #[test]
    fn non_data_messages_are_not_pieces() {
        let mut assembler = MetadataAssembler::new(10).unwrap();
        let request = decode_message(&encode_request(0).unwrap()).unwrap();
        let reject = decode_message(&encode_reject(0).unwrap()).unwrap();
        assert!(assembler.insert_message(&request).is_err());
        assert!(assembler.insert_message(&reject).is_err());
    }

    #[test]
    fn oversized_metadata_is_refused() {
        use crate::sharing::metadata::codec::MAX_METADATA_SIZE;
        assert!(MetadataAssembler::new(MAX_METADATA_SIZE + 1).is_err());
        assert!(MetadataAssembler::new(0).is_err());
    }
}
