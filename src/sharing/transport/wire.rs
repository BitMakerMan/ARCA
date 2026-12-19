use crate::discovery::pex;
use anyhow::{bail, Context, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub use crate::discovery::pex::Handshake;

pub const HANDSHAKE_LEN: usize = pex::HANDSHAKE_LEN;
pub const MAX_MESSAGE_SIZE: usize = pex::MAX_MESSAGE_SIZE;
pub const MAX_BLOCK_SIZE: usize = 16 * 1024;
pub const MAX_BITFIELD_BYTES: usize = pex::MAX_MESSAGE_SIZE - 1;
pub const KEEP_ALIVE: [u8; 4] = [0, 0, 0, 0];

const CHOKE: u8 = 0;
const UNCHOKE: u8 = 1;
const INTERESTED: u8 = 2;
const NOT_INTERESTED: u8 = 3;
const HAVE: u8 = 4;
const BITFIELD: u8 = 5;
const REQUEST: u8 = 6;
const PIECE: u8 = 7;
const CANCEL: u8 = 8;
const EXTENDED: u8 = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    KeepAlive,
    Choke,
    Unchoke,
    Interested,
    NotInterested,
    Have {
        piece: u32,
    },
    Bitfield {
        bits: Vec<u8>,
    },
    Request {
        index: u32,
        begin: u32,
        length: u32,
    },
    Piece {
        index: u32,
        begin: u32,
        block: Vec<u8>,
    },
    Cancel {
        index: u32,
        begin: u32,
        length: u32,
    },
    Extended {
        extended_id: u8,
        payload: Vec<u8>,
    },
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::KeepAlive => KEEP_ALIVE.to_vec(),
            Self::Choke => pex::encode_message(CHOKE, &[]),
            Self::Unchoke => pex::encode_message(UNCHOKE, &[]),
            Self::Interested => pex::encode_message(INTERESTED, &[]),
            Self::NotInterested => pex::encode_message(NOT_INTERESTED, &[]),
            Self::Have { piece } => pex::encode_message(HAVE, &piece.to_be_bytes()),
            Self::Bitfield { bits } => pex::encode_message(BITFIELD, bits),
            Self::Request {
                index,
                begin,
                length,
            } => pex::encode_message(REQUEST, &block_header(*index, *begin, *length)),
            Self::Piece {
                index,
                begin,
                block,
            } => {
                let mut payload = Vec::with_capacity(8 + block.len());
                payload.extend_from_slice(&index.to_be_bytes());
                payload.extend_from_slice(&begin.to_be_bytes());
                payload.extend_from_slice(block);
                pex::encode_message(PIECE, &payload)
            }
            Self::Cancel {
                index,
                begin,
                length,
            } => pex::encode_message(CANCEL, &block_header(*index, *begin, *length)),
            Self::Extended {
                extended_id,
                payload,
            } => pex::encode_extended_message(*extended_id, payload),
        }
    }

    pub fn decode(id: u8, payload: &[u8]) -> Result<Self> {
        match id {
            CHOKE => expect_empty(payload).map(|_| Self::Choke),
            UNCHOKE => expect_empty(payload).map(|_| Self::Unchoke),
            INTERESTED => expect_empty(payload).map(|_| Self::Interested),
            NOT_INTERESTED => expect_empty(payload).map(|_| Self::NotInterested),
            HAVE => {
                if payload.len() != 4 {
                    bail!("have message must carry a 4-byte piece index");
                }
                Ok(Self::Have {
                    piece: u32::from_be_bytes(payload.try_into().unwrap_or_default()),
                })
            }
            BITFIELD => {
                if payload.is_empty() {
                    bail!("bitfield message is empty");
                }
                if payload.len() > MAX_BITFIELD_BYTES {
                    bail!("bitfield message exceeds the size limit");
                }
                Ok(Self::Bitfield {
                    bits: payload.to_vec(),
                })
            }
            REQUEST => {
                let (index, begin, length) = parse_block_header(payload)?;
                if length == 0 {
                    bail!("request message has a zero block length");
                }
                if length as usize > MAX_BLOCK_SIZE {
                    bail!("request message exceeds the block size limit");
                }
                Ok(Self::Request {
                    index,
                    begin,
                    length,
                })
            }
            PIECE => {
                if payload.len() < 8 {
                    bail!("piece message is shorter than its block header");
                }
                let index = u32::from_be_bytes(payload[..4].try_into().unwrap_or_default());
                let begin = u32::from_be_bytes(payload[4..8].try_into().unwrap_or_default());
                let block = &payload[8..];
                if block.is_empty() {
                    bail!("piece message has an empty block");
                }
                if block.len() > MAX_BLOCK_SIZE {
                    bail!("piece message exceeds the block size limit");
                }
                Ok(Self::Piece {
                    index,
                    begin,
                    block: block.to_vec(),
                })
            }
            CANCEL => {
                let (index, begin, length) = parse_block_header(payload)?;
                if length == 0 {
                    bail!("cancel message has a zero block length");
                }
                if length as usize > MAX_BLOCK_SIZE {
                    bail!("cancel message exceeds the block size limit");
                }
                Ok(Self::Cancel {
                    index,
                    begin,
                    length,
                })
            }
            EXTENDED => {
                let message = pex::PeerMessage {
                    id,
                    payload: payload.to_vec(),
                };
                let extended = pex::decode_extended_message(&message)?;
                Ok(Self::Extended {
                    extended_id: extended.extended_id,
                    payload: extended.payload,
                })
            }
            other => bail!("unknown peer message id {other}"),
        }
    }

    pub fn decode_extension_handshake(&self) -> Result<pex::ExtensionHandshake> {
        match self {
            Self::Extended {
                extended_id: pex::EXTENSION_HANDSHAKE_ID,
                payload,
            } => pex::decode_extension_handshake(payload),
            _ => bail!("message is not an extension handshake"),
        }
    }

    pub fn decode_ut_pex(&self) -> Result<Vec<std::net::SocketAddr>> {
        match self {
            Self::Extended { payload, .. } => pex::decode_ut_pex(payload),
            _ => bail!("message is not an extended message"),
        }
    }
}

fn block_header(index: u32, begin: u32, length: u32) -> [u8; 12] {
    let mut header = [0u8; 12];
    header[..4].copy_from_slice(&index.to_be_bytes());
    header[4..8].copy_from_slice(&begin.to_be_bytes());
    header[8..].copy_from_slice(&length.to_be_bytes());
    header
}

fn parse_block_header(payload: &[u8]) -> Result<(u32, u32, u32)> {
    if payload.len() != 12 {
        bail!("block message must carry a 12-byte header");
    }
    let index = u32::from_be_bytes(payload[..4].try_into().unwrap_or_default());
    let begin = u32::from_be_bytes(payload[4..8].try_into().unwrap_or_default());
    let length = u32::from_be_bytes(payload[8..12].try_into().unwrap_or_default());
    Ok((index, begin, length))
}

fn expect_empty(payload: &[u8]) -> Result<()> {
    if payload.is_empty() {
        Ok(())
    } else {
        bail!("message of this type must not carry a payload")
    }
}

pub fn encode_handshake(info_hash: &[u8; 20], peer_id: &[u8; 20]) -> [u8; HANDSHAKE_LEN] {
    pex::encode_handshake(info_hash, peer_id)
}

pub fn parse_handshake(bytes: &[u8]) -> Result<Handshake> {
    pex::parse_handshake(bytes)
}

pub fn validate_handshake(bytes: &[u8], expected: &[u8; 20]) -> Result<Handshake> {
    let handshake = parse_handshake(bytes)?;
    if &handshake.info_hash != expected {
        bail!("peer handshake info hash does not match the requested swarm");
    }
    Ok(handshake)
}

pub async fn write_handshake<W>(
    writer: &mut W,
    info_hash: &[u8; 20],
    peer_id: &[u8; 20],
) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    writer
        .write_all(&encode_handshake(info_hash, peer_id))
        .await
        .context("cannot send the BitTorrent handshake")
}

pub async fn read_handshake<R>(reader: &mut R) -> Result<Handshake>
where
    R: AsyncRead + Unpin,
{
    let mut buf = [0u8; HANDSHAKE_LEN];
    reader
        .read_exact(&mut buf)
        .await
        .context("cannot read the BitTorrent handshake")?;
    parse_handshake(&buf)
}

pub async fn write_message<W>(writer: &mut W, message: &Message) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    writer
        .write_all(&message.encode())
        .await
        .context("cannot send the peer message")?;
    writer
        .flush()
        .await
        .context("cannot flush the peer message")
}

pub async fn read_message<R>(reader: &mut R, max_size: usize) -> Result<Message>
where
    R: AsyncRead + Unpin,
{
    let mut length = [0u8; 4];
    reader
        .read_exact(&mut length)
        .await
        .context("cannot read the peer message length")?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 {
        return Ok(Message::KeepAlive);
    }
    if length > MAX_MESSAGE_SIZE || length > max_size {
        bail!("peer message of {length} bytes exceeds the size limit");
    }
    let mut body = vec![0u8; length];
    reader
        .read_exact(&mut body)
        .await
        .context("cannot read the peer message body")?;
    Message::decode(body[0], &body[1..])
}

const READ_CHUNK: usize = 16 * 1024;

/// Reads one peer message while keeping partially received bytes in `buffer`.
///
/// Unlike [`read_message`], cancelling the returned future at any await point
/// does not lose data: bytes already read stay in the caller-owned buffer and
/// the next call resumes where the previous one stopped. `AsyncReadExt::read`
/// is cancellation safe, so it is used instead of `read_exact`.
pub async fn read_message_buffered<R>(
    reader: &mut R,
    buffer: &mut Vec<u8>,
    max_size: usize,
) -> Result<Message>
where
    R: AsyncRead + Unpin,
{
    loop {
        if let Some(message) = take_frame(buffer, max_size)? {
            return Ok(message);
        }
        let mut chunk = [0u8; READ_CHUNK];
        let read = reader
            .read(&mut chunk)
            .await
            .context("cannot read from the peer connection")?;
        if read == 0 {
            bail!("peer closed the connection");
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

fn take_frame(buffer: &mut Vec<u8>, max_size: usize) -> Result<Option<Message>> {
    if buffer.len() < 4 {
        return Ok(None);
    }
    let length = u32::from_be_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]) as usize;
    if length > MAX_MESSAGE_SIZE || length > max_size {
        bail!("peer message of {length} bytes exceeds the size limit");
    }
    if buffer.len() < 4 + length {
        return Ok(None);
    }
    buffer.drain(..4);
    if length == 0 {
        return Ok(Some(Message::KeepAlive));
    }
    let body: Vec<u8> = buffer.drain(..length).collect();
    Ok(Some(Message::decode(body[0], &body[1..])?))
}

pub fn decode_frame(bytes: &[u8]) -> Result<Message> {
    let message = pex::parse_message(bytes)?;
    Message::decode(message.id, &message.payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    fn hash(byte: u8) -> [u8; 20] {
        [byte; 20]
    }

    #[test]
    fn handshake_has_the_expected_wire_shape() {
        let encoded = encode_handshake(&hash(1), &hash(2));
        assert_eq!(encoded.len(), HANDSHAKE_LEN);
        assert_eq!(encoded[0], 19);
        assert_eq!(&encoded[1..20], b"BitTorrent protocol");
        assert_eq!(
            encoded[20 + pex::EXTENSION_RESERVED_INDEX] & pex::EXTENSION_BIT,
            pex::EXTENSION_BIT
        );
        assert_eq!(&encoded[28..48], &hash(1));
        assert_eq!(&encoded[48..68], &hash(2));
    }

    #[test]
    fn handshake_round_trips_and_rejects_bad_input() {
        let encoded = encode_handshake(&hash(1), &hash(2));
        let parsed = validate_handshake(&encoded, &hash(1)).unwrap();
        assert_eq!(parsed.info_hash, hash(1));
        assert_eq!(parsed.peer_id, hash(2));
        assert!(parsed.supports_extensions);
        assert!(validate_handshake(&encoded, &hash(3)).is_err());
        assert!(parse_handshake(&encoded[..67]).is_err());

        let mut wrong_length = encoded;
        wrong_length[0] = 18;
        assert!(parse_handshake(&wrong_length).is_err());
    }

    #[test]
    fn all_base_messages_round_trip() {
        let messages = vec![
            Message::KeepAlive,
            Message::Choke,
            Message::Unchoke,
            Message::Interested,
            Message::NotInterested,
            Message::Have { piece: 7 },
            Message::Bitfield {
                bits: vec![0xff, 0x00],
            },
            Message::Request {
                index: 1,
                begin: 16 * 1024,
                length: 16 * 1024,
            },
            Message::Piece {
                index: 2,
                begin: 0,
                block: vec![0xab; 64],
            },
            Message::Cancel {
                index: 3,
                begin: 32,
                length: 64,
            },
            Message::Extended {
                extended_id: 1,
                payload: b"pex".to_vec(),
            },
        ];
        for message in messages {
            let encoded = message.encode();
            if message == Message::KeepAlive {
                assert_eq!(encoded, KEEP_ALIVE);
                continue;
            }
            let decoded = decode_frame(&encoded).unwrap();
            assert_eq!(decoded, message);
        }
    }

    #[test]
    fn malformed_messages_are_rejected() {
        assert!(Message::decode(CHOKE, b"extra").is_err());
        assert!(Message::decode(HAVE, b"abc").is_err());
        assert!(Message::decode(BITFIELD, b"").is_err());
        assert!(Message::decode(REQUEST, b"short").is_err());

        let mut request = Vec::new();
        request.extend_from_slice(&1u32.to_be_bytes());
        request.extend_from_slice(&0u32.to_be_bytes());
        request.extend_from_slice(&0u32.to_be_bytes());
        assert!(Message::decode(REQUEST, &request).is_err());

        let mut oversized_request = Vec::new();
        oversized_request.extend_from_slice(&1u32.to_be_bytes());
        oversized_request.extend_from_slice(&0u32.to_be_bytes());
        oversized_request.extend_from_slice(&((MAX_BLOCK_SIZE as u32) + 1).to_be_bytes());
        assert!(Message::decode(REQUEST, &oversized_request).is_err());

        let mut oversized_piece = Vec::new();
        oversized_piece.extend_from_slice(&1u32.to_be_bytes());
        oversized_piece.extend_from_slice(&0u32.to_be_bytes());
        oversized_piece.extend_from_slice(&vec![0u8; MAX_BLOCK_SIZE + 1]);
        assert!(Message::decode(PIECE, &oversized_piece).is_err());

        assert!(Message::decode(EXTENDED, b"").is_err());
        assert!(Message::decode(99, b"").is_err());
    }

    #[test]
    fn oversized_frames_are_rejected() {
        let mut frame = ((MAX_MESSAGE_SIZE as u32) + 1).to_be_bytes().to_vec();
        frame.push(1);
        assert!(decode_frame(&frame).is_err());

        let mut zero = 0u32.to_be_bytes().to_vec();
        zero.push(1);
        assert!(decode_frame(&zero).is_err());
    }

    #[test]
    fn extension_messages_reuse_the_discovery_codec() {
        let handshake = pex::encode_extension_handshake(pex::UT_PEX_DEFAULT_ID).unwrap();
        let message = Message::Extended {
            extended_id: pex::EXTENSION_HANDSHAKE_ID,
            payload: handshake,
        };
        let decoded = decode_frame(&message.encode()).unwrap();
        assert_eq!(
            decoded.decode_extension_handshake().unwrap().ut_pex,
            Some(pex::UT_PEX_DEFAULT_ID)
        );

        let peers = vec![SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)),
            6881,
        )];
        let pex_payload = pex::encode_ut_pex(&peers).unwrap();
        let message = Message::Extended {
            extended_id: pex::UT_PEX_DEFAULT_ID,
            payload: pex_payload,
        };
        let decoded = decode_frame(&message.encode()).unwrap();
        assert_eq!(decoded.decode_ut_pex().unwrap(), peers);
    }

    #[tokio::test]
    async fn messages_stream_over_an_async_reader_and_writer() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let message = Message::Request {
            index: 4,
            begin: 8,
            length: 16,
        };
        write_message(&mut client, &message).await.unwrap();
        let decoded = read_message(&mut server, MAX_MESSAGE_SIZE).await.unwrap();
        assert_eq!(decoded, message);

        write_message(&mut server, &Message::KeepAlive)
            .await
            .unwrap();
        assert_eq!(
            read_message(&mut client, MAX_MESSAGE_SIZE).await.unwrap(),
            Message::KeepAlive
        );

        let mut frame = ((MAX_MESSAGE_SIZE as u32) + 1).to_be_bytes().to_vec();
        frame.push(1);
        client.write_all(&frame).await.unwrap();
        assert!(read_message(&mut server, MAX_MESSAGE_SIZE).await.is_err());

        drop(client);
        assert!(read_message(&mut server, MAX_MESSAGE_SIZE).await.is_err());
    }
}
