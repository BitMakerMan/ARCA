use anyhow::{anyhow, bail, Context, Result};
use librqbit_utp::{SocketOpts, UtpSocket, UtpSocketUdp, UtpSocketUdpOpts, UtpStream};
use std::net::SocketAddr;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

const MAX_STREAMS: usize = 64;
const RX_BUFFER: usize = 256 * 1024;
const TX_BUFFER_INITIAL: usize = 64 * 1024;
const TX_BUFFER_MAX: usize = 512 * 1024;
const INACTIVITY: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct UtpTransport {
    socket: Arc<UtpSocketUdp>,
}

impl UtpTransport {
    pub async fn bind(addr: SocketAddr) -> Result<Self> {
        let opts = SocketOpts {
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
        Ok(Self { socket })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.socket.bind_addr()
    }

    pub async fn connect(&self, addr: SocketAddr, timeout: Duration) -> Result<UtpStream> {
        match tokio::time::timeout(timeout, self.socket.connect(addr)).await {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(error)) => Err(anyhow!("cannot open a uTP connection to {addr}: {error}")),
            Err(_) => bail!("uTP connection to {addr} timed out"),
        }
    }

    pub async fn accept(&self) -> Result<(UtpStream, SocketAddr)> {
        let stream = self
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
    async fn loopback_utp_stream_round_trip() {
        let server = UtpTransport::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = server.local_addr();
        let server_task = tokio::spawn(async move {
            let accepted = tokio::time::timeout(Duration::from_secs(5), server.accept()).await;
            let (mut stream, _) = accepted.unwrap().unwrap();
            let mut buf = [0u8; 4];
            stream.read_exact(&mut buf).await.unwrap();
            stream.write_all(&buf).await.unwrap();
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
        server_task.await.unwrap();
    }
}
