use super::assemble::MetadataAssembler;
use super::codec::{decode_message, encode_reject, encode_request, piece_count, MetadataMessage};
use crate::discovery::pex;
use crate::discovery::Endpoint;
use crate::sharing::transport::connection::Connection;
use crate::sharing::transport::wire::Message;
use crate::sharing::transport::{Connector, TransportConfig};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::time::timeout;

pub const LOCAL_UT_METADATA_ID: u8 = 2;
pub const MAX_IN_FLIGHT_PIECES: usize = 8;
pub const MAX_METADATA_PEERS: usize = 3;
pub const MAX_PIECE_RETRIES: u32 = 3;
pub const METADATA_FETCH_DEADLINE: Duration = Duration::from_secs(60);

const DEFAULT_MESSAGE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
struct FetchPolicy {
    max_in_flight: usize,
    max_peers: usize,
    max_piece_retries: u32,
    deadline: Duration,
    message_timeout: Duration,
}

impl Default for FetchPolicy {
    fn default() -> Self {
        Self {
            max_in_flight: MAX_IN_FLIGHT_PIECES,
            max_peers: MAX_METADATA_PEERS,
            max_piece_retries: MAX_PIECE_RETRIES,
            deadline: METADATA_FETCH_DEADLINE,
            message_timeout: DEFAULT_MESSAGE_TIMEOUT,
        }
    }
}

pub async fn fetch_metadata(
    endpoints: &[SocketAddr],
    info_hash: [u8; 20],
    peer_id: [u8; 20],
    config: TransportConfig,
) -> Result<Vec<u8>> {
    fetch_metadata_with_policy(
        endpoints,
        info_hash,
        peer_id,
        config,
        FetchPolicy::default(),
    )
    .await
}

pub async fn fetch_metadata_from_endpoints(
    endpoints: &[Endpoint],
    info_hash: [u8; 20],
    peer_id: [u8; 20],
    config: TransportConfig,
) -> Result<Vec<u8>> {
    let addrs: Vec<SocketAddr> = endpoints.iter().map(|endpoint| endpoint.addr).collect();
    fetch_metadata(&addrs, info_hash, peer_id, config).await
}

async fn fetch_metadata_with_policy(
    endpoints: &[SocketAddr],
    info_hash: [u8; 20],
    peer_id: [u8; 20],
    config: TransportConfig,
    policy: FetchPolicy,
) -> Result<Vec<u8>> {
    if endpoints.is_empty() {
        bail!("metadata fetch has no peer endpoints");
    }
    let connector = Connector::new(config, None);
    let started = Instant::now();
    let mut last_error = None;

    for addr in endpoints.iter().take(policy.max_peers) {
        let Some(remaining) = remaining_deadline(started, policy.deadline) else {
            break;
        };
        let attempt = timeout(
            remaining,
            fetch_from_peer(&connector, *addr, info_hash, peer_id, policy, started),
        )
        .await;
        match attempt {
            Ok(Ok(bytes)) => return Ok(bytes),
            Ok(Err(error)) => {
                last_error = Some(error.context(format!("metadata fetch from {addr} failed")));
            }
            Err(_) => {
                last_error = Some(anyhow!("metadata fetch from {addr} timed out"));
            }
        }
    }

    match last_error {
        Some(error) => Err(error.context("metadata could not be fetched from any peer")),
        None => bail!("metadata fetch deadline expired before any peer could be tried"),
    }
}

async fn fetch_from_peer(
    connector: &Connector,
    addr: SocketAddr,
    info_hash: [u8; 20],
    peer_id: [u8; 20],
    policy: FetchPolicy,
    started: Instant,
) -> Result<Vec<u8>> {
    let mut connection = connector
        .connect(addr, info_hash, peer_id)
        .await
        .with_context(|| format!("cannot connect to metadata peer {addr}"))?;

    if !connection.supports_extensions() {
        connection.close().await;
        bail!("peer does not support the extension protocol");
    }

    let payload = pex::encode_extension_handshake_full(None, Some(LOCAL_UT_METADATA_ID), None)
        .context("cannot encode the metadata extension handshake")?;
    connection
        .send(&Message::Extended {
            extended_id: pex::EXTENSION_HANDSHAKE_ID,
            payload,
        })
        .await
        .context("cannot send the metadata extension handshake")?;

    let handshake = match receive_extension_handshake(&mut connection, policy, started).await {
        Ok(handshake) => handshake,
        Err(error) => {
            connection.close().await;
            return Err(error);
        }
    };

    let assembler = match MetadataAssembler::new(handshake.metadata_size) {
        Ok(assembler) => assembler,
        Err(error) => {
            connection.close().await;
            return Err(error.context("peer advertised an unusable metadata size"));
        }
    };

    let result = receive_pieces(
        &mut connection,
        assembler,
        info_hash,
        handshake.ut_metadata_id,
        policy,
        started,
    )
    .await;
    connection.close().await;
    result
}

#[derive(Debug, Clone, Copy)]
struct PeerMetadata {
    ut_metadata_id: u8,
    metadata_size: usize,
}

async fn receive_extension_handshake(
    connection: &mut Connection,
    policy: FetchPolicy,
    started: Instant,
) -> Result<PeerMetadata> {
    loop {
        let wait = message_timeout(policy, started)?;
        let message = timeout(wait, connection.recv())
            .await
            .map_err(|_| anyhow!("timed out waiting for the peer extension handshake"))?
            .context("cannot read the peer extension handshake")?;
        let Message::Extended {
            extended_id,
            payload,
        } = message
        else {
            continue;
        };
        if extended_id != pex::EXTENSION_HANDSHAKE_ID {
            continue;
        }
        let handshake = pex::decode_extension_handshake(&payload)
            .context("cannot decode the peer extension handshake")?;
        let Some(ut_metadata_id) = handshake.ut_metadata else {
            bail!("peer does not advertise ut_metadata");
        };
        let Some(metadata_size) = handshake.metadata_size else {
            bail!("peer does not advertise metadata_size");
        };
        let metadata_size = usize::try_from(metadata_size)
            .map_err(|_| anyhow!("peer metadata_size does not fit in memory"))?;
        piece_count(metadata_size).context("peer advertised an invalid metadata_size")?;
        return Ok(PeerMetadata {
            ut_metadata_id,
            metadata_size,
        });
    }
}

async fn receive_pieces(
    connection: &mut Connection,
    mut assembler: MetadataAssembler,
    info_hash: [u8; 20],
    peer_ut_metadata_id: u8,
    policy: FetchPolicy,
    started: Instant,
) -> Result<Vec<u8>> {
    let mut attempts = vec![0u32; assembler.piece_count()];
    let mut in_flight: BTreeMap<u32, ()> = BTreeMap::new();

    loop {
        if assembler.is_complete() {
            return assembler.finalize(&info_hash);
        }

        for piece in assembler.missing_pieces() {
            if in_flight.len() >= policy.max_in_flight {
                break;
            }
            if in_flight.contains_key(&piece) {
                continue;
            }
            let Some(count) = attempts.get_mut(piece as usize) else {
                continue;
            };
            if *count > policy.max_piece_retries {
                continue;
            }
            let payload = encode_request(piece)?;
            connection
                .send(&Message::Extended {
                    extended_id: peer_ut_metadata_id,
                    payload,
                })
                .await
                .context("cannot send a metadata piece request")?;
            in_flight.insert(piece, ());
            *count += 1;
        }

        if in_flight.is_empty() {
            bail!("metadata piece attempts were exhausted");
        }

        let wait = message_timeout(policy, started)?;
        let message = timeout(wait, connection.recv())
            .await
            .map_err(|_| anyhow!("timed out waiting for a metadata piece"))?
            .context("cannot read a metadata piece message")?;
        let Message::Extended {
            extended_id,
            payload,
        } = message
        else {
            continue;
        };
        if extended_id != LOCAL_UT_METADATA_ID && extended_id != peer_ut_metadata_id {
            continue;
        }
        match decode_message(&payload).context("cannot decode a ut_metadata message")? {
            MetadataMessage::Data {
                piece,
                total_size,
                payload,
            } => {
                if in_flight.remove(&piece).is_none() {
                    continue;
                }
                assembler
                    .insert(piece, total_size, &payload)
                    .context("peer sent inconsistent metadata")?;
            }
            MetadataMessage::Reject { piece } => {
                in_flight.remove(&piece);
            }
            MetadataMessage::Request { piece } => {
                let payload = encode_reject(piece)?;
                let _ = connection
                    .send(&Message::Extended {
                        extended_id: peer_ut_metadata_id,
                        payload,
                    })
                    .await;
            }
        }
    }
}

fn remaining_deadline(started: Instant, deadline: Duration) -> Option<Duration> {
    deadline
        .checked_sub(started.elapsed())
        .filter(|remaining| !remaining.is_zero())
}

fn message_timeout(policy: FetchPolicy, started: Instant) -> Result<Duration> {
    let remaining = remaining_deadline(started, policy.deadline)
        .ok_or_else(|| anyhow!("metadata fetch deadline expired"))?;
    Ok(remaining.min(policy.message_timeout))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::metadata::codec::{encode_data, MAX_METADATA_SIZE, METADATA_PIECE_SIZE};
    use crate::sharing::transport::connection::Limits;
    use crate::sharing::transport::{EncryptionMode, Protocol};
    use sha1::{Digest, Sha1};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    #[derive(Clone)]
    enum ServeMode {
        Normal,
        Reject,
        RejectCount(std::sync::Arc<std::sync::atomic::AtomicU32>),
        Silent,
        WrongTotalSize,
        ProbeThenServe(usize),
        Malformed(Vec<u8>),
    }

    fn metadata(total: usize) -> Vec<u8> {
        (0..total).map(|index| (index % 251) as u8).collect()
    }

    fn info_hash(bytes: &[u8]) -> [u8; 20] {
        Sha1::digest(bytes).into()
    }

    fn test_config() -> TransportConfig {
        TransportConfig {
            protocol: Protocol::Tcp,
            encryption: EncryptionMode::Disable,
            connect_timeout: Duration::from_millis(500),
            encryption_timeout: Duration::from_millis(500),
            handshake_timeout: Duration::from_millis(500),
            limits: Limits::default(),
        }
    }

    fn test_policy(message_timeout: Duration) -> FetchPolicy {
        FetchPolicy {
            message_timeout,
            deadline: Duration::from_secs(5),
            ..FetchPolicy::default()
        }
    }

    async fn run_fetch(
        endpoints: &[SocketAddr],
        info_hash: [u8; 20],
        policy: FetchPolicy,
    ) -> Result<Vec<u8>> {
        timeout(
            Duration::from_secs(4),
            fetch_metadata_with_policy(endpoints, info_hash, [7u8; 20], test_config(), policy),
        )
        .await
        .expect("metadata fetch must terminate")
    }

    async fn join(handle: JoinHandle<()>) {
        timeout(Duration::from_secs(4), handle)
            .await
            .expect("fixture must terminate")
            .expect("fixture must not panic");
    }

    async fn read_our_extension_handshake(connection: &mut Connection) -> Option<u8> {
        loop {
            match timeout(Duration::from_millis(500), connection.recv()).await {
                Ok(Ok(Message::Extended {
                    extended_id,
                    payload,
                })) if extended_id == pex::EXTENSION_HANDSHAKE_ID => {
                    return pex::decode_extension_handshake(&payload)
                        .ok()
                        .and_then(|handshake| handshake.ut_metadata);
                }
                Ok(Ok(_)) => continue,
                _ => return None,
            }
        }
    }

    async fn drain(connection: &mut Connection) {
        while connection.recv().await.is_ok() {}
    }

    async fn normal_loop(
        connection: &mut Connection,
        our_metadata_id: u8,
        peer_metadata_id: u8,
        metadata: &[u8],
    ) {
        let chunks: Vec<&[u8]> = metadata.chunks(METADATA_PIECE_SIZE).collect();
        loop {
            match connection.recv().await {
                Ok(Message::Extended {
                    extended_id,
                    payload,
                }) if extended_id == peer_metadata_id => {
                    let Ok(MetadataMessage::Request { piece }) = decode_message(&payload) else {
                        continue;
                    };
                    let Some(chunk) = chunks.get(piece as usize) else {
                        continue;
                    };
                    let Ok(encoded) = encode_data(piece, metadata.len(), chunk) else {
                        break;
                    };
                    if connection
                        .send(&Message::Extended {
                            extended_id: our_metadata_id,
                            payload: encoded,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    async fn reject_loop(connection: &mut Connection, our_metadata_id: u8, peer_metadata_id: u8) {
        loop {
            match connection.recv().await {
                Ok(Message::Extended {
                    extended_id,
                    payload,
                }) if extended_id == peer_metadata_id => {
                    let Ok(MetadataMessage::Request { piece }) = decode_message(&payload) else {
                        continue;
                    };
                    let Ok(encoded) = encode_reject(piece) else {
                        break;
                    };
                    if connection
                        .send(&Message::Extended {
                            extended_id: our_metadata_id,
                            payload: encoded,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    async fn reject_count_loop(
        connection: &mut Connection,
        our_metadata_id: u8,
        peer_metadata_id: u8,
        counter: &std::sync::atomic::AtomicU32,
    ) {
        loop {
            match connection.recv().await {
                Ok(Message::Extended {
                    extended_id,
                    payload,
                }) if extended_id == peer_metadata_id => {
                    let Ok(MetadataMessage::Request { piece }) = decode_message(&payload) else {
                        continue;
                    };
                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Ok(encoded) = encode_reject(piece) else {
                        break;
                    };
                    if connection
                        .send(&Message::Extended {
                            extended_id: our_metadata_id,
                            payload: encoded,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    async fn probe_loop(
        connection: &mut Connection,
        our_metadata_id: u8,
        peer_metadata_id: u8,
        metadata: &[u8],
        expected: usize,
    ) {
        let mut pending = Vec::new();
        for _ in 0..expected {
            match timeout(Duration::from_millis(500), connection.recv()).await {
                Ok(Ok(Message::Extended {
                    extended_id,
                    payload,
                })) if extended_id == peer_metadata_id => {
                    if let Ok(MetadataMessage::Request { piece }) = decode_message(&payload) {
                        pending.push(piece);
                    }
                }
                _ => break,
            }
        }
        assert!(
            timeout(Duration::from_millis(100), connection.recv())
                .await
                .is_err(),
            "metadata fetch exceeded the in-flight request bound"
        );
        let chunks: Vec<&[u8]> = metadata.chunks(METADATA_PIECE_SIZE).collect();
        for piece in pending {
            let Some(chunk) = chunks.get(piece as usize) else {
                continue;
            };
            let Ok(encoded) = encode_data(piece, metadata.len(), chunk) else {
                return;
            };
            if connection
                .send(&Message::Extended {
                    extended_id: our_metadata_id,
                    payload: encoded,
                })
                .await
                .is_err()
            {
                return;
            }
        }
        normal_loop(connection, our_metadata_id, peer_metadata_id, metadata).await;
    }

    async fn serve_loop(
        connection: &mut Connection,
        our_metadata_id: u8,
        peer_metadata_id: Option<u8>,
        metadata: &[u8],
        mode: ServeMode,
    ) {
        let Some(peer_metadata_id) = peer_metadata_id else {
            drain(connection).await;
            return;
        };
        match mode {
            ServeMode::Normal => {
                normal_loop(connection, our_metadata_id, peer_metadata_id, metadata).await
            }
            ServeMode::Reject => reject_loop(connection, our_metadata_id, peer_metadata_id).await,
            ServeMode::RejectCount(counter) => {
                reject_count_loop(connection, our_metadata_id, peer_metadata_id, &counter).await
            }
            ServeMode::Silent => drain(connection).await,
            ServeMode::ProbeThenServe(expected) => {
                probe_loop(
                    connection,
                    our_metadata_id,
                    peer_metadata_id,
                    metadata,
                    expected,
                )
                .await
            }
            ServeMode::WrongTotalSize => {
                if let Ok(Ok(Message::Extended {
                    extended_id,
                    payload,
                })) = timeout(Duration::from_millis(500), connection.recv()).await
                {
                    if extended_id == peer_metadata_id {
                        if let Ok(MetadataMessage::Request { piece }) = decode_message(&payload) {
                            let wrong_total = metadata.len() + 1;
                            let wrong_payload = vec![0u8; wrong_total];
                            if let Ok(encoded) = encode_data(piece, wrong_total, &wrong_payload) {
                                let _ = connection
                                    .send(&Message::Extended {
                                        extended_id: our_metadata_id,
                                        payload: encoded,
                                    })
                                    .await;
                            }
                        }
                    }
                }
                drain(connection).await;
            }
            ServeMode::Malformed(payload) => {
                if timeout(Duration::from_millis(500), connection.recv())
                    .await
                    .is_ok()
                {
                    let _ = connection
                        .send(&Message::Extended {
                            extended_id: our_metadata_id,
                            payload,
                        })
                        .await;
                }
                drain(connection).await;
            }
        }
    }

    async fn spawn_peer(
        info_hash: [u8; 20],
        metadata: Vec<u8>,
        ut_metadata: Option<u8>,
        metadata_size: Option<u64>,
        mode: ServeMode,
    ) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let Ok(mut connection) = Connection::inbound_plain(
                Box::new(stream),
                &[info_hash],
                [9u8; 20],
                Limits::default(),
            )
            .await
            else {
                return;
            };
            let Some(our_metadata_id) = read_our_extension_handshake(&mut connection).await else {
                let _ = connection.close().await;
                return;
            };
            let Ok(payload) =
                pex::encode_extension_handshake_full(None, ut_metadata, metadata_size)
            else {
                let _ = connection.close().await;
                return;
            };
            if connection
                .send(&Message::Extended {
                    extended_id: pex::EXTENSION_HANDSHAKE_ID,
                    payload,
                })
                .await
                .is_err()
            {
                let _ = connection.close().await;
                return;
            }
            serve_loop(
                &mut connection,
                our_metadata_id,
                ut_metadata,
                &metadata,
                mode,
            )
            .await;
            let _ = connection.close().await;
        });
        (addr, handle)
    }

    #[tokio::test]
    async fn skips_peers_without_metadata_support_and_falls_back() {
        let bytes = metadata(64);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (no_extension, no_extension_handle) =
            spawn_peer(hash, bytes.clone(), None, Some(size), ServeMode::Normal).await;
        let (no_size, no_size_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), None, ServeMode::Normal).await;
        let (serving, serving_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Normal).await;

        let result = run_fetch(
            &[no_extension, no_size, serving],
            hash,
            test_policy(Duration::from_millis(200)),
        )
        .await
        .unwrap();
        assert_eq!(result, bytes);

        join(no_extension_handle).await;
        join(no_size_handle).await;
        join(serving_handle).await;
    }

    #[tokio::test]
    async fn fetches_single_piece_metadata_from_one_peer() {
        let bytes = metadata(37);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (addr, handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Normal).await;

        let result = timeout(
            Duration::from_secs(4),
            fetch_metadata(&[addr], hash, [7u8; 20], test_config()),
        )
        .await
        .expect("metadata fetch must terminate")
        .unwrap();
        assert_eq!(result, bytes);

        join(handle).await;
    }

    #[tokio::test]
    async fn fetches_multi_piece_metadata_from_one_peer() {
        let bytes = metadata(METADATA_PIECE_SIZE * 2 + 5);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (addr, handle) =
            spawn_peer(hash, bytes.clone(), Some(3), Some(size), ServeMode::Normal).await;

        let result = run_fetch(&[addr], hash, test_policy(Duration::from_millis(500)))
            .await
            .unwrap();
        assert_eq!(result, bytes);

        join(handle).await;
    }

    #[tokio::test]
    async fn falls_back_after_a_reject() {
        let bytes = metadata(64);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (rejecting, rejecting_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Reject).await;
        let (serving, serving_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Normal).await;

        let result = run_fetch(
            &[rejecting, serving],
            hash,
            test_policy(Duration::from_millis(200)),
        )
        .await
        .unwrap();
        assert_eq!(result, bytes);

        join(rejecting_handle).await;
        join(serving_handle).await;
    }

    #[tokio::test]
    async fn falls_back_after_a_silent_peer_times_out() {
        let bytes = metadata(64);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (silent, silent_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Silent).await;
        let (serving, serving_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Normal).await;

        let result = run_fetch(
            &[silent, serving],
            hash,
            test_policy(Duration::from_millis(100)),
        )
        .await
        .unwrap();
        assert_eq!(result, bytes);

        join(silent_handle).await;
        join(serving_handle).await;
    }

    #[tokio::test]
    async fn falls_back_after_inconsistent_metadata() {
        let bytes = metadata(37);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (inconsistent, inconsistent_handle) = spawn_peer(
            hash,
            bytes.clone(),
            Some(4),
            Some(size),
            ServeMode::WrongTotalSize,
        )
        .await;
        let (serving, serving_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Normal).await;

        let result = run_fetch(
            &[inconsistent, serving],
            hash,
            test_policy(Duration::from_millis(200)),
        )
        .await
        .unwrap();
        assert_eq!(result, bytes);

        join(inconsistent_handle).await;
        join(serving_handle).await;
    }

    #[tokio::test]
    async fn rejects_metadata_that_fails_the_info_hash() {
        let bytes = metadata(37);
        let wrong_hash = [0u8; 20];
        let size = bytes.len() as u64;
        let (addr, handle) = spawn_peer(
            wrong_hash,
            bytes.clone(),
            Some(4),
            Some(size),
            ServeMode::Normal,
        )
        .await;

        let result = run_fetch(&[addr], wrong_hash, test_policy(Duration::from_millis(200))).await;
        assert!(result.is_err());

        join(handle).await;
    }

    #[tokio::test]
    async fn deadline_terminates_a_silent_peer() {
        let bytes = metadata(37);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (addr, handle) = spawn_peer(hash, bytes, Some(4), Some(size), ServeMode::Silent).await;
        let policy = FetchPolicy {
            message_timeout: Duration::from_secs(5),
            deadline: Duration::from_millis(150),
            ..FetchPolicy::default()
        };

        let started = Instant::now();
        let result = run_fetch(&[addr], hash, policy).await;
        assert!(result.is_err());
        assert!(started.elapsed() < Duration::from_secs(2));

        join(handle).await;
    }

    #[tokio::test]
    async fn keeps_at_most_eight_requests_in_flight() {
        let bytes = metadata(METADATA_PIECE_SIZE * 20);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (addr, handle) = spawn_peer(
            hash,
            bytes.clone(),
            Some(4),
            Some(size),
            ServeMode::ProbeThenServe(MAX_IN_FLIGHT_PIECES),
        )
        .await;

        let result = run_fetch(&[addr], hash, test_policy(Duration::from_millis(500)))
            .await
            .unwrap();
        assert_eq!(result, bytes);

        join(handle).await;
    }

    #[tokio::test]
    async fn malformed_and_oversized_extended_data_are_rejected_safely() {
        let bytes = metadata(37);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let (malformed, malformed_handle) = spawn_peer(
            hash,
            bytes.clone(),
            Some(4),
            Some(size),
            ServeMode::Malformed(b"not-a-metadata-message".to_vec()),
        )
        .await;
        assert!(
            run_fetch(&[malformed], hash, test_policy(Duration::from_millis(200)))
                .await
                .is_err()
        );
        join(malformed_handle).await;

        let mut oversized = b"d8:msg_typei1e5:piecei0e10:total_sizei16777217ee".to_vec();
        oversized.extend_from_slice(&[0u8; 32]);
        let (oversized, oversized_handle) = spawn_peer(
            hash,
            bytes,
            Some(4),
            Some(size),
            ServeMode::Malformed(oversized),
        )
        .await;
        assert!(
            run_fetch(&[oversized], hash, test_policy(Duration::from_millis(200)))
                .await
                .is_err()
        );
        join(oversized_handle).await;
    }

    #[tokio::test]
    async fn rejects_an_oversized_advertised_metadata_size_and_falls_back() {
        let bytes = metadata(64);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let oversized = (MAX_METADATA_SIZE + 1) as u64;
        let (bad, bad_handle) = spawn_peer(
            hash,
            bytes.clone(),
            Some(4),
            Some(oversized),
            ServeMode::Normal,
        )
        .await;
        let (serving, serving_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Normal).await;

        let result = run_fetch(
            &[bad, serving],
            hash,
            test_policy(Duration::from_millis(200)),
        )
        .await
        .unwrap();
        assert_eq!(result, bytes);

        join(bad_handle).await;
        join(serving_handle).await;
    }

    #[tokio::test]
    async fn empty_endpoints_fail_closed() {
        let bytes = metadata(64);
        let hash = info_hash(&bytes);
        let error = run_fetch(&[], hash, test_policy(Duration::from_millis(200)))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("no peer endpoints"));
    }

    #[tokio::test]
    async fn a_reject_storm_fails_closed_within_the_deadline() {
        let bytes = metadata(64);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let mut endpoints = Vec::new();
        let mut handles = Vec::new();
        for _ in 0..MAX_METADATA_PEERS {
            let (addr, handle) =
                spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Reject).await;
            endpoints.push(addr);
            handles.push(handle);
        }

        let started = Instant::now();
        let result = run_fetch(&endpoints, hash, test_policy(Duration::from_millis(100))).await;
        assert!(result.is_err());
        assert!(started.elapsed() < Duration::from_secs(2));

        for handle in handles {
            join(handle).await;
        }
    }

    #[tokio::test]
    async fn retries_each_piece_at_most_three_times() {
        let bytes = metadata(37);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let (addr, handle) = spawn_peer(
            hash,
            bytes,
            Some(4),
            Some(size),
            ServeMode::RejectCount(counter.clone()),
        )
        .await;

        let result = run_fetch(&[addr], hash, test_policy(Duration::from_millis(200))).await;
        assert!(result.is_err());
        assert_eq!(
            counter.load(std::sync::atomic::Ordering::SeqCst),
            MAX_PIECE_RETRIES + 1
        );

        join(handle).await;
    }

    #[tokio::test]
    async fn only_the_configured_number_of_peers_is_attempted() {
        let bytes = metadata(64);
        let hash = info_hash(&bytes);
        let size = bytes.len() as u64;
        let mut endpoints = Vec::new();
        let mut handles = Vec::new();
        for _ in 0..MAX_METADATA_PEERS {
            let (addr, handle) =
                spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Reject).await;
            endpoints.push(addr);
            handles.push(handle);
        }
        let (serving, serving_handle) =
            spawn_peer(hash, bytes.clone(), Some(4), Some(size), ServeMode::Normal).await;
        endpoints.push(serving);

        let result = run_fetch(&endpoints, hash, test_policy(Duration::from_millis(100))).await;
        assert!(result.is_err());

        for handle in handles {
            join(handle).await;
        }
        drop(serving_handle);
    }
}
