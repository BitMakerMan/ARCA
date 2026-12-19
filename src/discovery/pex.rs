use super::{normalize_endpoints, Endpoint, Source};
use anyhow::{bail, Context, Result};
use bencode::{bencode_serialize_to_writer, from_bytes, BencodeValueOwned, ByteBufOwned};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub const PROTOCOL_NAME: &[u8; 19] = b"BitTorrent protocol";
pub const HANDSHAKE_LEN: usize = 68;
pub const EXTENSION_RESERVED_INDEX: usize = 5;
pub const EXTENSION_BIT: u8 = 0x10;
pub const EXTENDED_MESSAGE_ID: u8 = 20;
pub const EXTENSION_HANDSHAKE_ID: u8 = 0;
pub const UT_PEX_DEFAULT_ID: u8 = 1;
pub const MAX_MESSAGE_SIZE: usize = 1024 * 1024;
/// Discovery only needs the extension handshake and a PEX payload, which are
/// far smaller than the protocol maximum. A smaller cap bounds the allocation
/// a malicious peer can trigger during a PEX exchange.
const PEX_MESSAGE_LIMIT: usize = 256 * 1024;
pub const PEX_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    pub info_hash: [u8; 20],
    pub peer_id: [u8; 20],
    pub supports_extensions: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerMessage {
    pub id: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendedMessage {
    pub extended_id: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtensionHandshake {
    pub ut_pex: Option<u8>,
    pub ut_metadata: Option<u8>,
    pub metadata_size: Option<u64>,
}

pub fn encode_handshake(info_hash: &[u8; 20], peer_id: &[u8; 20]) -> [u8; HANDSHAKE_LEN] {
    let mut buf = [0u8; HANDSHAKE_LEN];
    buf[0] = PROTOCOL_NAME.len() as u8;
    buf[1..20].copy_from_slice(PROTOCOL_NAME);
    buf[20 + EXTENSION_RESERVED_INDEX] = EXTENSION_BIT;
    buf[28..48].copy_from_slice(info_hash);
    buf[48..68].copy_from_slice(peer_id);
    buf
}

pub fn parse_handshake(bytes: &[u8]) -> Result<Handshake> {
    if bytes.len() < HANDSHAKE_LEN {
        bail!("BitTorrent handshake is shorter than {HANDSHAKE_LEN} bytes");
    }
    if bytes[0] as usize != PROTOCOL_NAME.len() || &bytes[1..20] != PROTOCOL_NAME {
        bail!("BitTorrent handshake has an invalid protocol name");
    }
    let supports_extensions = bytes[20 + EXTENSION_RESERVED_INDEX] & EXTENSION_BIT != 0;
    let mut info_hash = [0u8; 20];
    let mut peer_id = [0u8; 20];
    info_hash.copy_from_slice(&bytes[28..48]);
    peer_id.copy_from_slice(&bytes[48..68]);
    Ok(Handshake {
        info_hash,
        peer_id,
        supports_extensions,
    })
}

pub fn encode_message(id: u8, payload: &[u8]) -> Vec<u8> {
    let length = payload.len().saturating_add(1);
    let length = u32::try_from(length).unwrap_or(u32::MAX);
    let mut buf = Vec::with_capacity(4 + length as usize);
    buf.extend_from_slice(&length.to_be_bytes());
    buf.push(id);
    buf.extend_from_slice(payload);
    buf
}

pub fn parse_message(bytes: &[u8]) -> Result<PeerMessage> {
    if bytes.len() < 4 {
        bail!("peer message is missing its length prefix");
    }
    let length = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if length == 0 {
        bail!("peer message has a zero length");
    }
    if length > MAX_MESSAGE_SIZE {
        bail!("peer message of {length} bytes exceeds the size limit");
    }
    if bytes.len() != 4 + length {
        bail!("peer message length prefix does not match the body");
    }
    Ok(PeerMessage {
        id: bytes[4],
        payload: bytes[5..].to_vec(),
    })
}

pub fn encode_extended_message(extended_id: u8, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(payload.len() + 1);
    body.push(extended_id);
    body.extend_from_slice(payload);
    encode_message(EXTENDED_MESSAGE_ID, &body)
}

pub fn decode_extended_message(message: &PeerMessage) -> Result<ExtendedMessage> {
    if message.id != EXTENDED_MESSAGE_ID {
        bail!("peer message is not an extended message");
    }
    let Some((&extended_id, payload)) = message.payload.split_first() else {
        bail!("extended message is missing its extended identifier");
    };
    Ok(ExtendedMessage {
        extended_id,
        payload: payload.to_vec(),
    })
}

pub fn encode_extension_handshake(ut_pex_id: u8) -> Result<Vec<u8>> {
    encode_extension_handshake_full(Some(ut_pex_id), None, None)
}

pub fn encode_extension_handshake_full(
    ut_pex_id: Option<u8>,
    ut_metadata_id: Option<u8>,
    metadata_size: Option<u64>,
) -> Result<Vec<u8>> {
    #[derive(serde::Serialize)]
    struct ExtensionHandshakeOut<'a> {
        m: BTreeMap<&'a str, u8>,
        v: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        metadata_size: Option<u64>,
    }

    let mut m = BTreeMap::new();
    if let Some(id) = ut_pex_id {
        m.insert("ut_pex", id);
    }
    if let Some(id) = ut_metadata_id {
        m.insert("ut_metadata", id);
    }
    bencode_to_vec(&ExtensionHandshakeOut {
        m,
        v: "Arca",
        metadata_size,
    })
}

pub fn decode_extension_handshake(payload: &[u8]) -> Result<ExtensionHandshake> {
    let value: BencodeValueOwned = decode_bencode(payload)
        .map_err(|error| anyhow::anyhow!("cannot decode the extension handshake: {error:?}"))?;
    let BencodeValueOwned::Dict(dict) = value else {
        bail!("extension handshake is not a dictionary");
    };
    let mut ut_pex = None;
    let mut ut_metadata = None;
    if let Some(BencodeValueOwned::Dict(m)) = dict.get(b"m".as_slice()) {
        if let Some(BencodeValueOwned::Integer(id)) = m.get(b"ut_pex".as_slice()) {
            if (1..=u8::MAX as i64).contains(id) {
                ut_pex = Some(*id as u8);
            }
        }
        if let Some(BencodeValueOwned::Integer(id)) = m.get(b"ut_metadata".as_slice()) {
            if (1..=u8::MAX as i64).contains(id) {
                ut_metadata = Some(*id as u8);
            }
        }
    }
    let metadata_size = match dict.get(b"metadata_size".as_slice()) {
        Some(BencodeValueOwned::Integer(size)) if *size >= 0 => Some(*size as u64),
        _ => None,
    };
    Ok(ExtensionHandshake {
        ut_pex,
        ut_metadata,
        metadata_size,
    })
}

pub fn encode_ut_pex(addrs: &[SocketAddr]) -> Result<Vec<u8>> {
    #[derive(serde::Serialize)]
    struct UtPexOut {
        added: ByteBufOwned,
        #[serde(skip_serializing_if = "Option::is_none")]
        added6: Option<ByteBufOwned>,
    }

    let mut added = Vec::new();
    let mut added6 = Vec::new();
    for addr in addrs {
        match addr.ip() {
            IpAddr::V4(ip) => {
                added.extend_from_slice(&ip.octets());
                added.extend_from_slice(&addr.port().to_be_bytes());
            }
            IpAddr::V6(ip) => {
                added6.extend_from_slice(&ip.octets());
                added6.extend_from_slice(&addr.port().to_be_bytes());
            }
        }
    }
    bencode_to_vec(&UtPexOut {
        added: ByteBufOwned::from(added),
        added6: (!added6.is_empty()).then(|| ByteBufOwned::from(added6)),
    })
}

pub fn decode_ut_pex(payload: &[u8]) -> Result<Vec<SocketAddr>> {
    let value: BencodeValueOwned = decode_bencode(payload)
        .map_err(|error| anyhow::anyhow!("cannot decode ut_pex: {error:?}"))?;
    let BencodeValueOwned::Dict(dict) = value else {
        bail!("ut_pex message is not a dictionary");
    };
    let mut addrs = Vec::new();
    if let Some(value) = dict.get(b"added".as_slice()) {
        let bytes = bytes_value(value).context("ut_pex added field is not a byte string")?;
        decode_compact_v4(bytes, &mut addrs)?;
    }
    if let Some(value) = dict.get(b"added6".as_slice()) {
        let bytes = bytes_value(value).context("ut_pex added6 field is not a byte string")?;
        decode_compact_v6(bytes, &mut addrs)?;
    }
    Ok(addrs)
}

pub async fn exchange_with_peer(
    addr: SocketAddr,
    info_hash: &[u8; 20],
    peer_id: &[u8; 20],
    max_peers: usize,
    timeout: Duration,
) -> Result<Vec<Endpoint>> {
    match tokio::time::timeout(timeout, exchange_inner(addr, info_hash, peer_id, max_peers)).await {
        Ok(result) => result,
        Err(_) => Ok(Vec::new()),
    }
}

async fn exchange_inner(
    addr: SocketAddr,
    info_hash: &[u8; 20],
    peer_id: &[u8; 20],
    max_peers: usize,
) -> Result<Vec<Endpoint>> {
    let mut stream = TcpStream::connect(addr)
        .await
        .with_context(|| format!("cannot connect to PEX peer {addr}"))?;
    stream
        .write_all(&encode_handshake(info_hash, peer_id))
        .await
        .context("cannot send the BitTorrent handshake")?;

    let mut handshake_buf = [0u8; HANDSHAKE_LEN];
    stream
        .read_exact(&mut handshake_buf)
        .await
        .context("cannot read the peer BitTorrent handshake")?;
    let handshake = parse_handshake(&handshake_buf)?;
    if !handshake.supports_extensions {
        return Ok(Vec::new());
    }
    if &handshake.info_hash != info_hash {
        bail!("peer handshake info hash does not match the requested swarm");
    }

    let extension_handshake = encode_extension_handshake(UT_PEX_DEFAULT_ID)?;
    stream
        .write_all(&encode_extended_message(
            EXTENSION_HANDSHAKE_ID,
            &extension_handshake,
        ))
        .await
        .context("cannot send the extension handshake")?;

    let mut collected = Vec::new();
    loop {
        let mut length_buf = [0u8; 4];
        stream
            .read_exact(&mut length_buf)
            .await
            .context("cannot read a peer message length")?;
        let length = u32::from_be_bytes(length_buf) as usize;
        if length == 0 || length > PEX_MESSAGE_LIMIT {
            break;
        }
        let mut body = vec![0u8; length];
        stream
            .read_exact(&mut body)
            .await
            .context("cannot read a peer message body")?;
        let message = PeerMessage {
            id: body[0],
            payload: body[1..].to_vec(),
        };
        if message.id != EXTENDED_MESSAGE_ID {
            continue;
        }
        let Ok(extended) = decode_extended_message(&message) else {
            break;
        };
        match extended.extended_id {
            EXTENSION_HANDSHAKE_ID => {
                let Ok(handshake) = decode_extension_handshake(&extended.payload) else {
                    break;
                };
                match handshake.ut_pex {
                    Some(id) => {
                        let advertisement = encode_ut_pex(&[])?;
                        stream
                            .write_all(&encode_extended_message(id, &advertisement))
                            .await
                            .context("cannot send our ut_pex advertisement")?;
                    }
                    None => return Ok(Vec::new()),
                }
            }
            UT_PEX_DEFAULT_ID => {
                let Ok(mut addrs) = decode_ut_pex(&extended.payload) else {
                    break;
                };
                let room = max_peers.saturating_sub(collected.len());
                collected.extend(addrs.drain(..).take(room));
                break;
            }
            _ => {}
        }
    }

    Ok(normalize_endpoints(
        collected,
        Source::Pex,
        max_peers,
        false,
    ))
}

fn bencode_to_vec<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    bencode_serialize_to_writer(value, &mut buf).context("cannot bencode the PEX payload")?;
    Ok(buf)
}

fn decode_bencode(payload: &[u8]) -> Result<BencodeValueOwned> {
    super::bencode::guard_bencode(payload)?;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| from_bytes(payload))) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(anyhow::anyhow!("cannot decode bencode: {error:?}")),
        Err(_) => Err(anyhow::anyhow!("bencode parser rejected malformed input")),
    }
}

fn bytes_value(value: &BencodeValueOwned) -> Option<&[u8]> {
    match value {
        BencodeValueOwned::Bytes(bytes) => Some(bytes.as_ref()),
        _ => None,
    }
}

fn decode_compact_v4(bytes: &[u8], addrs: &mut Vec<SocketAddr>) -> Result<()> {
    if !bytes.len().is_multiple_of(6) {
        bail!("ut_pex compact IPv4 list has an invalid length");
    }
    for chunk in bytes.as_chunks::<6>().0 {
        let ip = Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]);
        let port = u16::from_be_bytes([chunk[4], chunk[5]]);
        addrs.push(SocketAddr::new(IpAddr::V4(ip), port));
    }
    Ok(())
}

fn decode_compact_v6(bytes: &[u8], addrs: &mut Vec<SocketAddr>) -> Result<()> {
    if !bytes.len().is_multiple_of(18) {
        bail!("ut_pex compact IPv6 list has an invalid length");
    }
    for chunk in bytes.as_chunks::<18>().0 {
        let mut octets = [0u8; 16];
        octets.copy_from_slice(&chunk[..16]);
        let port = u16::from_be_bytes([chunk[16], chunk[17]]);
        addrs.push(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    fn hash(byte: u8) -> [u8; 20] {
        [byte; 20]
    }

    async fn read_fixture_message(stream: &mut TcpStream) -> Option<Vec<u8>> {
        let mut length_buf = [0u8; 4];
        stream.read_exact(&mut length_buf).await.ok()?;
        let length = u32::from_be_bytes(length_buf) as usize;
        if length == 0 || length > MAX_MESSAGE_SIZE {
            return None;
        }
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body).await.ok()?;
        Some(body)
    }

    async fn spawn_fixture(extensions: bool, peers: Vec<SocketAddr>) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut handshake_buf = [0u8; HANDSHAKE_LEN];
            if stream.read_exact(&mut handshake_buf).await.is_err() {
                return;
            }
            let Ok(client) = parse_handshake(&handshake_buf) else {
                return;
            };
            let mut response = encode_handshake(&client.info_hash, &hash(9));
            if !extensions {
                response[20 + EXTENSION_RESERVED_INDEX] = 0;
            }
            if stream.write_all(&response).await.is_err() {
                return;
            }
            if !extensions {
                return;
            }
            let extension_handshake = encode_extension_handshake(UT_PEX_DEFAULT_ID).unwrap();
            if stream
                .write_all(&encode_extended_message(
                    EXTENSION_HANDSHAKE_ID,
                    &extension_handshake,
                ))
                .await
                .is_err()
            {
                return;
            }
            let _ = read_fixture_message(&mut stream).await;
            let payload = encode_ut_pex(&peers).unwrap();
            let _ = stream
                .write_all(&encode_extended_message(UT_PEX_DEFAULT_ID, &payload))
                .await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        });
        addr
    }

    #[tokio::test]
    async fn ignores_a_peer_without_the_extension_bit() {
        let addr = spawn_fixture(
            false,
            vec![SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(203, 0, 113, 70)),
                6881,
            )],
        )
        .await;
        let endpoints = timeout(
            Duration::from_secs(1),
            exchange_with_peer(addr, &hash(1), &hash(2), 8, Duration::from_millis(500)),
        )
        .await
        .expect("a peer that ignores the extension handshake must not block")
        .unwrap();
        assert!(endpoints.is_empty());
    }

    #[tokio::test]
    async fn caps_an_oversized_pex_list_from_a_loopback_peer() {
        let advertised: Vec<SocketAddr> = (1..=100u8)
            .map(|last| SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, last)), 6881))
            .collect();
        let addr = spawn_fixture(true, advertised).await;
        let endpoints = timeout(
            Duration::from_secs(1),
            exchange_with_peer(addr, &hash(3), &hash(4), 3, Duration::from_millis(500)),
        )
        .await
        .expect("an oversized PEX list must terminate")
        .unwrap();
        assert_eq!(endpoints.len(), 3);
        assert!(endpoints
            .iter()
            .all(|endpoint| endpoint.source == Source::Pex));
    }

    #[test]
    fn handshake_round_trips_and_sets_the_extension_bit() {
        let encoded = encode_handshake(&hash(1), &hash(2));
        assert_eq!(encoded.len(), HANDSHAKE_LEN);
        assert_eq!(encoded[20 + EXTENSION_RESERVED_INDEX], EXTENSION_BIT);
        let parsed = parse_handshake(&encoded).unwrap();
        assert_eq!(parsed.info_hash, hash(1));
        assert_eq!(parsed.peer_id, hash(2));
        assert!(parsed.supports_extensions);
    }

    #[test]
    fn handshake_rejects_bad_protocol_name_and_short_input() {
        let mut encoded = encode_handshake(&hash(1), &hash(2));
        encoded[1] = b'X';
        assert!(parse_handshake(&encoded).is_err());
        assert!(parse_handshake(&encoded[..67]).is_err());
    }

    #[test]
    fn handshake_detects_a_missing_extension_bit() {
        let mut encoded = encode_handshake(&hash(1), &hash(2));
        encoded[20 + EXTENSION_RESERVED_INDEX] = 0;
        assert!(!parse_handshake(&encoded).unwrap().supports_extensions);
    }

    #[test]
    fn peer_messages_round_trip_and_reject_bad_lengths() {
        let encoded = encode_message(7, b"payload");
        let parsed = parse_message(&encoded).unwrap();
        assert_eq!(parsed.id, 7);
        assert_eq!(parsed.payload, b"payload");

        assert!(parse_message(&[]).is_err());
        assert!(parse_message(&[0, 0, 0, 0]).is_err());

        let mut oversized = (MAX_MESSAGE_SIZE as u32 + 1).to_be_bytes().to_vec();
        oversized.push(1);
        assert!(parse_message(&oversized).is_err());

        let mut mismatched = 4u32.to_be_bytes().to_vec();
        mismatched.push(1);
        assert!(parse_message(&mismatched).is_err());
    }

    #[test]
    fn extended_messages_round_trip() {
        let encoded = encode_extended_message(UT_PEX_DEFAULT_ID, b"body");
        let message = parse_message(&encoded).unwrap();
        assert_eq!(message.id, EXTENDED_MESSAGE_ID);
        let extended = decode_extended_message(&message).unwrap();
        assert_eq!(extended.extended_id, UT_PEX_DEFAULT_ID);
        assert_eq!(extended.payload, b"body");

        assert!(decode_extended_message(&PeerMessage {
            id: 1,
            payload: vec![0]
        })
        .is_err());
        assert!(decode_extended_message(&PeerMessage {
            id: EXTENDED_MESSAGE_ID,
            payload: Vec::new()
        })
        .is_err());
    }

    #[test]
    fn extension_handshake_advertises_ut_pex() {
        let payload = encode_extension_handshake(UT_PEX_DEFAULT_ID).unwrap();
        let decoded = decode_extension_handshake(&payload).unwrap();
        assert_eq!(
            decoded,
            ExtensionHandshake {
                ut_pex: Some(UT_PEX_DEFAULT_ID),
                ut_metadata: None,
                metadata_size: None,
            }
        );
    }

    #[test]
    fn extension_handshake_advertises_both_ut_pex_and_ut_metadata() {
        let payload = encode_extension_handshake_full(Some(1), Some(3), Some(262_144)).unwrap();
        let decoded = decode_extension_handshake(&payload).unwrap();
        assert_eq!(
            decoded,
            ExtensionHandshake {
                ut_pex: Some(1),
                ut_metadata: Some(3),
                metadata_size: Some(262_144),
            }
        );

        let only_metadata =
            encode_extension_handshake_full(None, Some(2), Some(16 * 1024)).unwrap();
        let decoded = decode_extension_handshake(&only_metadata).unwrap();
        assert_eq!(decoded.ut_pex, None);
        assert_eq!(decoded.ut_metadata, Some(2));
        assert_eq!(decoded.metadata_size, Some(16 * 1024));
    }

    #[test]
    fn extension_handshake_without_ut_pex_is_skipped() {
        let decoded = decode_extension_handshake(b"d1:vi1ee").unwrap();
        assert_eq!(decoded.ut_pex, None);
        assert_eq!(decoded.ut_metadata, None);
        assert_eq!(decoded.metadata_size, None);
        let reserved = decode_extension_handshake(b"d1:md6:ut_pexi0eee").unwrap();
        assert_eq!(reserved.ut_pex, None);
        let reserved_metadata = decode_extension_handshake(b"d1:md11:ut_metadatai0eee").unwrap();
        assert_eq!(reserved_metadata.ut_metadata, None);
        let negative_size = decode_extension_handshake(b"d13:metadata_sizei-1ee").unwrap();
        assert_eq!(negative_size.metadata_size, None);
        assert!(decode_extension_handshake(b"i1e").is_err());
    }

    #[test]
    fn compact_ipv4_peer_list_round_trips() {
        let addrs = vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10)), 6881),
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 20)), 7000),
        ];
        let payload = encode_ut_pex(&addrs).unwrap();
        let decoded = decode_ut_pex(&payload).unwrap();
        assert_eq!(decoded, addrs);
    }

    #[test]
    fn compact_ipv6_peer_list_round_trips() {
        let addrs = vec![
            SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)),
                6881,
            ),
            SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 2)),
                7001,
            ),
        ];
        let payload = encode_ut_pex(&addrs).unwrap();
        let decoded = decode_ut_pex(&payload).unwrap();
        assert_eq!(decoded, addrs);
    }

    #[test]
    fn mixed_peer_list_round_trips_and_ignores_unknown_keys() {
        let addrs = vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 30)), 6881),
            SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 30)),
                6882,
            ),
        ];
        let mut payload = encode_ut_pex(&addrs).unwrap();
        payload.pop();
        payload.extend_from_slice(b"5:flagsi0ee");
        let decoded = decode_ut_pex(&payload).unwrap();
        assert_eq!(decoded, addrs);
    }

    #[test]
    fn malformed_compact_lists_are_rejected() {
        assert!(decode_ut_pex(b"d5:added5:12345e").is_err());
        assert!(decode_ut_pex(b"d7:added65:12345e").is_err());
        assert!(decode_ut_pex(b"d5:addedi1ee").is_err());
        assert!(decode_ut_pex(b"i1e").is_err());
    }

    #[test]
    fn oversized_bencode_numbers_are_rejected_without_panicking() {
        let payload = b"33333333333333333333@\x00";
        assert!(decode_extension_handshake(payload).is_err());
        assert!(decode_ut_pex(payload).is_err());
    }

    #[test]
    fn empty_ut_pex_is_valid_and_normalizes_caps() {
        let payload = encode_ut_pex(&[]).unwrap();
        assert!(decode_ut_pex(&payload).unwrap().is_empty());

        let addrs = vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 40)), 6881),
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 40)), 6881),
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 41)), 6881),
        ];
        let normalized = normalize_endpoints(addrs, Source::Pex, 1, false);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].source, Source::Pex);
    }
}
