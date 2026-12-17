use anyhow::{bail, Result};
use bencode::{bencode_serialize_to_writer, BencodeDeserializer};
use serde::Deserialize;

pub const METADATA_PIECE_SIZE: usize = 16 * 1024;
pub const MAX_METADATA_SIZE: usize = 16 * 1024 * 1024;
pub const MAX_PIECES: usize = 1024;
pub const MAX_BENCODE_DEPTH: usize = 32;

pub const MSG_TYPE_REQUEST: i64 = 0;
pub const MSG_TYPE_DATA: i64 = 1;
pub const MSG_TYPE_REJECT: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetadataMessage {
    Request {
        piece: u32,
    },
    Data {
        piece: u32,
        total_size: usize,
        payload: Vec<u8>,
    },
    Reject {
        piece: u32,
    },
}

impl MetadataMessage {
    pub fn encode(&self) -> Result<Vec<u8>> {
        match self {
            Self::Request { piece } => encode_request(*piece),
            Self::Data {
                piece,
                total_size,
                payload,
            } => encode_data(*piece, *total_size, payload),
            Self::Reject { piece } => encode_reject(*piece),
        }
    }
}

#[derive(Debug, serde::Serialize, Deserialize)]
struct Header {
    msg_type: i64,
    piece: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    total_size: Option<i64>,
}

pub fn piece_count(metadata_size: usize) -> Result<usize> {
    if metadata_size == 0 {
        bail!("metadata size is zero");
    }
    if metadata_size > MAX_METADATA_SIZE {
        bail!("metadata size {metadata_size} exceeds the {MAX_METADATA_SIZE}-byte cap");
    }
    let count = metadata_size.div_ceil(METADATA_PIECE_SIZE);
    if count > MAX_PIECES {
        bail!("metadata piece count {count} exceeds the {MAX_PIECES}-piece cap");
    }
    Ok(count)
}

pub fn expected_piece_len(metadata_size: usize, piece: usize) -> Result<usize> {
    let count = piece_count(metadata_size)?;
    if piece >= count {
        bail!("metadata piece index {piece} is out of range for {count} pieces");
    }
    if piece + 1 == count {
        Ok(metadata_size - piece * METADATA_PIECE_SIZE)
    } else {
        Ok(METADATA_PIECE_SIZE)
    }
}

pub fn encode_request(piece: u32) -> Result<Vec<u8>> {
    validate_piece(piece)?;
    encode_header(&Header {
        msg_type: MSG_TYPE_REQUEST,
        piece: i64::from(piece),
        total_size: None,
    })
}

pub fn encode_reject(piece: u32) -> Result<Vec<u8>> {
    validate_piece(piece)?;
    encode_header(&Header {
        msg_type: MSG_TYPE_REJECT,
        piece: i64::from(piece),
        total_size: None,
    })
}

pub fn encode_data(piece: u32, total_size: usize, payload: &[u8]) -> Result<Vec<u8>> {
    let expected = expected_piece_len(total_size, piece as usize)?;
    if payload.len() != expected {
        bail!(
            "data payload for piece {piece} is {} bytes, expected {expected}",
            payload.len()
        );
    }
    let mut encoded = encode_header(&Header {
        msg_type: MSG_TYPE_DATA,
        piece: i64::from(piece),
        total_size: Some(
            i64::try_from(total_size)
                .map_err(|_| anyhow::anyhow!("metadata size does not fit in an integer"))?,
        ),
    })?;
    encoded.extend_from_slice(payload);
    Ok(encoded)
}

pub fn decode_message(payload: &[u8]) -> Result<MetadataMessage> {
    let (header, rest) = decode_header(payload)?;
    match header.msg_type {
        MSG_TYPE_REQUEST => {
            ensure_no_trailing(rest)?;
            Ok(MetadataMessage::Request {
                piece: piece_index(header.piece)?,
            })
        }
        MSG_TYPE_REJECT => {
            ensure_no_trailing(rest)?;
            Ok(MetadataMessage::Reject {
                piece: piece_index(header.piece)?,
            })
        }
        MSG_TYPE_DATA => {
            let total_size = header
                .total_size
                .ok_or_else(|| anyhow::anyhow!("data message is missing total_size"))?;
            let total_size = usize::try_from(total_size)
                .map_err(|_| anyhow::anyhow!("data message total_size is negative"))?;
            let piece = piece_index(header.piece)?;
            let expected = expected_piece_len(total_size, piece as usize)?;
            if rest.len() != expected {
                bail!(
                    "data message for piece {piece} carries {} payload bytes, expected {expected}",
                    rest.len()
                );
            }
            Ok(MetadataMessage::Data {
                piece,
                total_size,
                payload: rest.to_vec(),
            })
        }
        other => bail!("unknown ut_metadata message type {other}"),
    }
}

fn encode_header(header: &Header) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    bencode_serialize_to_writer(header, &mut buf)
        .map_err(|error| anyhow::anyhow!("cannot encode ut_metadata header: {error}"))?;
    Ok(buf)
}

fn decode_header(payload: &[u8]) -> Result<(Header, &[u8])> {
    crate::discovery::bencode::guard_bencode(payload)?;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut deserializer =
            BencodeDeserializer::new_from_buf(payload).with_max_depth(MAX_BENCODE_DEPTH);
        let header = Header::deserialize(&mut deserializer)
            .map_err(|error| anyhow::anyhow!("cannot decode ut_metadata header: {error:?}"))?;
        Ok::<_, anyhow::Error>((header, deserializer.into_remaining()))
    }));
    match parsed {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!("bencode parser rejected malformed input")),
    }
}

fn validate_piece(piece: u32) -> Result<()> {
    if piece as usize >= MAX_PIECES {
        bail!("metadata piece index {piece} exceeds the {MAX_PIECES}-piece cap");
    }
    Ok(())
}

fn piece_index(value: i64) -> Result<u32> {
    let piece =
        u32::try_from(value).map_err(|_| anyhow::anyhow!("ut_metadata piece index is invalid"))?;
    validate_piece(piece)?;
    Ok(piece)
}

fn ensure_no_trailing(rest: &[u8]) -> Result<()> {
    if !rest.is_empty() {
        bail!(
            "ut_metadata request/reject message has {} trailing bytes",
            rest.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload_of(len: usize, byte: u8) -> Vec<u8> {
        vec![byte; len]
    }

    #[test]
    fn request_round_trips_and_rejects_trailing_bytes() {
        let encoded = encode_request(7).unwrap();
        assert_eq!(
            decode_message(&encoded).unwrap(),
            MetadataMessage::Request { piece: 7 }
        );

        let mut trailing = encoded.clone();
        trailing.extend_from_slice(b"junk");
        assert!(decode_message(&trailing).is_err());
    }

    #[test]
    fn reject_round_trips_and_rejects_trailing_bytes() {
        let encoded = encode_reject(3).unwrap();
        assert_eq!(
            decode_message(&encoded).unwrap(),
            MetadataMessage::Reject { piece: 3 }
        );

        let mut trailing = encoded.clone();
        trailing.push(0);
        assert!(decode_message(&trailing).is_err());
    }

    #[test]
    fn data_round_trips_with_trailing_raw_bytes() {
        let payload = payload_of(METADATA_PIECE_SIZE, 0xab);
        let encoded = encode_data(0, METADATA_PIECE_SIZE, &payload).unwrap();
        let decoded = decode_message(&encoded).unwrap();
        assert_eq!(
            decoded,
            MetadataMessage::Data {
                piece: 0,
                total_size: METADATA_PIECE_SIZE,
                payload: payload.clone(),
            }
        );
        assert!(encoded.ends_with(&payload));
    }

    #[test]
    fn single_short_piece_is_valid() {
        let payload = payload_of(37, 0x01);
        let encoded = encode_data(0, 37, &payload).unwrap();
        let decoded = decode_message(&encoded).unwrap();
        assert_eq!(
            decoded,
            MetadataMessage::Data {
                piece: 0,
                total_size: 37,
                payload,
            }
        );
    }

    #[test]
    fn sixteen_kib_boundaries_follow_the_piece_layout() {
        let exact = payload_of(METADATA_PIECE_SIZE, 0x10);
        let encoded = encode_data(0, METADATA_PIECE_SIZE, &exact).unwrap();
        assert!(matches!(
            decode_message(&encoded).unwrap(),
            MetadataMessage::Data { total_size, .. } if total_size == METADATA_PIECE_SIZE
        ));

        let total = METADATA_PIECE_SIZE + 1;
        let first = payload_of(METADATA_PIECE_SIZE, 0x20);
        let tail = payload_of(1, 0x21);
        assert_eq!(piece_count(total).unwrap(), 2);
        assert_eq!(expected_piece_len(total, 0).unwrap(), METADATA_PIECE_SIZE);
        assert_eq!(expected_piece_len(total, 1).unwrap(), 1);
        assert!(decode_message(&encode_data(0, total, &first).unwrap()).is_ok());
        assert!(decode_message(&encode_data(1, total, &tail).unwrap()).is_ok());

        assert!(encode_data(0, total, &tail).is_err());
        assert!(encode_data(1, total, &first).is_err());
    }

    #[test]
    fn piece_count_and_size_caps_are_enforced() {
        assert_eq!(piece_count(MAX_METADATA_SIZE).unwrap(), MAX_PIECES);
        assert!(piece_count(MAX_METADATA_SIZE + 1).is_err());
        assert!(piece_count(0).is_err());
        assert!(piece_count(MAX_PIECES * METADATA_PIECE_SIZE + 1).is_err());

        let mut oversized = encode_header(&Header {
            msg_type: MSG_TYPE_DATA,
            piece: 0,
            total_size: Some((MAX_METADATA_SIZE + 1) as i64),
        })
        .unwrap();
        oversized.extend_from_slice(&payload_of(METADATA_PIECE_SIZE, 0));
        assert!(decode_message(&oversized).is_err());

        assert!(encode_data(MAX_PIECES as u32, METADATA_PIECE_SIZE, &[]).is_err());
    }

    #[test]
    fn malformed_bencode_is_rejected() {
        assert!(decode_message(b"").is_err());
        assert!(decode_message(b"i1e").is_err());
        assert!(decode_message(b"d8:msg_typei0ee").is_err());
        assert!(decode_message(b"d8:msg_typei9e5:piecei0ee").is_err());
        assert!(decode_message(b"d8:msg_typei0e5:piecei-1ee").is_err());
        assert!(decode_message(b"d8:msg_typei1e5:piecei0ee").is_err());
        assert!(decode_message(b"d8:msg_typei1e5:piecei0e10:total_sizei100ee").is_err());
    }

    #[test]
    fn oversized_bencode_numbers_are_rejected_without_panicking() {
        assert!(decode_message(b"d8:m_gtcy;555555555555555555555pei").is_err());
    }

    #[test]
    fn over_deep_bencode_is_rejected() {
        let mut nested = Vec::new();
        nested.extend_from_slice(b"d");
        nested.extend_from_slice(b"8:msg_type");
        nested.extend_from_slice(b"i0e");
        nested.extend_from_slice(b"5:piece");
        nested.extend_from_slice(b"i0e");
        nested.extend_from_slice(b"1:x");
        nested.extend(vec![b'l'; MAX_BENCODE_DEPTH + 8]);
        nested.extend(vec![b'e'; MAX_BENCODE_DEPTH + 8]);
        nested.push(b'e');
        assert!(decode_message(&nested).is_err());
    }

    #[test]
    fn inconsistent_total_size_and_short_payloads_are_rejected() {
        let mut wrong_size = encode_header(&Header {
            msg_type: MSG_TYPE_DATA,
            piece: 0,
            total_size: Some(METADATA_PIECE_SIZE as i64),
        })
        .unwrap();
        wrong_size.extend_from_slice(&payload_of(10, 0));
        assert!(decode_message(&wrong_size).is_err());

        let mut extra =
            encode_data(0, METADATA_PIECE_SIZE, &payload_of(METADATA_PIECE_SIZE, 0)).unwrap();
        extra.push(0);
        assert!(decode_message(&extra).is_err());

        let total = METADATA_PIECE_SIZE + 1;
        assert_eq!(piece_count(total).unwrap(), 2);
        assert!(encode_data(2, total, &payload_of(1, 0)).is_err());
    }
}
