use super::BoxedIo;
use anyhow::{bail, Context, Result};
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use urtorrent_mse::{
    allowed_mask, CryptoMethod, Initiator, Outcome, Rc4Stream, Responder, SkeyIndex,
};
use urtorrent_profile::Rng;

use super::EncryptionMode;

const MAX_MSE_EXCHANGE: usize = 16 * 1024;
const READ_CHUNK: usize = 4096;

struct OsRng;

impl Rng for OsRng {
    fn next_u32(&mut self) -> u32 {
        getrandom::u32().expect("OS CSPRNG unavailable")
    }
}

fn private_key() -> [u8; 20] {
    let mut key = [0u8; 20];
    getrandom::fill(&mut key).expect("OS CSPRNG unavailable");
    key
}

fn allowed(mode: EncryptionMode) -> u32 {
    match mode {
        EncryptionMode::Disable | EncryptionMode::Prefer => allowed_mask(true, true),
        EncryptionMode::Require => allowed_mask(false, true),
    }
}

pub async fn initiate(
    io: BoxedIo,
    info_hash: [u8; 20],
    ia: Vec<u8>,
    mode: EncryptionMode,
    timeout: Duration,
) -> Result<(BoxedIo, CryptoMethod)> {
    if mode == EncryptionMode::Disable {
        bail!("MSE was requested while encryption is disabled");
    }
    let mut rng = OsRng;
    let state = Initiator::new(info_hash, private_key(), ia, allowed(mode), &mut rng);
    let (outcome, io) = run_initiator(state, io, timeout, &mut rng).await?;
    let method = outcome.method;
    Ok((wrap(io, outcome), method))
}

pub async fn respond(
    io: BoxedIo,
    expected: &[[u8; 20]],
    mode: EncryptionMode,
    timeout: Duration,
) -> Result<(BoxedIo, [u8; 20], CryptoMethod)> {
    if mode == EncryptionMode::Disable {
        bail!("MSE was requested while encryption is disabled");
    }
    if expected.is_empty() {
        bail!("MSE responder has no expected swarm key");
    }
    let mut rng = OsRng;
    let mut torrents = SkeyIndex::new();
    for info_hash in expected {
        torrents.insert(*info_hash);
    }
    let state = Responder::new(private_key(), allowed(mode), true);
    let (outcome, io) = run_responder(state, io, &torrents, timeout, &mut rng).await?;
    let info_hash = outcome.info_hash;
    let method = outcome.method;
    Ok((wrap(io, outcome), info_hash, method))
}

async fn run_initiator<R: Rng + Send>(
    mut state: Initiator,
    mut io: BoxedIo,
    timeout: Duration,
    rng: &mut R,
) -> Result<(Outcome, BoxedIo)> {
    let future = async {
        let mut sent = 0usize;
        let mut received = 0usize;
        loop {
            let outbound = state.take_outbound();
            if !outbound.is_empty() {
                sent += outbound.len();
                if sent > MAX_MSE_EXCHANGE {
                    bail!("MSE handshake exceeded the outbound size limit");
                }
                io.write_all(&outbound)
                    .await
                    .context("cannot send the MSE handshake")?;
                io.flush().await.context("cannot flush the MSE handshake")?;
            }
            let mut buf = [0u8; READ_CHUNK];
            let read = io
                .read(&mut buf)
                .await
                .context("cannot read the MSE handshake")?;
            if read == 0 {
                bail!("peer closed during the MSE handshake");
            }
            received += read;
            if received > MAX_MSE_EXCHANGE {
                bail!("MSE handshake exceeded the inbound size limit");
            }
            if let Some(outcome) = state
                .receive(&buf[..read], rng)
                .context("invalid MSE handshake")?
            {
                let outbound = state.take_outbound();
                if !outbound.is_empty() {
                    sent += outbound.len();
                    if sent > MAX_MSE_EXCHANGE {
                        bail!("MSE handshake exceeded the outbound size limit");
                    }
                    io.write_all(&outbound)
                        .await
                        .context("cannot complete the MSE handshake")?;
                    io.flush()
                        .await
                        .context("cannot flush the completed MSE handshake")?;
                }
                return Ok((outcome, io));
            }
        }
    };
    match tokio::time::timeout(timeout, future).await {
        Ok(result) => result,
        Err(_) => bail!("MSE handshake timed out"),
    }
}

async fn run_responder<R: Rng + Send>(
    mut state: Responder,
    mut io: BoxedIo,
    torrents: &SkeyIndex,
    timeout: Duration,
    rng: &mut R,
) -> Result<(Outcome, BoxedIo)> {
    let future = async {
        let mut sent = 0usize;
        let mut received = 0usize;
        loop {
            let outbound = state.take_outbound();
            if !outbound.is_empty() {
                sent += outbound.len();
                if sent > MAX_MSE_EXCHANGE {
                    bail!("MSE handshake exceeded the outbound size limit");
                }
                io.write_all(&outbound)
                    .await
                    .context("cannot send the MSE handshake")?;
                io.flush().await.context("cannot flush the MSE handshake")?;
            }
            let mut buf = [0u8; READ_CHUNK];
            let read = io
                .read(&mut buf)
                .await
                .context("cannot read the MSE handshake")?;
            if read == 0 {
                bail!("peer closed during the MSE handshake");
            }
            received += read;
            if received > MAX_MSE_EXCHANGE {
                bail!("MSE handshake exceeded the inbound size limit");
            }
            if let Some(outcome) = state
                .receive(&buf[..read], torrents, rng)
                .context("invalid MSE handshake")?
            {
                let outbound = state.take_outbound();
                if !outbound.is_empty() {
                    sent += outbound.len();
                    if sent > MAX_MSE_EXCHANGE {
                        bail!("MSE handshake exceeded the outbound size limit");
                    }
                    io.write_all(&outbound)
                        .await
                        .context("cannot complete the MSE handshake")?;
                    io.flush()
                        .await
                        .context("cannot flush the completed MSE handshake")?;
                }
                return Ok((outcome, io));
            }
        }
    };
    match tokio::time::timeout(timeout, future).await {
        Ok(result) => result,
        Err(_) => bail!("MSE handshake timed out"),
    }
}

fn wrap(io: BoxedIo, outcome: Outcome) -> BoxedIo {
    Box::new(EncryptedIo {
        inner: io,
        encrypt: outcome.encrypt,
        decrypt: outcome.decrypt,
        pending: outcome.plaintext,
        pending_pos: 0,
        write_queue: Vec::new(),
        write_pos: 0,
        queued_plain: 0,
    })
}

struct EncryptedIo {
    inner: BoxedIo,
    encrypt: Option<Rc4Stream>,
    decrypt: Option<Rc4Stream>,
    pending: Vec<u8>,
    pending_pos: usize,
    write_queue: Vec<u8>,
    write_pos: usize,
    queued_plain: usize,
}

impl EncryptedIo {
    fn flush_queue(&mut self, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        while self.write_pos < self.write_queue.len() {
            match Pin::new(&mut self.inner).poll_write(cx, &self.write_queue[self.write_pos..]) {
                Poll::Ready(Ok(0)) => {
                    return Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::WriteZero,
                        "MSE stream write returned zero",
                    )))
                }
                Poll::Ready(Ok(written)) => self.write_pos += written,
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => return Poll::Pending,
            }
        }
        self.write_queue.clear();
        self.write_pos = 0;
        Poll::Ready(Ok(()))
    }
}

impl AsyncRead for EncryptedIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.pending_pos < self.pending.len() {
            let available = self.pending.len() - self.pending_pos;
            let take = available.min(buf.remaining());
            buf.put_slice(&self.pending[self.pending_pos..self.pending_pos + take]);
            self.pending_pos += take;
            if self.pending_pos == self.pending.len() {
                self.pending.clear();
                self.pending_pos = 0;
            }
            return Poll::Ready(Ok(()));
        }
        let start = buf.filled().len();
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Ready(Ok(())) => {
                if let Some(decrypt) = self.decrypt.as_mut() {
                    decrypt.apply(&mut buf.filled_mut()[start..]);
                }
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

impl AsyncWrite for EncryptedIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if !self.write_queue.is_empty() {
            return match self.flush_queue(cx) {
                Poll::Ready(Ok(())) => Poll::Ready(Ok(self.queued_plain)),
                Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
                Poll::Pending => Poll::Pending,
            };
        }
        let mut encrypted = buf.to_vec();
        if let Some(encrypt) = self.encrypt.as_mut() {
            encrypt.apply(&mut encrypted);
        }
        self.write_queue = encrypted;
        self.write_pos = 0;
        self.queued_plain = buf.len();
        match self.flush_queue(cx) {
            Poll::Ready(Ok(())) => Poll::Ready(Ok(self.queued_plain)),
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        match self.flush_queue(cx) {
            Poll::Ready(Ok(())) => Pin::new(&mut self.inner).poll_flush(cx),
            other => other,
        }
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.flush_queue(cx) {
            Poll::Ready(Ok(())) => Pin::new(&mut self.inner).poll_shutdown(cx),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const TIMEOUT: Duration = Duration::from_secs(2);

    fn hash(byte: u8) -> [u8; 20] {
        [byte; 20]
    }

    async fn encrypted_pair(
        mode: EncryptionMode,
    ) -> (BoxedIo, BoxedIo, CryptoMethod, CryptoMethod, [u8; 20]) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let info = hash(7);
        let ia = vec![0x13u8; 68];
        let responder =
            tokio::spawn(async move { respond(Box::new(server), &[hash(7)], mode, TIMEOUT).await });
        let (mut client, method) = initiate(Box::new(client), info, ia.clone(), mode, TIMEOUT)
            .await
            .unwrap();
        let (mut server, resolved, server_method) = responder.await.unwrap().unwrap();
        assert_eq!(resolved, info);

        let mut peer_ia = vec![0u8; 68];
        server.read_exact(&mut peer_ia).await.unwrap();
        assert_eq!(peer_ia, ia);

        client.write_all(b"client-payload").await.unwrap();
        let mut got = [0u8; 14];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"client-payload");

        server.write_all(b"server-payload").await.unwrap();
        let mut got = [0u8; 14];
        client.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"server-payload");

        (client, server, method, server_method, info)
    }

    #[tokio::test]
    async fn require_negotiates_rc4_both_ways() {
        let (_, _, method, server_method, _) = encrypted_pair(EncryptionMode::Require).await;
        assert_eq!(method, CryptoMethod::Rc4);
        assert_eq!(server_method, CryptoMethod::Rc4);
    }

    #[tokio::test]
    async fn prefer_negotiates_rc4_when_both_sides_allow_it() {
        let (_, _, method, server_method, _) = encrypted_pair(EncryptionMode::Prefer).await;
        assert_eq!(method, CryptoMethod::Rc4);
        assert_eq!(server_method, CryptoMethod::Rc4);
    }

    #[tokio::test]
    async fn require_fails_closed_when_only_plaintext_is_offered() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let info = hash(3);
        let ia = vec![0x13u8; 68];
        let responder = tokio::spawn(async move {
            let mut rng = OsRng;
            let mut torrents = SkeyIndex::new();
            torrents.insert(hash(3));
            let state = Responder::new(private_key(), allowed_mask(true, false), false);
            run_responder(state, Box::new(server), &torrents, TIMEOUT, &mut rng).await
        });
        let result = initiate(Box::new(client), info, ia, EncryptionMode::Require, TIMEOUT).await;
        assert!(result.is_err());
        let _ = responder.await;
    }

    #[tokio::test]
    async fn garbage_fails_cleanly() {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let info = hash(1);
        let task = tokio::spawn(async move {
            let junk = vec![0xAAu8; 1024];
            let _ = server.write_all(&junk).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        });
        let result = initiate(
            Box::new(client),
            info,
            vec![0x13u8; 68],
            EncryptionMode::Require,
            Duration::from_millis(500),
        )
        .await;
        assert!(result.is_err());
        let _ = task.await;
    }

    #[tokio::test]
    async fn an_idle_peer_times_out() {
        let (client, _server) = tokio::io::duplex(64 * 1024);
        let result = initiate(
            Box::new(client),
            hash(2),
            vec![0x13u8; 68],
            EncryptionMode::Require,
            Duration::from_millis(50),
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn unknown_stream_key_is_rejected() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let responder = tokio::spawn(async move {
            respond(
                Box::new(server),
                &[hash(9)],
                EncryptionMode::Require,
                TIMEOUT,
            )
            .await
        });
        let result = initiate(
            Box::new(client),
            hash(5),
            vec![0x13u8; 68],
            EncryptionMode::Require,
            TIMEOUT,
        )
        .await;
        assert!(result.is_err());
        let _ = responder.await;
    }

    #[test]
    fn private_keys_come_from_the_os_csprng() {
        assert_ne!(private_key(), private_key());
    }
}
