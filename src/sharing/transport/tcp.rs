use anyhow::{bail, Context, Result};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

pub async fn connect(addr: SocketAddr, timeout: Duration) -> Result<TcpStream> {
    let stream = match tokio::time::timeout(timeout, TcpStream::connect(addr)).await {
        Ok(result) => result.with_context(|| format!("cannot open a TCP connection to {addr}"))?,
        Err(_) => bail!("TCP connection to {addr} timed out"),
    };
    stream
        .set_nodelay(true)
        .with_context(|| format!("cannot configure the TCP connection to {addr}"))?;
    Ok(stream)
}

pub struct Listener {
    inner: TcpListener,
}

impl Listener {
    pub async fn bind(addr: SocketAddr) -> Result<Self> {
        let inner = TcpListener::bind(addr)
            .await
            .with_context(|| format!("cannot listen for TCP connections on {addr}"))?;
        Ok(Self { inner })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.inner
            .local_addr()
            .context("cannot read the TCP listener address")
    }

    pub async fn accept(&self) -> Result<(TcpStream, SocketAddr)> {
        let (stream, addr) = self
            .inner
            .accept()
            .await
            .context("cannot accept a TCP connection")?;
        stream
            .set_nodelay(true)
            .with_context(|| format!("cannot configure the TCP connection from {addr}"))?;
        Ok((stream, addr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn loopback_connect_and_accept_round_trip() {
        let listener = Listener::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4];
            stream.read_exact(&mut buf).await.unwrap();
            stream.write_all(&buf).await.unwrap();
        });
        let mut client = connect(addr, Duration::from_secs(2)).await.unwrap();
        client.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn connect_times_out_against_a_closed_port() {
        let listener = Listener::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let result = connect(addr, Duration::from_millis(200)).await;
        assert!(result.is_err());
    }
}
