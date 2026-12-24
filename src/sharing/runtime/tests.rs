use super::*;
use crate::archive::{FileEntry, Lock};
use crate::discovery::{pex, Endpoint, Source};
use crate::metainfo::{derive_swarm_key, piece_count};
use crate::sharing::metadata::{decode_message, encode_request, MetadataAssembler};
use crate::sharing::piece::{PieceBitmap, ResumeBitmap};
use crate::sharing::session::{encode_bitfield, SessionConfig};
use crate::sharing::transport::connection::{Connection, Limits};
use crate::sharing::transport::tcp;
use crate::sharing::transport::wire::Message;
use crate::sharing::transport::{EncryptionMode, Protocol, TransportConfig};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::task::JoinHandle;

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "arca-sharing-runtime-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn make_lock(id: &str, target: &str, files: &[(&str, &[u8])], piece_size: u32) -> Lock {
    let mut stream = Vec::new();
    for (_, data) in files {
        stream.extend_from_slice(data);
    }
    let pieces = stream
        .chunks(piece_size as usize)
        .map(|chunk| format!("{:x}", Sha1::digest(chunk)))
        .collect();
    let entries = files
        .iter()
        .map(|(path, data)| FileEntry {
            path: (*path).to_string(),
            size: data.len() as u64,
            sha256: sha256_hex(data),
        })
        .collect();
    Lock {
        id: id.to_string(),
        repo: "demo/tiny".to_string(),
        repo_type: "model".to_string(),
        commit: "abc123".to_string(),
        revision_requested: "main".to_string(),
        downloaded_at: "2026-01-01T00:00:00+01:00".to_string(),
        source_url: String::new(),
        source_revision_url: String::new(),
        target: target.to_string(),
        total_bytes: stream.len() as u64,
        files: entries,
        selection: None,
        repo_meta: None,
        piece_size: Some(piece_size),
        pieces: Some(pieces),
        piece_protocol: Some("v1".to_string()),
        info_dict: None,
    }
}

fn swarm_key(lock: &Lock) -> [u8; 20] {
    *derive_swarm_key(lock).unwrap().as_bytes()
}

fn transport() -> TransportConfig {
    TransportConfig {
        protocol: Protocol::Tcp,
        encryption: EncryptionMode::Disable,
        connect_timeout: Duration::from_secs(2),
        encryption_timeout: Duration::from_secs(2),
        handshake_timeout: Duration::from_secs(2),
        limits: Limits::default(),
    }
}

fn connector() -> crate::sharing::transport::Connector {
    crate::sharing::transport::Connector::new(transport(), None)
}

fn session_config(block_size: u32) -> SessionConfig {
    SessionConfig {
        block_size,
        max_peers: 4,
        upload_slots: 4,
        optimistic_slots: 1,
        max_requests_per_peer: 16,
        max_requests_global: 64,
        ..SessionConfig::default()
    }
}

fn limits() -> RuntimeLimits {
    RuntimeLimits {
        tick_interval: Duration::from_millis(20),
        discovery_refresh: Duration::from_secs(60),
        ..RuntimeLimits::default()
    }
}

#[test]
fn runtime_global_limits_are_wired_from_limits() {
    let runtime = SharingRuntime::new(RuntimeLimits {
        global_max_connections: 9,
        global_connection_rate_per_sec: 5,
        ..limits()
    });
    let snapshot = runtime.global_limits();
    assert_eq!(snapshot.active_connections, 0);
    assert_eq!(snapshot.max_connections, 9);
    assert_eq!(snapshot.connection_rate_per_sec, 5);
    assert_eq!(snapshot.connection_attempts, 0);
    assert_eq!(snapshot.rejected_concurrency, 0);
    assert_eq!(snapshot.rejected_rate, 0);
}

fn endpoint_source(addr: Option<std::net::SocketAddr>) -> Box<dyn EndpointSource> {
    match addr {
        Some(addr) => Box::new(StaticEndpoints::new(vec![Endpoint::new(
            addr,
            Source::Static,
        )])),
        None => Box::new(StaticEndpoints::empty()),
    }
}

fn lock_path(root: &Path, id: &str) -> PathBuf {
    root.join("00_meta")
        .join("locks")
        .join(format!("{id}.json"))
}

async fn serve_fixture(
    data: Vec<u8>,
    key: [u8; 20],
    piece_size: u32,
    limit_requests: Option<usize>,
    corrupt: bool,
) -> (std::net::SocketAddr, JoinHandle<()>) {
    let listener = tcp::Listener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut connection =
            Connection::inbound_plain(Box::new(stream), &[key], [9u8; 20], Limits::default())
                .await
                .unwrap();
        let pieces = piece_count(data.len() as u64, piece_size);
        let mut bitmap = PieceBitmap::new(pieces).unwrap();
        for index in 0..pieces {
            bitmap.set(index).unwrap();
        }
        connection
            .send(&Message::Bitfield {
                bits: encode_bitfield(&bitmap),
            })
            .await
            .unwrap();
        connection.send(&Message::Unchoke).await.unwrap();
        let mut served = 0usize;
        loop {
            match connection.recv().await {
                Ok(Message::Request {
                    index,
                    begin,
                    length,
                }) => {
                    if limit_requests.map(|limit| served >= limit).unwrap_or(false) {
                        break;
                    }
                    let start = index as usize * piece_size as usize + begin as usize;
                    let end = start + length as usize;
                    let block = if corrupt {
                        vec![0xffu8; length as usize]
                    } else {
                        data[start..end].to_vec()
                    };
                    if connection
                        .send(&Message::Piece {
                            index,
                            begin,
                            block,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                    served += 1;
                    if limit_requests.map(|limit| served >= limit).unwrap_or(false) {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        connection.close().await;
    });
    (addr, handle)
}

/// Accepts one peer and immediately sends a bitfield whose length does not
/// match the piece count. A well-behaved session drops this peer and keeps
/// downloading from the others.
async fn serve_malformed_bitfield(key: [u8; 20]) -> (std::net::SocketAddr, JoinHandle<()>) {
    let listener = tcp::Listener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut connection =
            Connection::inbound_plain(Box::new(stream), &[key], [8u8; 20], Limits::default())
                .await
                .unwrap();
        connection
            .send(&Message::Bitfield {
                bits: vec![0xff, 0xff],
            })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        connection.close().await;
    });
    (addr, handle)
}

async fn wait_for_piece(state: &Path, id: &str, key: &[u8; 20], piece: u64) -> bool {
    for _ in 0..500 {
        if let Ok(Some(bitmap)) = ResumeBitmap::load(state, id, key) {
            if bitmap.is_present(piece) {
                return true;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test]
async fn full_download_from_fixture_then_writes_lock() {
    let root = temp_root("full-download");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"0123456789abcdef".to_vec();
    let lock = make_lock("demo", "01_modelli/demo", &[("f", &data)], 2);
    let key = swarm_key(&lock);
    let (addr, fixture) = serve_fixture(data.clone(), key, 2, None, false).await;

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock: lock.clone(),
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(Some(addr)),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome,
        SessionOutcome::Completed {
            pieces: 8,
            bytes: 16,
            lock_written: true,
        }
    );
    assert_eq!(std::fs::read(root.join("01_modelli/demo/f")).unwrap(), data);
    let stored = Lock::load(&root, "demo").unwrap().unwrap();
    assert_eq!(stored.piece_size, Some(2));
    assert_eq!(stored.pieces, lock.pieces);
    assert!(!crate::sharing::piece::bitmap::incomplete_path(&state, "demo", &key).exists());
    fixture.await.unwrap();
}

#[tokio::test]
async fn malformed_bitfield_drops_only_the_offending_peer() {
    let root = temp_root("peer-fault-bitfield");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"0123456789abcdef".to_vec();
    let lock = make_lock("demo", "01_modelli/demo", &[("f", &data)], 2);
    let key = swarm_key(&lock);
    let (bad_addr, bad) = serve_malformed_bitfield(key).await;
    let (good_addr, good) = serve_fixture(data.clone(), key, 2, None, false).await;

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: Box::new(StaticEndpoints::new(vec![
                Endpoint::new(bad_addr, Source::Static),
                Endpoint::new(good_addr, Source::Static),
            ])),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome,
        SessionOutcome::Completed {
            pieces: 8,
            bytes: 16,
            lock_written: true,
        },
        "a malformed peer must not fail the whole session"
    );
    assert!(runtime.stats().malformed_messages >= 1);
    assert_eq!(std::fs::read(root.join("01_modelli/demo/f")).unwrap(), data);
    let _ = bad.await;
    good.await.unwrap();
}

#[tokio::test]
async fn download_requires_opt_in() {
    let root = temp_root("opt-in");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcdef";
    let lock = make_lock("demo", "01_modelli/demo", &[("f", data)], 2);
    let runtime = SharingRuntime::new(limits());
    let result = runtime.start_download(SessionRequest {
        trust: None,
        root: root.clone(),
        lock,
        state_dir: state,
        connector: connector(),
        listener: None,
        local_peer_id: [2u8; 20],
        endpoints: endpoint_source(None),
        session: session_config(2),
        read_only: false,
    });
    assert!(result.is_err());
    assert!(!lock_path(&root, "demo").exists());
    assert!(!root.join("01_modelli/demo/.incomplete").exists());
}

#[tokio::test]
async fn disk_budget_refuses_download_without_writing() {
    let root = temp_root("disk-full");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcdef";
    let lock = make_lock("demo", "01_modelli/demo", &[("f", data)], 2);
    let runtime = SharingRuntime::new(RuntimeLimits {
        disk_budget_bytes: Some(1),
        ..limits()
    });
    runtime.opt_in("demo");
    let result = runtime.start_download(SessionRequest {
        trust: None,
        root: root.clone(),
        lock,
        state_dir: state,
        connector: connector(),
        listener: None,
        local_peer_id: [2u8; 20],
        endpoints: endpoint_source(None),
        session: session_config(2),
        read_only: false,
    });
    assert!(result.is_err());
    assert!(!lock_path(&root, "demo").exists());
    assert!(!root.join("01_modelli/demo/.incomplete").exists());
}

#[tokio::test]
async fn pause_and_cancel_keep_partial_state_without_a_lock() {
    let root = temp_root("pause-cancel");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcdef";
    let lock = make_lock("demo", "01_modelli/demo", &[("f", data)], 2);
    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");

    let paused = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock: lock.clone(),
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(None),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    paused.pause().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(10), paused.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Paused);
    let key = crate::metainfo::derive_swarm_key(&lock).unwrap();
    assert!(
        crate::sharing::piece::bitmap::incomplete_path(&state, "demo", key.as_bytes()).exists()
    );
    assert!(!root.join("01_modelli/demo/.incomplete").exists());
    assert!(!lock_path(&root, "demo").exists());

    let cancelled = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state,
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(None),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    cancelled.cancel().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(10), cancelled.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Cancelled);
    assert!(!lock_path(&root, "demo").exists());
}

#[tokio::test]
async fn restart_resumes_from_the_bitmap_and_completes() {
    let root = temp_root("resume");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"01234567".to_vec();
    let lock = make_lock("demo", "01_modelli/demo", &[("f", &data)], 2);
    let key = swarm_key(&lock);
    let (first_addr, first) = serve_fixture(data.clone(), key, 2, Some(1), false).await;

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock: lock.clone(),
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(Some(first_addr)),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    assert!(wait_for_piece(&state, "demo", &key, 0).await);
    handle.pause().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(10), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Paused);
    first.await.unwrap();
    assert!(!lock_path(&root, "demo").exists());
    assert_eq!(
        std::fs::read(root.join("01_modelli/demo/f")).unwrap(),
        b"01".to_vec()
    );

    let (second_addr, second) = serve_fixture(data.clone(), key, 2, None, false).await;
    let resumed = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state,
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(Some(second_addr)),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(15), resumed.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome,
        SessionOutcome::Completed {
            pieces: 4,
            bytes: 8,
            lock_written: true,
        }
    );
    assert_eq!(std::fs::read(root.join("01_modelli/demo/f")).unwrap(), data);
    assert!(lock_path(&root, "demo").exists());
    second.await.unwrap();
}

async fn run_seed_case(name: &str, read_only: bool) {
    let root = temp_root(name);
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcdef".to_vec();
    let lock = make_lock("demo", "01_modelli/demo", &[("f", &data)], 2);
    let key = swarm_key(&lock);
    let item_root = root.join("01_modelli/demo");
    std::fs::create_dir_all(&item_root).unwrap();
    std::fs::write(item_root.join("f"), &data).unwrap();
    lock.write_lock_only(&root).unwrap();
    let lock_bytes = std::fs::read(lock_path(&root, "demo")).unwrap();
    let info = crate::metainfo::info_dict_bytes(&lock).unwrap();

    let listeners = crate::sharing::transport::Listeners::bind(
        &transport(),
        Some("127.0.0.1:0".parse().unwrap()),
        None,
    )
    .await
    .unwrap();
    let addr = listeners.tcp_addr().unwrap();

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_seed(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state,
            connector: connector(),
            listener: Some(listeners),
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(None),
            session: session_config(2),
            read_only,
        })
        .unwrap();

    let mut client = connector().connect(addr, key, [3u8; 20]).await.unwrap();
    let client_metadata_id = 7u8;
    let handshake =
        pex::encode_extension_handshake_full(None, Some(client_metadata_id), None).unwrap();
    client
        .send(&Message::Extended {
            extended_id: pex::EXTENSION_HANDSHAKE_ID,
            payload: handshake,
        })
        .await
        .unwrap();

    let mut server_metadata_id = None;
    let mut metadata_size = None;
    for _ in 0..50 {
        let message = tokio::time::timeout(Duration::from_secs(1), client.recv())
            .await
            .unwrap()
            .unwrap();
        if let Message::Extended {
            extended_id,
            payload,
        } = message
        {
            if extended_id == pex::EXTENSION_HANDSHAKE_ID {
                let handshake = pex::decode_extension_handshake(&payload).unwrap();
                server_metadata_id = handshake.ut_metadata;
                metadata_size = handshake.metadata_size;
                break;
            }
        }
    }
    let server_metadata_id = server_metadata_id.expect("seed advertises ut_metadata");
    assert_eq!(metadata_size, Some(info.len() as u64));

    let mut assembler = MetadataAssembler::new(info.len()).unwrap();
    for piece in 0..assembler.piece_count() as u32 {
        let payload = encode_request(piece).unwrap();
        client
            .send(&Message::Extended {
                extended_id: server_metadata_id,
                payload,
            })
            .await
            .unwrap();
    }
    while !assembler.is_complete() {
        let message = tokio::time::timeout(Duration::from_secs(1), client.recv())
            .await
            .unwrap()
            .unwrap();
        if let Message::Extended {
            extended_id,
            payload,
        } = message
        {
            if extended_id == client_metadata_id {
                let message = decode_message(&payload).unwrap();
                assembler.insert_message(&message).unwrap();
            }
        }
    }
    assert_eq!(assembler.finalize(&key).unwrap(), info);

    client.send(&Message::Interested).await.unwrap();
    let mut unchoked = false;
    for _ in 0..50 {
        let message = tokio::time::timeout(Duration::from_secs(1), client.recv())
            .await
            .unwrap()
            .unwrap();
        if message == Message::Unchoke {
            unchoked = true;
            break;
        }
    }
    assert!(unchoked);
    client
        .send(&Message::Request {
            index: 0,
            begin: 0,
            length: 2,
        })
        .await
        .unwrap();
    let piece = tokio::time::timeout(Duration::from_secs(1), client.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        piece,
        Message::Piece {
            index: 0,
            begin: 0,
            block: b"ab".to_vec(),
        }
    );
    handle.stop().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(2), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Stopped);
    assert_eq!(std::fs::read(item_root.join("f")).unwrap(), data);
    assert_eq!(std::fs::read(lock_path(&root, "demo")).unwrap(), lock_bytes);
    assert!(!item_root.join(".incomplete").exists());
}

#[tokio::test]
async fn seeding_only_serves_verified_pieces() {
    run_seed_case("seed", false).await;
}

#[tokio::test]
async fn read_only_volume_seeds_without_writing() {
    run_seed_case("seed-read-only", true).await;
}

#[tokio::test]
async fn serving_refuses_a_missing_piece_and_serves_a_present_one() {
    let root = temp_root("serving");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcd";
    let lock = make_lock("demo", "01_modelli/demo", &[("f", data)], 2);
    let key = swarm_key(&lock);
    let item_root = root.join("01_modelli/demo");
    std::fs::create_dir_all(&item_root).unwrap();
    std::fs::write(item_root.join("f"), b"ab").unwrap();
    let mut resume = ResumeBitmap::new("demo", key, 2, 2).unwrap();
    resume.set_present(0).unwrap();
    resume.save(&state).unwrap();

    let listeners = crate::sharing::transport::Listeners::bind(
        &transport(),
        Some("127.0.0.1:0".parse().unwrap()),
        None,
    )
    .await
    .unwrap();
    let addr = listeners.tcp_addr().unwrap();
    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state,
            connector: connector(),
            listener: Some(listeners),
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(None),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();

    let mut client = connector().connect(addr, key, [3u8; 20]).await.unwrap();
    client.send(&Message::Interested).await.unwrap();
    let mut unchoked = false;
    for _ in 0..50 {
        let message = tokio::time::timeout(Duration::from_secs(1), client.recv())
            .await
            .unwrap()
            .unwrap();
        if message == Message::Unchoke {
            unchoked = true;
            break;
        }
    }
    assert!(unchoked);
    client
        .send(&Message::Request {
            index: 0,
            begin: 0,
            length: 2,
        })
        .await
        .unwrap();
    let piece = tokio::time::timeout(Duration::from_secs(1), client.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        piece,
        Message::Piece {
            index: 0,
            begin: 0,
            block: b"ab".to_vec(),
        }
    );
    client
        .send(&Message::Request {
            index: 1,
            begin: 0,
            length: 2,
        })
        .await
        .unwrap();
    let refused = tokio::time::timeout(Duration::from_secs(1), client.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(refused, Message::Choke);
    handle.stop().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(2), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Stopped);
    assert!(!lock_path(&root, "demo").exists());
}

#[tokio::test]
async fn storage_write_failure_stops_without_a_lock() {
    let root = temp_root("write-failure");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcd".to_vec();
    let lock = make_lock("demo", "01_modelli/demo", &[("f", &data)], 2);
    let key = swarm_key(&lock);
    let item_root = root.join("01_modelli/demo");
    std::fs::create_dir_all(item_root.join("f")).unwrap();
    let (addr, fixture) = serve_fixture(data, key, 2, None, false).await;

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state,
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(Some(addr)),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(outcome, SessionOutcome::Failed { .. }));
    assert!(!lock_path(&root, "demo").exists());
    let _ = fixture.await;
}

#[tokio::test]
async fn unverified_blocks_are_never_written_or_locked() {
    let root = temp_root("unverified");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcd".to_vec();
    let lock = make_lock("demo", "01_modelli/demo", &[("f", &data)], 2);
    let key = swarm_key(&lock);
    let (addr, fixture) = serve_fixture(data.clone(), key, 2, Some(1), true).await;

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(Some(addr)),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    fixture.await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    handle.pause().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(2), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Paused);
    assert!(!root.join("01_modelli/demo/f").exists());
    assert!(!lock_path(&root, "demo").exists());
    assert!(ResumeBitmap::load(&state, "demo", &key).unwrap().is_none());
    assert!(runtime.stats().verification_failures > 0);
}

#[tokio::test]
async fn conflicting_sessions_are_refused() {
    let root = temp_root("conflict");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcdef";
    let lock = make_lock("demo", "01_modelli/demo", &[("f", data)], 2);
    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let first = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock: lock.clone(),
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(None),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    let second = runtime.start_download(SessionRequest {
        trust: None,
        root: root.clone(),
        lock,
        state_dir: state,
        connector: connector(),
        listener: None,
        local_peer_id: [2u8; 20],
        endpoints: endpoint_source(None),
        session: session_config(2),
        read_only: false,
    });
    assert!(second.is_err());
    first.stop().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(2), first.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Stopped);
    assert_eq!(runtime.active_sessions(), 0);
}

struct SlowEndpoints {
    delay: Duration,
}

#[async_trait::async_trait]
impl EndpointSource for SlowEndpoints {
    async fn endpoints(
        &self,
        _swarm_key: &[u8; 20],
    ) -> anyhow::Result<Vec<crate::discovery::Endpoint>> {
        tokio::time::sleep(self.delay).await;
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn slow_discovery_does_not_block_pause_or_cancel() {
    let root = temp_root("slow-discovery");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcdef";
    let lock = make_lock("demo", "01_modelli/demo", &[("f", data)], 2);
    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state,
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: Box::new(SlowEndpoints {
                delay: Duration::from_secs(3),
            }),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let started = std::time::Instant::now();
    handle.pause().unwrap();
    let outcome = tokio::time::timeout(Duration::from_millis(750), handle.wait())
        .await
        .expect("pause must not wait for the discovery lookup")
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Paused);
    assert!(started.elapsed() < Duration::from_millis(750));
    assert!(!lock_path(&root, "demo").exists());
}

#[tokio::test]
async fn oversized_peer_message_is_rejected_without_corrupting_state() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let root = temp_root("oversized");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"abcdef";
    let lock = make_lock("demo", "01_modelli/demo", &[("f", data)], 2);
    let listener = tcp::Listener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let fixture = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut handshake = [0u8; 68];
        stream.read_exact(&mut handshake).await.unwrap();
        let reply = crate::sharing::transport::wire::encode_handshake(
            &handshake[28..48].try_into().unwrap(),
            &[9u8; 20],
        );
        stream.write_all(&reply).await.unwrap();
        // Frame length far above the transport cap.
        stream.write_all(&u32::MAX.to_be_bytes()).await.unwrap();
        stream.write_all(&[0u8; 64]).await.unwrap();
        let _ = stream.flush().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    });

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: None,
            root: root.clone(),
            lock,
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(Some(addr)),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let stats = runtime.stats();
    assert!(stats.receive_errors > 0 || stats.malformed_messages > 0);
    handle.stop().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(2), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Stopped);
    assert!(!lock_path(&root, "demo").exists());
    assert!(!root.join("01_modelli/demo/f").exists());
    let _ = fixture.await;
}

#[derive(serde::Serialize)]
struct FixtureInfo {
    name: String,
    #[serde(rename = "piece length")]
    piece_length: u32,
    #[serde(serialize_with = "fixture_binary")]
    pieces: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    length: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<Vec<FixtureFile>>,
}

#[derive(serde::Serialize)]
struct FixtureFile {
    length: u64,
    path: Vec<String>,
}

fn fixture_binary<S>(value: &[u8], serializer: S) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_bytes(value)
}

fn fixture_pieces(stream: &[u8], piece_size: u32) -> Vec<u8> {
    stream
        .chunks(piece_size as usize)
        .flat_map(|chunk| Sha1::digest(chunk).to_vec())
        .collect()
}

fn fixture_single_metadata(name: &str, data: &[u8], piece_size: u32) -> Vec<u8> {
    serde_bencode::to_bytes(&FixtureInfo {
        name: name.to_string(),
        piece_length: piece_size,
        pieces: fixture_pieces(data, piece_size),
        length: Some(data.len() as u64),
        files: None,
    })
    .unwrap()
}

fn fixture_multi_metadata(name: &str, files: &[(&str, &[u8])], piece_size: u32) -> Vec<u8> {
    let mut stream = Vec::new();
    for (_, data) in files {
        stream.extend_from_slice(data);
    }
    serde_bencode::to_bytes(&FixtureInfo {
        name: name.to_string(),
        piece_length: piece_size,
        pieces: fixture_pieces(&stream, piece_size),
        length: None,
        files: Some(
            files
                .iter()
                .map(|(path, data)| FixtureFile {
                    length: data.len() as u64,
                    path: path.split('/').map(str::to_string).collect(),
                })
                .collect(),
        ),
    })
    .unwrap()
}

fn provisional_request(
    root: &Path,
    state: &Path,
    id: &str,
    target: &str,
    item: crate::sharing::metadata::ProvisionalItem,
    addr: std::net::SocketAddr,
    session: SessionConfig,
) -> ProvisionalSessionRequest {
    ProvisionalSessionRequest {
        trust: None,
        root: root.to_path_buf(),
        state_dir: state.to_path_buf(),
        connector: connector(),
        listener: None,
        local_peer_id: [2u8; 20],
        endpoints: endpoint_source(Some(addr)),
        session,
        read_only: false,
        id: id.to_string(),
        target: target.to_string(),
        item,
    }
}

#[tokio::test]
async fn metadata_download_completes_and_writes_hashes_and_piece_fields() {
    let root = temp_root("metadata-single");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"0123456789abcdef".to_vec();
    let metadata = fixture_single_metadata("f", &data, 2);
    let key: [u8; 20] = Sha1::digest(&metadata).into();
    let item = crate::sharing::metadata::parse_info_dict(&metadata, key).unwrap();
    let (addr, fixture) = serve_fixture(data.clone(), key, 2, None, false).await;

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_metadata_download(provisional_request(
            &root,
            &state,
            "demo",
            "01_modelli/demo",
            item.clone(),
            addr,
            session_config(2),
        ))
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome,
        SessionOutcome::Completed {
            pieces: 8,
            bytes: 16,
            lock_written: true,
        }
    );
    let item_root = root.join("01_modelli/demo");
    assert_eq!(std::fs::read(item_root.join("f")).unwrap(), data);
    assert!(!item_root.join(".incomplete").exists());

    let stored = Lock::load(&root, "demo").unwrap().unwrap();
    assert_eq!(stored.piece_size, Some(2));
    assert_eq!(stored.pieces, Some(item.pieces.clone()));
    assert_eq!(stored.piece_protocol.as_deref(), Some("v1"));
    assert_eq!(stored.files[0].sha256, sha256_hex(&data));
    // The completion lock keeps the exact info dictionary received from the
    // swarm, so a later seed announces the same infohash. The fixture uses a
    // single-file layout that differs from the canonical multi-file encoding.
    assert_eq!(
        stored.info_dict.as_deref(),
        Some(hex::encode(&metadata).as_str())
    );
    assert_eq!(crate::metainfo::info_dict_bytes(&stored).unwrap(), metadata);
    assert_eq!(swarm_key(&stored), key);
    fixture.await.unwrap();
}

#[tokio::test]
async fn metadata_download_hashes_each_file_in_layout_order() {
    let root = temp_root("metadata-multi");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let files: &[(&str, &[u8])] = &[("z/b.txt", b"ab"), ("a.txt", b"cde")];
    let stream = b"abcde".to_vec();
    let metadata = fixture_multi_metadata("bundle", files, 3);
    let key: [u8; 20] = Sha1::digest(&metadata).into();
    let item = crate::sharing::metadata::parse_info_dict(&metadata, key).unwrap();
    let (addr, fixture) = serve_fixture(stream, key, 3, None, false).await;

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_metadata_download(provisional_request(
            &root,
            &state,
            "demo",
            "01_modelli/demo",
            item.clone(),
            addr,
            session_config(3),
        ))
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome,
        SessionOutcome::Completed {
            pieces: 2,
            bytes: 5,
            lock_written: true,
        }
    );
    let item_root = root.join("01_modelli/demo");
    assert_eq!(std::fs::read(item_root.join("z/b.txt")).unwrap(), b"ab");
    assert_eq!(std::fs::read(item_root.join("a.txt")).unwrap(), b"cde");

    let stored = Lock::load(&root, "demo").unwrap().unwrap();
    assert_eq!(stored.files.len(), 2);
    assert_eq!(stored.files[0].path, "z/b.txt");
    assert_eq!(stored.files[0].sha256, sha256_hex(b"ab"));
    assert_eq!(stored.files[1].path, "a.txt");
    assert_eq!(stored.files[1].sha256, sha256_hex(b"cde"));
    assert_eq!(stored.pieces, Some(item.pieces.clone()));
    fixture.await.unwrap();
}

#[tokio::test]
async fn interrupted_metadata_download_leaves_no_lock_and_resumes() {
    let root = temp_root("metadata-resume");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"01234567".to_vec();
    let metadata = fixture_single_metadata("f", &data, 2);
    let key: [u8; 20] = Sha1::digest(&metadata).into();
    let item = crate::sharing::metadata::parse_info_dict(&metadata, key).unwrap();
    let provisional = item.provisional_lock("demo", "01_modelli/demo");
    let (first_addr, first) = serve_fixture(data.clone(), key, 2, Some(1), false).await;

    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_metadata_download(provisional_request(
            &root,
            &state,
            "demo",
            "01_modelli/demo",
            item.clone(),
            first_addr,
            session_config(2),
        ))
        .unwrap();
    assert!(wait_for_piece(&state, "demo", &key, 0).await);
    handle.pause().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(2), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, SessionOutcome::Paused);
    first.await.unwrap();

    assert!(!lock_path(&root, "demo").exists());
    assert!(
        crate::sharing::piece::bitmap::incomplete_path(&state, "demo", &key).exists(),
        "the partial marker must live in the state directory"
    );
    assert!(!root.join("01_modelli/demo/.incomplete").exists());
    assert!(matches!(
        crate::metainfo::verify_files(&root, &provisional),
        Err(crate::metainfo::MetainfoError::MissingSha256(_))
    ));
    assert_eq!(
        std::fs::read(root.join("01_modelli/demo/f")).unwrap(),
        b"01".to_vec()
    );

    let (second_addr, second) = serve_fixture(data.clone(), key, 2, None, false).await;
    let resumed = runtime
        .start_metadata_download(provisional_request(
            &root,
            &state,
            "demo",
            "01_modelli/demo",
            item.clone(),
            second_addr,
            session_config(2),
        ))
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), resumed.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome,
        SessionOutcome::Completed {
            pieces: 4,
            bytes: 8,
            lock_written: true,
        }
    );
    assert_eq!(std::fs::read(root.join("01_modelli/demo/f")).unwrap(), data);
    let stored = Lock::load(&root, "demo").unwrap().unwrap();
    assert_eq!(stored.files[0].sha256, sha256_hex(&data));
    assert!(!crate::sharing::piece::bitmap::incomplete_path(&state, "demo", &key).exists());
    assert!(!root.join("01_modelli/demo/.incomplete").exists());
    assert_eq!(runtime.stats().bytes_downloaded, 8);
    second.await.unwrap();
}

fn strict_trust_context(name: &str, state_dir: &Path) -> crate::trust::TrustContext {
    let base = temp_root(name);
    std::fs::create_dir_all(base.join("data")).unwrap();
    let path = base.join("arca.toml");
    std::fs::write(
        &path,
        "[[volumes]]\nid = \"main\"\nroot = \"data\"\n\n[admin]\nstate_dir = \"state\"\n\n[trust]\nmode = \"strict\"\n",
    )
    .unwrap();
    crate::trust::test_support::write_keys_file(
        &base.join("trust-keys.toml"),
        &["seeding", "runner", "import"],
    );
    let config = crate::config::Config::load(&path).unwrap();
    let policy = crate::trust::TrustPolicy::from_config(&config).unwrap();
    crate::trust::TrustContext {
        policy,
        state_dir: state_dir.to_path_buf(),
        volume_read_only: false,
    }
}

#[tokio::test]
async fn strict_completed_download_requires_trust_before_writing_the_lock() {
    let root = temp_root("trust-download-unsigned");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"0123456789abcdef".to_vec();
    let lock = make_lock("demo", "01_modelli/demo", &[("f", &data)], 2);
    let key = swarm_key(&lock);
    let (addr, fixture) = serve_fixture(data.clone(), key, 2, None, false).await;
    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: Some(strict_trust_context("trust-config-unsigned", &state)),
            root: root.clone(),
            lock,
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(Some(addr)),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .unwrap()
        .unwrap();
    match outcome {
        SessionOutcome::Failed { reason } => {
            assert!(reason.contains("trust policy denied import"), "{reason}");
            assert!(reason.contains("unsigned"), "{reason}");
        }
        other => panic!("expected failed outcome, got {other:?}"),
    }
    assert!(!lock_path(&root, "demo").exists());
    assert!(std::fs::read(root.join("01_modelli/demo/f")).unwrap() == data);
    let events = crate::trust::audit_events(&state).unwrap();
    assert!(events.iter().any(|event| event.action == "denied"));
    fixture.await.unwrap();
}

#[tokio::test]
async fn strict_completed_download_accepts_a_trusted_sidecar() {
    let root = temp_root("trust-download-signed");
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let data = b"0123456789abcdef".to_vec();
    let lock = make_lock("demo", "01_modelli/demo", &[("f", &data)], 2);
    let content = crate::trust::content_root::from_entries(&lock.files).unwrap();
    let sidecar = crate::trust::build_lock_sidecar(
        &lock,
        &content,
        crate::trust::test_support::test_key(),
        None,
        "2026-12-24T00:00:00Z",
    )
    .unwrap();
    crate::trust::write_lock_sidecar(&root, true, &sidecar).unwrap();
    let key = swarm_key(&lock);
    let (addr, fixture) = serve_fixture(data.clone(), key, 2, None, false).await;
    let runtime = SharingRuntime::new(limits());
    runtime.opt_in("demo");
    let handle = runtime
        .start_download(SessionRequest {
            trust: Some(strict_trust_context("trust-config-signed", &state)),
            root: root.clone(),
            lock,
            state_dir: state.clone(),
            connector: connector(),
            listener: None,
            local_peer_id: [2u8; 20],
            endpoints: endpoint_source(Some(addr)),
            session: session_config(2),
            read_only: false,
        })
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome,
        SessionOutcome::Completed {
            pieces: 8,
            bytes: 16,
            lock_written: true,
        }
    );
    assert!(lock_path(&root, "demo").exists());
    assert_eq!(std::fs::read(root.join("01_modelli/demo/f")).unwrap(), data);
    fixture.await.unwrap();
}
