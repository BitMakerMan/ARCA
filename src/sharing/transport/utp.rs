use anyhow::{anyhow, bail, Context, Result};
use librqbit_utp::{SocketOpts, UtpSocket, UtpSocketUdp, UtpSocketUdpOpts, UtpStream};
use std::net::SocketAddr;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const MAX_STREAMS: usize = 64;
const RX_BUFFER: usize = 256 * 1024;
const TX_BUFFER_INITIAL: usize = 64 * 1024;
const TX_BUFFER_MAX: usize = 512 * 1024;
const INACTIVITY: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct UtpTransport {
    inner: Arc<Inner>,
}

/// The upstream uTP socket keeps a dispatcher task alive through an `Arc` cycle.
/// Dropping the last handle therefore has to cancel the token explicitly,
/// otherwise the UDP port stays bound until the process exits and a restarted
/// sharing session cannot listen on the configured port again.
struct Inner {
    socket: Arc<UtpSocketUdp>,
    cancellation: CancellationToken,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

impl UtpTransport {
    pub async fn bind(addr: SocketAddr) -> Result<Self> {
        let cancellation = CancellationToken::new();
        let opts = SocketOpts {
            cancellation_token: cancellation.clone(),
            vsock_rx_bufsize_bytes: NonZeroUsize::new(RX_BUFFER),
            vsock_tx_bufsize_bytes_initial: NonZeroUsize::new(TX_BUFFER_INITIAL),
            vsock_tx_bufsize_bytes_max: NonZeroUsize::new(TX_BUFFER_MAX),
            max_live_vsocks: NonZeroUsize::new(MAX_STREAMS),
            remote_inactivity_timeout: Some(INACTIVITY),
            ..SocketOpts::default()
        };
        let socket = UtpSocket::new_udp_with_opts(addr, opts, UtpSocketUdpOpts::default())
            .await
            .map_err(|error| anyhow!("cannot bind the uTP socket on {addr}: {error}"))?;
        Ok(Self {
            inner: Arc::new(Inner {
                socket,
                cancellation,
            }),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.inner.socket.bind_addr()
    }

    pub async fn connect(&self, addr: SocketAddr, timeout: Duration) -> Result<UtpStream> {
        match tokio::time::timeout(timeout, self.inner.socket.connect(addr)).await {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(error)) => Err(anyhow!("cannot open a uTP connection to {addr}: {error}")),
            Err(_) => bail!("uTP connection to {addr} timed out"),
        }
    }

    pub async fn accept(&self) -> Result<(UtpStream, SocketAddr)> {
        let stream = self
            .inner
            .socket
            .accept()
            .await
            .context("cannot accept a uTP connection")?;
        let addr = stream.remote_addr();
        Ok((stream, addr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn dropping_the_transport_releases_the_udp_port() {
        let first = UtpTransport::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = first.local_addr();
        drop(first);
        let mut last_error = None;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            match UtpTransport::bind(addr).await {
                Ok(second) => {
                    drop(second);
                    return;
                }
                Err(error) => last_error = Some(error),
            }
        }
        panic!("uTP port was not released after drop: {last_error:?}");
    }

    #[tokio::test]
    async fn loopback_utp_stream_round_trip() {
        let server = UtpTransport::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = server.local_addr();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let server_task = tokio::spawn(async move {
            let accepted = tokio::time::timeout(Duration::from_secs(5), server.accept()).await;
            let (mut stream, _) = accepted.unwrap().unwrap();
            let mut buf = [0u8; 4];
            stream.read_exact(&mut buf).await.unwrap();
            stream.write_all(&buf).await.unwrap();
            // Keep the dispatcher alive until the client has consumed the echo:
            // dropping the transport cancels the dispatcher and discards any
            // data that has not reached the wire yet.
            let _ = done_rx.await;
        });
        let client = UtpTransport::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let mut stream = client.connect(addr, Duration::from_secs(5)).await.unwrap();
        stream.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf, b"ping");
        let _ = done_tx.send(());
        server_task.await.unwrap();
    }
}
