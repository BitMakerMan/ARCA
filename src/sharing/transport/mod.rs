pub mod connection;
pub mod mse;
pub mod tcp;
pub mod utp;
pub mod wire;

use anyhow::{anyhow, bail, Context, Result};
use connection::{Connection, Limits};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};

pub trait PeerIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> PeerIo for T {}

pub type BoxedIo = Box<dyn PeerIo>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Tcp,
    Utp,
    TcpUtp,
}

impl Protocol {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "tcp" => Ok(Self::Tcp),
            "utp" => Ok(Self::Utp),
            "tcp+utp" => Ok(Self::TcpUtp),
            other => bail!("unknown sharing transport protocol: {other}"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Utp => "utp",
            Self::TcpUtp => "tcp+utp",
        }
    }

    pub fn includes_tcp(self) -> bool {
        matches!(self, Self::Tcp | Self::TcpUtp)
    }

    pub fn includes_utp(self) -> bool {
        matches!(self, Self::Utp | Self::TcpUtp)
    }

    pub fn connect_order(self) -> &'static [TransportKind] {
        match self {
            Self::Tcp => &[TransportKind::Tcp],
            Self::Utp => &[TransportKind::Utp],
            Self::TcpUtp => &[TransportKind::Utp, TransportKind::Tcp],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    Tcp,
    Utp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncryptionMode {
    Disable,
    Prefer,
    Require,
}

impl EncryptionMode {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "disable" => Ok(Self::Disable),
            "prefer" => Ok(Self::Prefer),
            "require" => Ok(Self::Require),
            other => bail!("unknown sharing encryption mode: {other}"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransportConfig {
    pub protocol: Protocol,
    pub encryption: EncryptionMode,
    pub connect_timeout: Duration,
    pub encryption_timeout: Duration,
    pub handshake_timeout: Duration,
    pub limits: Limits,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            protocol: Protocol::TcpUtp,
            encryption: EncryptionMode::Prefer,
            connect_timeout: Duration::from_secs(10),
            encryption_timeout: Duration::from_secs(10),
            handshake_timeout: Duration::from_secs(10),
            limits: Limits::default(),
        }
    }
}

pub struct Connector {
    config: TransportConfig,
    utp: Option<utp::UtpTransport>,
}

impl Connector {
    pub fn new(config: TransportConfig, utp: Option<utp::UtpTransport>) -> Self {
        Self { config, utp }
    }

    pub fn config(&self) -> &TransportConfig {
        &self.config
    }

    pub async fn connect(
        &self,
        addr: SocketAddr,
        info_hash: [u8; 20],
        peer_id: [u8; 20],
    ) -> Result<Connection> {
        let mut last_error = None;
        for kind in self.config.protocol.connect_order() {
            match self.connect_kind(*kind, addr, info_hash, peer_id).await {
                Ok(connection) => return Ok(connection),
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("no sharing transport is configured")))
    }

    async fn connect_kind(
        &self,
        kind: TransportKind,
        addr: SocketAddr,
        info_hash: [u8; 20],
        peer_id: [u8; 20],
    ) -> Result<Connection> {
        let io = self.open_io(kind, addr).await?;
        self.establish_outbound(kind, addr, io, info_hash, peer_id)
            .await
    }

    async fn open_io(&self, kind: TransportKind, addr: SocketAddr) -> Result<BoxedIo> {
        match kind {
            TransportKind::Tcp => Ok(Box::new(
                tcp::connect(addr, self.config.connect_timeout).await?,
            )),
            TransportKind::Utp => {
                let utp = self
                    .utp
                    .as_ref()
                    .ok_or_else(|| anyhow!("uTP transport is not configured"))?;
                Ok(Box::new(
                    utp.connect(addr, self.config.connect_timeout).await?,
                ))
            }
        }
    }

    async fn establish_outbound(
        &self,
        kind: TransportKind,
        addr: SocketAddr,
        io: BoxedIo,
        info_hash: [u8; 20],
        peer_id: [u8; 20],
    ) -> Result<Connection> {
        let limits = self.config.limits;
        match self.config.encryption {
            EncryptionMode::Disable => {
                within(
                    self.config.handshake_timeout,
                    "peer handshake",
                    Connection::outbound_plain(io, info_hash, peer_id, limits),
                )
                .await
            }
            EncryptionMode::Require => {
                let ia = wire::encode_handshake(&info_hash, &peer_id).to_vec();
                let io = within(
                    self.config.encryption_timeout,
                    "MSE handshake",
                    mse::initiate(
                        io,
                        info_hash,
                        ia,
                        EncryptionMode::Require,
                        self.config.encryption_timeout,
                    ),
                )
                .await?
                .0;
                within(
                    self.config.handshake_timeout,
                    "peer handshake",
                    Connection::outbound_after_mse(io, info_hash, limits),
                )
                .await
            }
            EncryptionMode::Prefer => {
                let ia = wire::encode_handshake(&info_hash, &peer_id).to_vec();
                let attempt = within(
                    self.config.encryption_timeout,
                    "MSE handshake",
                    mse::initiate(
                        io,
                        info_hash,
                        ia,
                        EncryptionMode::Prefer,
                        self.config.encryption_timeout,
                    ),
                )
                .await;
                match attempt {
                    Ok((io, _)) => {
                        within(
                            self.config.handshake_timeout,
                            "peer handshake",
                            Connection::outbound_after_mse(io, info_hash, limits),
                        )
                        .await
                    }
                    Err(_) => {
                        let io = self.open_io(kind, addr).await?;
                        within(
                            self.config.handshake_timeout,
                            "peer handshake",
                            Connection::outbound_plain(io, info_hash, peer_id, limits),
                        )
                        .await
                    }
                }
            }
        }
    }
}

pub struct Listeners {
    tcp: Option<tcp::Listener>,
    utp: Option<utp::UtpTransport>,
}

impl Listeners {
    pub async fn bind(
        config: &TransportConfig,
        tcp_addr: Option<SocketAddr>,
        utp_addr: Option<SocketAddr>,
    ) -> Result<Self> {
        let tcp = match (config.protocol.includes_tcp(), tcp_addr) {
            (true, Some(addr)) => Some(tcp::Listener::bind(addr).await?),
            _ => None,
        };
        let utp = match (config.protocol.includes_utp(), utp_addr) {
            (true, Some(addr)) => Some(utp::UtpTransport::bind(addr).await?),
            _ => None,
        };
        if tcp.is_none() && utp.is_none() {
            bail!("no sharing transport listener is configured");
        }
        Ok(Self { tcp, utp })
    }

    pub fn tcp_addr(&self) -> Option<SocketAddr> {
        self.tcp
            .as_ref()
            .and_then(|listener| listener.local_addr().ok())
    }

    pub fn utp_addr(&self) -> Option<SocketAddr> {
        self.utp.as_ref().map(utp::UtpTransport::local_addr)
    }

    /// Effective peer-listening port taken from the actual bound sockets,
    /// never from the configured string. With both transports on the same
    /// port this is that port; if an ephemeral `:0` gave them different ports,
    /// TCP is preferred and uTP is the fallback. Port 0 is never announced.
    pub fn effective_port(&self) -> Option<u16> {
        let tcp = self
            .tcp_addr()
            .map(|addr| addr.port())
            .filter(|port| *port != 0);
        let utp = self
            .utp_addr()
            .map(|addr| addr.port())
            .filter(|port| *port != 0);
        tcp.or(utp)
    }

    pub async fn accept(
        &self,
        expected: &[[u8; 20]],
        peer_id: [u8; 20],
        config: &TransportConfig,
    ) -> Result<(Connection, SocketAddr)> {
        let (io, addr) = self.accept_io().await?;
        let connection = self
            .establish_inbound(io, addr, expected, peer_id, config)
            .await?;
        Ok((connection, addr))
    }

    async fn accept_io(&self) -> Result<(BoxedIo, SocketAddr)> {
        match (&self.tcp, &self.utp) {
            (Some(tcp), Some(utp)) => {
                tokio::select! {
                    result = tcp.accept() => {
                        let (stream, addr) = result?;
                        Ok((Box::new(stream), addr))
                    }
                    result = utp.accept() => {
                        let (stream, addr) = result?;
                        Ok((Box::new(stream), addr))
                    }
                }
            }
            (Some(tcp), None) => {
                let (stream, addr) = tcp.accept().await?;
                Ok((Box::new(stream), addr))
            }
            (None, Some(utp)) => {
                let (stream, addr) = utp.accept().await?;
                Ok((Box::new(stream), addr))
            }
            (None, None) => bail!("no sharing transport listener is configured"),
        }
    }

    async fn establish_inbound(
        &self,
        mut io: BoxedIo,
        _addr: SocketAddr,
        expected: &[[u8; 20]],
        peer_id: [u8; 20],
        config: &TransportConfig,
    ) -> Result<Connection> {
        if expected.is_empty() {
            bail!("inbound connection has no expected swarm key");
        }
        let limits = config.limits;
        match config.encryption {
            EncryptionMode::Disable => {
                within(
                    config.handshake_timeout,
                    "peer handshake",
                    Connection::inbound_plain(io, expected, peer_id, limits),
                )
                .await
            }
            EncryptionMode::Require => {
                let (io, info_hash, _) = within(
                    config.encryption_timeout,
                    "MSE handshake",
                    mse::respond(
                        io,
                        expected,
                        EncryptionMode::Require,
                        config.encryption_timeout,
                    ),
                )
                .await?;
                within(
                    config.handshake_timeout,
                    "peer handshake",
                    Connection::inbound_after_mse(io, info_hash, peer_id, limits),
                )
                .await
            }
            EncryptionMode::Prefer => {
                let prefix = within(
                    config.encryption_timeout,
                    "encryption detection",
                    read_prefix(&mut io),
                )
                .await?;
                let plaintext = prefix == wire::encode_handshake(&expected[0], &[0u8; 20])[..20];
                io = Box::new(PrefixedIo::new(prefix, io));
                if plaintext {
                    within(
                        config.handshake_timeout,
                        "peer handshake",
                        Connection::inbound_plain(io, expected, peer_id, limits),
                    )
                    .await
                } else {
                    let (io, info_hash, _) = within(
                        config.encryption_timeout,
                        "MSE handshake",
                        mse::respond(
                            io,
                            expected,
                            EncryptionMode::Prefer,
                            config.encryption_timeout,
                        ),
                    )
                    .await?;
                    within(
                        config.handshake_timeout,
                        "peer handshake",
                        Connection::inbound_after_mse(io, info_hash, peer_id, limits),
                    )
                    .await
                }
            }
        }
    }
}

async fn read_prefix(io: &mut BoxedIo) -> Result<Vec<u8>> {
    let mut prefix = [0u8; 20];
    io.read_exact(&mut prefix)
        .await
        .context("cannot inspect the inbound transport stream")?;
    Ok(prefix.to_vec())
}

async fn within<F, T>(duration: Duration, what: &str, future: F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    match tokio::time::timeout(duration, future).await {
        Ok(result) => result,
        Err(_) => bail!("{what} timed out"),
    }
}

struct PrefixedIo {
    prefix: Vec<u8>,
    pos: usize,
    inner: BoxedIo,
}

impl PrefixedIo {
    fn new(prefix: Vec<u8>, inner: BoxedIo) -> Self {
        Self {
            prefix,
            pos: 0,
            inner,
        }
    }
}

impl AsyncRead for PrefixedIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.pos < self.prefix.len() {
            let available = self.prefix.len() - self.pos;
            let take = available.min(buf.remaining());
            buf.put_slice(&self.prefix[self.pos..self.pos + take]);
            self.pos += take;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for PrefixedIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::transport::connection::ConnectionState;
    use crate::sharing::transport::wire::Message;
    use tokio::io::AsyncReadExt;

    fn hash(byte: u8) -> [u8; 20] {
        [byte; 20]
    }

    fn config(protocol: Protocol, encryption: EncryptionMode) -> TransportConfig {
        TransportConfig {
            protocol,
            encryption,
            connect_timeout: Duration::from_secs(2),
            encryption_timeout: Duration::from_secs(2),
            handshake_timeout: Duration::from_secs(2),
            limits: Limits::default(),
        }
    }

    #[test]
    fn protocol_and_encryption_parse_and_order() {
        assert_eq!(Protocol::parse("tcp").unwrap(), Protocol::Tcp);
        assert_eq!(Protocol::parse("utp").unwrap(), Protocol::Utp);
        assert_eq!(Protocol::parse("tcp+utp").unwrap(), Protocol::TcpUtp);
        assert!(Protocol::parse("carrier-pigeon").is_err());
        assert_eq!(
            Protocol::TcpUtp.connect_order(),
            &[TransportKind::Utp, TransportKind::Tcp]
        );
        assert_eq!(Protocol::Tcp.connect_order(), &[TransportKind::Tcp]);
        assert_eq!(Protocol::Utp.connect_order(), &[TransportKind::Utp]);
        assert_eq!(
            EncryptionMode::parse("disable").unwrap(),
            EncryptionMode::Disable
        );
        assert_eq!(
            EncryptionMode::parse("prefer").unwrap(),
            EncryptionMode::Prefer
        );
        assert_eq!(
            EncryptionMode::parse("require").unwrap(),
            EncryptionMode::Require
        );
        assert!(EncryptionMode::parse("optional").is_err());
        assert_eq!(
            TransportConfig::default().encryption,
            EncryptionMode::Prefer
        );
    }

    async fn tcp_pair(cfg: TransportConfig, info: [u8; 20]) -> (Connection, Connection) {
        let listeners = Listeners::bind(&cfg, Some("127.0.0.1:0".parse().unwrap()), None)
            .await
            .unwrap();
        let addr = listeners.tcp_addr().unwrap();
        let server_cfg = cfg.clone();
        let server = tokio::spawn(async move {
            let (connection, _) = listeners
                .accept(&[info], hash(9), &server_cfg)
                .await
                .unwrap();
            connection
        });
        let connector = Connector::new(cfg, None);
        let client = connector.connect(addr, info, hash(2)).await.unwrap();
        let server = server.await.unwrap();
        (client, server)
    }

    #[tokio::test]
    async fn tcp_transport_establishes_a_plaintext_connection() {
        let (mut client, mut server) =
            tcp_pair(config(Protocol::Tcp, EncryptionMode::Disable), hash(1)).await;
        assert_eq!(client.state(), ConnectionState::Connected);
        assert_eq!(client.peer_id(), hash(9));
        assert_eq!(server.peer_id(), hash(2));
        client.send(&Message::Interested).await.unwrap();
        assert_eq!(server.recv().await.unwrap(), Message::Interested);
        client.close().await;
        assert!(client.is_closed());
    }

    #[tokio::test]
    async fn tcp_transport_establishes_a_required_encrypted_connection() {
        let (mut client, mut server) =
            tcp_pair(config(Protocol::Tcp, EncryptionMode::Require), hash(1)).await;
        assert_eq!(client.state(), ConnectionState::Connected);
        client.send(&Message::Have { piece: 3 }).await.unwrap();
        assert_eq!(server.recv().await.unwrap(), Message::Have { piece: 3 });
    }

    #[tokio::test]
    async fn tcp_transport_establishes_a_preferred_connection() {
        let (mut client, mut server) =
            tcp_pair(config(Protocol::Tcp, EncryptionMode::Prefer), hash(1)).await;
        assert_eq!(client.state(), ConnectionState::Connected);
        server.send(&Message::KeepAlive).await.unwrap();
        assert_eq!(client.recv().await.unwrap(), Message::KeepAlive);
    }

    #[tokio::test]
    async fn utp_transport_establishes_a_plaintext_connection() {
        let cfg = config(Protocol::Utp, EncryptionMode::Disable);
        let server_utp = utp::UtpTransport::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = server_utp.local_addr();
        let info = hash(4);
        let server_task = tokio::spawn(async move {
            let accepted = tokio::time::timeout(Duration::from_secs(5), server_utp.accept()).await;
            let (stream, _) = accepted.unwrap().unwrap();
            let connection =
                Connection::inbound_plain(Box::new(stream), &[info], hash(9), cfg.limits).await;
            // The uTP dispatcher lives with the transport; keep it alive for
            // as long as the accepted stream is in use.
            (server_utp, connection)
        });
        let client_utp = utp::UtpTransport::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let connector = Connector::new(cfg, Some(client_utp));
        let mut client = connector.connect(addr, info, hash(2)).await.unwrap();
        let (_server_utp, connection) = server_task.await.unwrap();
        let mut server = connection.unwrap();
        assert_eq!(client.state(), ConnectionState::Connected);
        client.send(&Message::Interested).await.unwrap();
        assert_eq!(server.recv().await.unwrap(), Message::Interested);
    }

    #[tokio::test]
    async fn tcp_utp_protocol_falls_back_to_tcp() {
        let mut cfg = config(Protocol::TcpUtp, EncryptionMode::Disable);
        cfg.connect_timeout = Duration::from_millis(300);
        let listener = tcp::Listener::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let info = hash(5);
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            Connection::inbound_plain(Box::new(stream), &[info], hash(9), Limits::default()).await
        });
        let client_utp = utp::UtpTransport::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let connector = Connector::new(cfg, Some(client_utp));
        let connection = connector.connect(addr, info, hash(2)).await.unwrap();
        assert_eq!(connection.peer_id(), hash(9));
        server.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn prefer_falls_back_to_plaintext_for_a_plaintext_peer() {
        let mut cfg = config(Protocol::Tcp, EncryptionMode::Prefer);
        cfg.encryption_timeout = Duration::from_millis(500);
        let listener = tcp::Listener::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let info = hash(6);
        let fixture = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            let mut discard = [0u8; 68];
            let _ = first.read_exact(&mut discard).await;
            drop(first);
            let (mut second, _) = listener.accept().await.unwrap();
            let mut handshake = [0u8; wire::HANDSHAKE_LEN];
            second.read_exact(&mut handshake).await.unwrap();
            wire::write_handshake(&mut second, &info, &hash(9))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        });
        let connector = Connector::new(cfg, None);
        let connection = connector.connect(addr, info, hash(2)).await.unwrap();
        assert_eq!(connection.peer_id(), hash(9));
        fixture.await.unwrap();
    }

    #[tokio::test]
    async fn require_fails_closed_against_a_plaintext_peer() {
        let mut cfg = config(Protocol::Tcp, EncryptionMode::Require);
        cfg.encryption_timeout = Duration::from_millis(300);
        cfg.handshake_timeout = Duration::from_millis(300);
        let listener = tcp::Listener::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let info = hash(7);
        let fixture = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut discard = [0u8; 68];
            let _ = stream.read_exact(&mut discard).await;
            let _ = wire::write_handshake(&mut stream, &info, &hash(9)).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        });
        let connector = Connector::new(cfg, None);
        assert!(connector.connect(addr, info, hash(2)).await.is_err());
        fixture.await.unwrap();
    }

    #[tokio::test]
    async fn handshake_timeout_is_bounded() {
        let mut cfg = config(Protocol::Tcp, EncryptionMode::Disable);
        cfg.handshake_timeout = Duration::from_millis(100);
        let listener = tcp::Listener::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
        });
        let connector = Connector::new(cfg, None);
        assert!(connector.connect(addr, hash(1), hash(2)).await.is_err());
        fixture.await.unwrap();
    }

    #[tokio::test]
    async fn listeners_accept_a_plaintext_tcp_connection() {
        let cfg = config(Protocol::Tcp, EncryptionMode::Disable);
        let listeners = Listeners::bind(&cfg, Some("127.0.0.1:0".parse().unwrap()), None)
            .await
            .unwrap();
        let addr = listeners.tcp_addr().unwrap();
        let info = hash(8);
        let server_cfg = cfg.clone();
        let server = tokio::spawn(async move {
            let (connection, _) = listeners
                .accept(&[info], hash(9), &server_cfg)
                .await
                .unwrap();
            connection
        });
        let connector = Connector::new(cfg, None);
        let client = connector.connect(addr, info, hash(2)).await.unwrap();
        let server = server.await.unwrap();
        assert_eq!(client.peer_id(), hash(9));
        assert_eq!(server.peer_id(), hash(2));
    }
    #[tokio::test]
    async fn effective_port_uses_the_resolved_bound_port() {
        let cfg = config(Protocol::Tcp, EncryptionMode::Disable);
        let listeners = Listeners::bind(&cfg, Some("127.0.0.1:0".parse().unwrap()), None)
            .await
            .unwrap();
        let bound = listeners.tcp_addr().unwrap().port();
        assert_ne!(bound, 0);
        assert_eq!(listeners.effective_port(), Some(bound));

        let utp_cfg = config(Protocol::Utp, EncryptionMode::Disable);
        let utp_listeners = Listeners::bind(&utp_cfg, None, Some("127.0.0.1:0".parse().unwrap()))
            .await
            .unwrap();
        let bound_utp = utp_listeners.utp_addr().unwrap().port();
        assert_ne!(bound_utp, 0);
        assert_eq!(utp_listeners.effective_port(), Some(bound_utp));
    }
}
