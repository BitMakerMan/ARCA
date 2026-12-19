use super::wire::{self, Message};
use super::BoxedIo;
use anyhow::{bail, Context, Result};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Encrypting,
    Handshaking,
    Connected,
    Choked,
    Interested,
    Requesting,
    Closed,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_message_size: usize,
    pub max_requests_per_peer: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_message_size: wire::MAX_MESSAGE_SIZE,
            max_requests_per_peer: 16,
        }
    }
}

pub struct Connection {
    io: BoxedIo,
    state: ConnectionState,
    info_hash: [u8; 20],
    peer_id: [u8; 20],
    supports_extensions: bool,
    am_choking: bool,
    am_interested: bool,
    peer_choking: bool,
    peer_interested: bool,
    in_flight: usize,
    limits: Limits,
    /// Bytes read from the socket but not yet consumed as a complete frame.
    /// This makes `recv` cancellation safe inside `tokio::select!`.
    read_buf: Vec<u8>,
}

impl Connection {
    fn new(io: BoxedIo, info_hash: [u8; 20], limits: Limits) -> Self {
        Self {
            io,
            state: ConnectionState::Handshaking,
            info_hash,
            peer_id: [0u8; 20],
            supports_extensions: false,
            am_choking: true,
            am_interested: false,
            peer_choking: true,
            peer_interested: false,
            in_flight: 0,
            limits,
            read_buf: Vec::with_capacity(16 * 1024),
        }
    }

    pub async fn outbound_plain(
        io: BoxedIo,
        info_hash: [u8; 20],
        peer_id: [u8; 20],
        limits: Limits,
    ) -> Result<Self> {
        let mut connection = Self::new(io, info_hash, limits);
        wire::write_handshake(&mut connection.io, &info_hash, &peer_id).await?;
        connection.finish_handshake(Some(&info_hash), None).await?;
        Ok(connection)
    }

    pub async fn outbound_after_mse(
        io: BoxedIo,
        info_hash: [u8; 20],
        limits: Limits,
    ) -> Result<Self> {
        let mut connection = Self::new(io, info_hash, limits);
        connection.finish_handshake(Some(&info_hash), None).await?;
        Ok(connection)
    }

    pub async fn inbound_plain(
        io: BoxedIo,
        expected: &[[u8; 20]],
        peer_id: [u8; 20],
        limits: Limits,
    ) -> Result<Self> {
        if expected.is_empty() {
            bail!("inbound connection has no expected swarm key");
        }
        let mut connection = Self::new(io, expected[0], limits);
        wire::write_handshake(&mut connection.io, &expected[0], &peer_id).await?;
        connection.finish_handshake(None, Some(expected)).await?;
        Ok(connection)
    }

    pub async fn inbound_after_mse(
        io: BoxedIo,
        info_hash: [u8; 20],
        peer_id: [u8; 20],
        limits: Limits,
    ) -> Result<Self> {
        let mut connection = Self::new(io, info_hash, limits);
        wire::write_handshake(&mut connection.io, &info_hash, &peer_id).await?;
        connection.finish_handshake(Some(&info_hash), None).await?;
        Ok(connection)
    }

    async fn finish_handshake(
        &mut self,
        expected: Option<&[u8; 20]>,
        expected_any: Option<&[[u8; 20]]>,
    ) -> Result<()> {
        let handshake = wire::read_handshake(&mut self.io)
            .await
            .context("cannot complete the peer handshake")?;
        if let Some(expected) = expected {
            if &handshake.info_hash != expected {
                bail!("peer handshake info hash does not match the requested swarm");
            }
        }
        if let Some(expected_any) = expected_any {
            if !expected_any.contains(&handshake.info_hash) {
                bail!("peer handshake info hash is not served by this session");
            }
        }
        self.info_hash = handshake.info_hash;
        self.peer_id = handshake.peer_id;
        self.supports_extensions = handshake.supports_extensions;
        self.state = ConnectionState::Connected;
        Ok(())
    }

    pub fn state(&self) -> ConnectionState {
        self.state
    }

    pub fn info_hash(&self) -> [u8; 20] {
        self.info_hash
    }

    pub fn peer_id(&self) -> [u8; 20] {
        self.peer_id
    }

    pub fn supports_extensions(&self) -> bool {
        self.supports_extensions
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    pub fn is_closed(&self) -> bool {
        self.state == ConnectionState::Closed
    }

    pub async fn send(&mut self, message: &Message) -> Result<()> {
        if self.state == ConnectionState::Closed {
            bail!("cannot send on a closed peer connection");
        }
        self.validate_send(message)?;
        if let Err(error) = wire::write_message(&mut self.io, message).await {
            self.shutdown().await;
            return Err(error);
        }
        self.on_sent(message);
        Ok(())
    }

    pub async fn recv(&mut self) -> Result<Message> {
        if self.state == ConnectionState::Closed {
            bail!("cannot receive on a closed peer connection");
        }
        match wire::read_message_buffered(
            &mut self.io,
            &mut self.read_buf,
            self.limits.max_message_size,
        )
        .await
        {
            Ok(message) => {
                self.on_received(&message);
                Ok(message)
            }
            Err(error) => {
                self.shutdown().await;
                Err(error)
            }
        }
    }

    pub async fn close(&mut self) {
        if self.state == ConnectionState::Closed {
            return;
        }
        let _ = self.io.flush().await;
        self.shutdown().await;
    }

    async fn shutdown(&mut self) {
        let _ = self.io.shutdown().await;
        self.state = ConnectionState::Closed;
    }

    fn validate_send(&self, message: &Message) -> Result<()> {
        match message {
            Message::Request { length, .. } | Message::Cancel { length, .. } => {
                if *length == 0 || *length as usize > wire::MAX_BLOCK_SIZE {
                    bail!("block request length is out of range");
                }
            }
            Message::Piece { block, .. }
                if block.is_empty() || block.len() > wire::MAX_BLOCK_SIZE =>
            {
                bail!("piece block length is out of range");
            }
            Message::Bitfield { bits }
                if bits.is_empty() || bits.len() > wire::MAX_BITFIELD_BYTES =>
            {
                bail!("bitfield length is out of range");
            }
            Message::Extended { payload, .. } if payload.len() >= wire::MAX_MESSAGE_SIZE => {
                bail!("extended message payload exceeds the size limit");
            }
            _ => {}
        }
        if matches!(message, Message::Request { .. }) {
            if !self.am_interested {
                bail!("cannot request from a peer while not interested");
            }
            if self.peer_choking {
                bail!("cannot request from a peer that is choking us");
            }
            if self.in_flight >= self.limits.max_requests_per_peer {
                bail!("per-peer request window is full");
            }
        }
        Ok(())
    }

    fn on_sent(&mut self, message: &Message) {
        match message {
            Message::Choke => self.am_choking = true,
            Message::Unchoke => self.am_choking = false,
            Message::Interested => self.am_interested = true,
            Message::NotInterested => self.am_interested = false,
            Message::Request { .. } => self.in_flight = self.in_flight.saturating_add(1),
            Message::Cancel { .. } => self.in_flight = self.in_flight.saturating_sub(1),
            _ => {}
        }
        self.recompute_state();
    }

    fn on_received(&mut self, message: &Message) {
        match message {
            Message::Choke => self.peer_choking = true,
            Message::Unchoke => self.peer_choking = false,
            Message::Interested => self.peer_interested = true,
            Message::NotInterested => self.peer_interested = false,
            Message::Piece { .. } => self.in_flight = self.in_flight.saturating_sub(1),
            _ => {}
        }
        self.recompute_state();
    }

    fn recompute_state(&mut self) {
        if self.state == ConnectionState::Closed {
            return;
        }
        self.state = if self.peer_choking {
            ConnectionState::Choked
        } else if self.am_interested && self.in_flight > 0 {
            ConnectionState::Requesting
        } else if self.am_interested {
            ConnectionState::Interested
        } else {
            ConnectionState::Connected
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::transport::wire;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn hash(byte: u8) -> [u8; 20] {
        [byte; 20]
    }

    async fn plain_pair(info: [u8; 20]) -> (Connection, Connection) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let limits = Limits::default();
        let outbound = Connection::outbound_plain(Box::new(client), info, hash(2), limits);
        let expected = [info];
        let inbound = Connection::inbound_plain(Box::new(server), &expected, hash(3), limits);
        let (client, server) = tokio::join!(outbound, inbound);
        (client.unwrap(), server.unwrap())
    }

    #[tokio::test]
    async fn state_moves_through_interested_choked_and_requesting() {
        let (mut client, mut server) = plain_pair(hash(1)).await;
        assert_eq!(client.state(), ConnectionState::Connected);
        assert_eq!(client.peer_id(), hash(3));
        assert_eq!(server.peer_id(), hash(2));
        assert!(client.supports_extensions());

        client.send(&Message::Interested).await.unwrap();
        assert_eq!(client.state(), ConnectionState::Choked);
        assert_eq!(server.recv().await.unwrap(), Message::Interested);

        server.send(&Message::Unchoke).await.unwrap();
        assert_eq!(client.recv().await.unwrap(), Message::Unchoke);
        assert_eq!(client.state(), ConnectionState::Interested);

        client
            .send(&Message::Request {
                index: 1,
                begin: 0,
                length: 16,
            })
            .await
            .unwrap();
        assert_eq!(client.state(), ConnectionState::Requesting);
        assert_eq!(client.in_flight(), 1);

        assert_eq!(
            server.recv().await.unwrap(),
            Message::Request {
                index: 1,
                begin: 0,
                length: 16,
            }
        );

        server
            .send(&Message::Piece {
                index: 1,
                begin: 0,
                block: vec![0u8; 16],
            })
            .await
            .unwrap();
        assert_eq!(
            client.recv().await.unwrap(),
            Message::Piece {
                index: 1,
                begin: 0,
                block: vec![0u8; 16],
            }
        );
        assert_eq!(client.state(), ConnectionState::Interested);
        assert_eq!(client.in_flight(), 0);

        client.send(&Message::NotInterested).await.unwrap();
        assert_eq!(client.state(), ConnectionState::Connected);
    }

    #[tokio::test]
    async fn requests_are_refused_while_choked() {
        let (mut client, _server) = plain_pair(hash(1)).await;
        client.send(&Message::Interested).await.unwrap();
        let result = client
            .send(&Message::Request {
                index: 0,
                begin: 0,
                length: 16,
            })
            .await;
        assert!(result.is_err());
        assert_eq!(client.state(), ConnectionState::Choked);
    }

    #[tokio::test]
    async fn request_window_is_bounded() {
        let (mut client, mut server) = plain_pair(hash(1)).await;
        client.send(&Message::Interested).await.unwrap();
        assert_eq!(server.recv().await.unwrap(), Message::Interested);
        server.send(&Message::Unchoke).await.unwrap();
        assert_eq!(client.recv().await.unwrap(), Message::Unchoke);

        for index in 0..client.limits.max_requests_per_peer {
            client
                .send(&Message::Request {
                    index: index as u32,
                    begin: 0,
                    length: 16,
                })
                .await
                .unwrap();
        }
        assert!(client
            .send(&Message::Request {
                index: 99,
                begin: 0,
                length: 16,
            })
            .await
            .is_err());
    }

    #[tokio::test]
    async fn wrong_info_hash_closes_the_connection() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let fixture = tokio::spawn(async move {
            let mut server = Box::new(server) as BoxedIo;
            let _ = wire::read_handshake(&mut server).await.unwrap();
            wire::write_handshake(&mut server, &hash(9), &hash(8))
                .await
                .unwrap();
        });
        let result =
            Connection::outbound_plain(Box::new(client), hash(1), hash(2), Limits::default()).await;
        assert!(result.is_err());
        fixture.await.unwrap();
    }

    #[tokio::test]
    async fn malformed_message_closes_the_connection() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let info = hash(1);
        let fixture = tokio::spawn(async move {
            let mut server = Box::new(server) as BoxedIo;
            let _ = wire::read_handshake(&mut server).await.unwrap();
            wire::write_handshake(&mut server, &info, &hash(8))
                .await
                .unwrap();
            server.write_all(&[0, 0, 0, 2, 99, 0]).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        });
        let mut connection =
            Connection::outbound_plain(Box::new(client), info, hash(2), Limits::default())
                .await
                .unwrap();
        assert!(connection.recv().await.is_err());
        assert_eq!(connection.state(), ConnectionState::Closed);
        fixture.await.unwrap();
    }

    #[tokio::test]
    async fn oversized_message_closes_the_connection() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let info = hash(1);
        let fixture = tokio::spawn(async move {
            let mut server = Box::new(server) as BoxedIo;
            let _ = wire::read_handshake(&mut server).await.unwrap();
            wire::write_handshake(&mut server, &info, &hash(8))
                .await
                .unwrap();
            let length = (wire::MAX_MESSAGE_SIZE as u32 + 1).to_be_bytes();
            server.write_all(&length).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        });
        let mut connection =
            Connection::outbound_plain(Box::new(client), info, hash(2), Limits::default())
                .await
                .unwrap();
        assert!(connection.recv().await.is_err());
        assert_eq!(connection.state(), ConnectionState::Closed);
        fixture.await.unwrap();
    }

    #[tokio::test]
    async fn recv_resumes_after_cancellation_without_losing_bytes() {
        let (mut client, mut server) = plain_pair(hash(1)).await;
        let frame = Message::Have { piece: 7 }.encode();
        let split = 8;
        client.io.write_all(&frame[..split]).await.unwrap();
        client.io.flush().await.unwrap();
        let cancelled =
            tokio::time::timeout(std::time::Duration::from_millis(50), server.recv()).await;
        assert!(cancelled.is_err());
        assert_eq!(server.read_buf.len(), split);

        client.io.write_all(&frame[split..]).await.unwrap();
        client.io.flush().await.unwrap();
        assert_eq!(server.recv().await.unwrap(), Message::Have { piece: 7 });
        assert!(server.read_buf.is_empty());
    }

    #[tokio::test]
    async fn clean_close_is_sticky() {
        let (mut client, mut server) = plain_pair(hash(1)).await;
        client.close().await;
        assert!(client.is_closed());
        assert!(client.send(&Message::KeepAlive).await.is_err());
        assert!(client.recv().await.is_err());
        let mut buf = [0u8; 1];
        let read = server.io.read(&mut buf).await;
        assert!(read.is_err() || read.unwrap_or_default() == 0);
    }

    #[tokio::test]
    async fn sends_reject_invalid_payloads_before_the_wire() {
        let (mut client, _server) = plain_pair(hash(1)).await;
        assert!(client
            .send(&Message::Request {
                index: 0,
                begin: 0,
                length: 0,
            })
            .await
            .is_err());
        assert!(client
            .send(&Message::Piece {
                index: 0,
                begin: 0,
                block: Vec::new(),
            })
            .await
            .is_err());
        assert!(client
            .send(&Message::Bitfield { bits: Vec::new() })
            .await
            .is_err());
    }
}
