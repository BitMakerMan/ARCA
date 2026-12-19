use super::mapping::{
    io_error, validate_gateway, validate_lease, validate_listener, Listener, MappedEndpoint,
    Mapping, MappingError, MappingProtocol, PortProtocol, ProtocolAdapter,
};
use async_trait::async_trait;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::time::timeout;

const NATPMP_VERSION: u8 = 0;
const INITIAL_RETRY: Duration = Duration::from_millis(500);
const NATPMP_OP_EXTERNAL: u8 = 0;
const NATPMP_OP_MAP_UDP: u8 = 1;
const NATPMP_OP_MAP_TCP: u8 = 2;
const NATPMP_RESPONSE_FLAG: u8 = 0x80;

pub struct NatPmpAdapter {
    gateway: SocketAddr,
    timeout: Duration,
    max_attempts: usize,
}

impl NatPmpAdapter {
    pub fn new(
        gateway: SocketAddr,
        timeout: Duration,
        max_attempts: usize,
    ) -> Result<Self, MappingError> {
        validate_gateway(gateway)?;
        if timeout.is_zero() {
            return Err(MappingError::InvalidInput(
                "NAT-PMP timeout must be non-zero".to_string(),
            ));
        }
        if max_attempts == 0 {
            return Err(MappingError::InvalidInput(
                "NAT-PMP attempts must be non-zero".to_string(),
            ));
        }
        Ok(Self {
            gateway,
            timeout,
            max_attempts,
        })
    }

    async fn exchange(&self, request: &[u8]) -> Result<Vec<u8>, MappingError> {
        let socket = UdpSocket::bind("0.0.0.0:0").await.map_err(io_error)?;
        socket.connect(self.gateway).await.map_err(io_error)?;
        let deadline = Instant::now() + self.timeout;
        // A gateway can be slow to answer while it installs a forwarding rule.
        // Retrying after only 50 ms causes duplicate add requests, and a stale
        // retransmission can recreate a mapping after shutdown deleted it.
        let mut wait = INITIAL_RETRY;
        let mut buffer = [0u8; 1500];
        for _ in 0..self.max_attempts {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            socket.send(request).await.map_err(io_error)?;
            match timeout(wait.min(remaining), socket.recv(&mut buffer)).await {
                Ok(Ok(size)) => return Ok(buffer[..size].to_vec()),
                Ok(Err(error)) => return Err(io_error(error)),
                Err(_) => wait = wait.saturating_mul(2),
            }
        }
        Err(MappingError::Timeout)
    }

    async fn external_address(&self) -> Result<Ipv4Addr, MappingError> {
        let response = self.exchange(&natpmp_external_request()).await?;
        let (result, address) = parse_external_response(&response)?;
        if result != 0 {
            return Err(result_error(result));
        }
        if address.is_unspecified() {
            return Err(MappingError::Refused);
        }
        Ok(address)
    }

    async fn add_mapping(
        &self,
        listener: &Listener,
        suggested_external: u16,
        lease: Duration,
    ) -> Result<MappedEndpoint, MappingError> {
        let request = natpmp_map_request(
            listener.protocol,
            listener.addr.port(),
            suggested_external,
            lease.as_secs() as u32,
        );
        let response = self.exchange(&request).await?;
        let (result, internal, external, granted) =
            parse_map_response(&response, listener.protocol)?;
        if result != 0 {
            return Err(result_error(result));
        }
        if internal != listener.addr.port() {
            return Err(MappingError::MalformedResponse);
        }
        if external != suggested_external {
            let _ = self.delete_mapping(listener, external).await;
            return Err(MappingError::Conflict);
        }
        let address = match self.external_address().await {
            Ok(address) => address,
            Err(error) => {
                let _ = self.delete_mapping(listener, external).await;
                return Err(error);
            }
        };
        let lease = if granted == 0 {
            lease
        } else {
            Duration::from_secs(u64::from(granted))
        };
        Ok(MappedEndpoint {
            external: SocketAddr::new(IpAddr::V4(address), external),
            lease,
        })
    }

    async fn delete_mapping(
        &self,
        listener: &Listener,
        external_port: u16,
    ) -> Result<(), MappingError> {
        let request = natpmp_map_request(listener.protocol, listener.addr.port(), external_port, 0);
        let response = self.exchange(&request).await?;
        let (result, _, _, _) = parse_map_response(&response, listener.protocol)?;
        if result != 0 {
            return Err(result_error(result));
        }
        Ok(())
    }
}

#[async_trait]
impl ProtocolAdapter for NatPmpAdapter {
    fn protocol(&self) -> MappingProtocol {
        MappingProtocol::NatPmp
    }

    async fn add(
        &self,
        listener: &Listener,
        lease: Duration,
    ) -> Result<MappedEndpoint, MappingError> {
        validate_listener(listener)?;
        validate_lease(lease)?;
        self.add_mapping(listener, listener.addr.port(), lease)
            .await
    }

    async fn refresh(&self, mapping: &Mapping) -> Result<MappedEndpoint, MappingError> {
        validate_lease(mapping.lease)?;
        self.add_mapping(&mapping.listener, mapping.external.port(), mapping.lease)
            .await
    }

    async fn delete(&self, mapping: &Mapping) -> Result<(), MappingError> {
        self.delete_mapping(&mapping.listener, mapping.external.port())
            .await
    }
}

fn natpmp_map_opcode(protocol: PortProtocol) -> u8 {
    match protocol {
        PortProtocol::Tcp => NATPMP_OP_MAP_TCP,
        PortProtocol::Udp => NATPMP_OP_MAP_UDP,
    }
}

fn natpmp_external_request() -> Vec<u8> {
    vec![NATPMP_VERSION, NATPMP_OP_EXTERNAL, 0, 0]
}

fn natpmp_map_request(
    protocol: PortProtocol,
    internal_port: u16,
    external_port: u16,
    lifetime: u32,
) -> Vec<u8> {
    let mut request = Vec::with_capacity(12);
    request.push(NATPMP_VERSION);
    request.push(natpmp_map_opcode(protocol));
    request.extend_from_slice(&[0, 0]);
    request.extend_from_slice(&internal_port.to_be_bytes());
    request.extend_from_slice(&external_port.to_be_bytes());
    request.extend_from_slice(&lifetime.to_be_bytes());
    request
}

pub fn parse_map_response(
    bytes: &[u8],
    protocol: PortProtocol,
) -> Result<(u16, u16, u16, u32), MappingError> {
    if bytes.len() < 16 {
        return Err(MappingError::MalformedResponse);
    }
    if bytes[0] != NATPMP_VERSION {
        return Err(MappingError::Unsupported);
    }
    if bytes[1] != NATPMP_RESPONSE_FLAG | natpmp_map_opcode(protocol) {
        return Err(MappingError::MalformedResponse);
    }
    let result = u16::from_be_bytes([bytes[2], bytes[3]]);
    if result != 0 {
        return Ok((result, 0, 0, 0));
    }
    let internal = u16::from_be_bytes([bytes[8], bytes[9]]);
    let external = u16::from_be_bytes([bytes[10], bytes[11]]);
    let granted = u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    Ok((result, internal, external, granted))
}

pub fn parse_external_response(bytes: &[u8]) -> Result<(u16, Ipv4Addr), MappingError> {
    if bytes.len() < 12 {
        return Err(MappingError::MalformedResponse);
    }
    if bytes[0] != NATPMP_VERSION {
        return Err(MappingError::Unsupported);
    }
    if bytes[1] != NATPMP_RESPONSE_FLAG | NATPMP_OP_EXTERNAL {
        return Err(MappingError::MalformedResponse);
    }
    let result = u16::from_be_bytes([bytes[2], bytes[3]]);
    if result != 0 {
        return Ok((result, Ipv4Addr::UNSPECIFIED));
    }
    Ok((
        result,
        Ipv4Addr::new(bytes[8], bytes[9], bytes[10], bytes[11]),
    ))
}

fn result_error(result: u16) -> MappingError {
    match result {
        1 | 5 => MappingError::Unsupported,
        3 => MappingError::NoGateway,
        2 | 4 => MappingError::Conflict,
        _ => MappingError::Conflict,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::reachability::mapping::DEFAULT_LEASE;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::task::JoinHandle;

    fn listener(protocol: PortProtocol) -> Listener {
        Listener::new("192.168.1.10:6881".parse().unwrap(), protocol)
    }

    fn map_response(opcode: u8, result: u16, internal: u16, external: u16) -> Vec<u8> {
        let mut response = vec![0u8; 16];
        response[0] = NATPMP_VERSION;
        response[1] = NATPMP_RESPONSE_FLAG | opcode;
        response[2..4].copy_from_slice(&result.to_be_bytes());
        response[8..10].copy_from_slice(&internal.to_be_bytes());
        response[10..12].copy_from_slice(&external.to_be_bytes());
        response[12..16].copy_from_slice(&3600u32.to_be_bytes());
        response
    }

    fn address_response(result: u16, address: Ipv4Addr) -> Vec<u8> {
        let mut response = vec![0u8; 12];
        response[0] = NATPMP_VERSION;
        response[1] = NATPMP_RESPONSE_FLAG | NATPMP_OP_EXTERNAL;
        response[2..4].copy_from_slice(&result.to_be_bytes());
        response[8..12].copy_from_slice(&address.octets());
        response
    }

    async fn fixture(responses: Vec<(u8, Vec<u8>)>) -> (SocketAddr, JoinHandle<()>) {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut buffer = [0u8; 1500];
            for (opcode, response) in responses {
                let (size, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                    .await
                    .unwrap()
                    .unwrap();
                assert!(size >= 2);
                assert_eq!(buffer[1], opcode);
                socket.send_to(&response, peer).await.unwrap();
            }
        });
        (address, task)
    }

    async fn silent_fixture() -> (SocketAddr, JoinHandle<()>) {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut buffer = [0u8; 1500];
            let _ = socket.recv_from(&mut buffer).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        });
        (address, task)
    }

    #[tokio::test]
    async fn maps_tcp_and_reports_the_external_address() {
        let (gateway, server) = fixture(vec![
            (
                NATPMP_OP_MAP_TCP,
                map_response(NATPMP_OP_MAP_TCP, 0, 6881, 6881),
            ),
            (
                NATPMP_OP_EXTERNAL,
                address_response(0, "203.0.113.5".parse().unwrap()),
            ),
        ])
        .await;
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        let mapped = adapter
            .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
            .await
            .unwrap();
        assert_eq!(mapped.external, "203.0.113.5:6881".parse().unwrap());
        assert_eq!(mapped.lease, DEFAULT_LEASE);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn slow_gateway_does_not_trigger_a_duplicate_mapping_request() {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let gateway = socket.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut buffer = [0u8; 1500];
            let (_, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(buffer[1], NATPMP_OP_MAP_TCP);
            tokio::time::sleep(Duration::from_millis(200)).await;
            socket
                .send_to(&map_response(NATPMP_OP_MAP_TCP, 0, 6881, 6881), peer)
                .await
                .unwrap();
            let (_, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                buffer[1], NATPMP_OP_EXTERNAL,
                "the adapter retransmitted the mapping request before the gateway answered"
            );
            socket
                .send_to(&address_response(0, "203.0.113.5".parse().unwrap()), peer)
                .await
                .unwrap();
        });
        let adapter = NatPmpAdapter::new(gateway, Duration::from_secs(2), 2).unwrap();
        let mapped = adapter
            .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
            .await
            .unwrap();
        assert_eq!(mapped.external, "203.0.113.5:6881".parse().unwrap());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn maps_udp() {
        let (gateway, server) = fixture(vec![
            (
                NATPMP_OP_MAP_UDP,
                map_response(NATPMP_OP_MAP_UDP, 0, 6881, 6881),
            ),
            (
                NATPMP_OP_EXTERNAL,
                address_response(0, "203.0.113.6".parse().unwrap()),
            ),
        ])
        .await;
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        let mapped = adapter
            .add(&listener(PortProtocol::Udp), DEFAULT_LEASE)
            .await
            .unwrap();
        assert_eq!(mapped.external, "203.0.113.6:6881".parse().unwrap());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_refusal_is_reported_as_a_conflict() {
        let (gateway, server) = fixture(vec![(
            NATPMP_OP_MAP_TCP,
            map_response(NATPMP_OP_MAP_TCP, 2, 0, 0),
        )])
        .await;
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        assert_eq!(
            adapter
                .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
                .await
                .unwrap_err(),
            MappingError::Conflict
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_mismatched_external_port_is_a_conflict_and_is_cleaned_up() {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let gateway = socket.local_addr().unwrap();
        let deletes = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&deletes);
        let server = tokio::spawn(async move {
            let mut buffer = [0u8; 1500];
            let (_, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(buffer[1], NATPMP_OP_MAP_TCP);
            socket
                .send_to(&map_response(NATPMP_OP_MAP_TCP, 0, 6881, 7000), peer)
                .await
                .unwrap();
            let (_, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(buffer[1], NATPMP_OP_MAP_TCP);
            assert_eq!(
                u32::from_be_bytes([buffer[8], buffer[9], buffer[10], buffer[11]]),
                0
            );
            observed.fetch_add(1, Ordering::SeqCst);
            socket
                .send_to(&map_response(NATPMP_OP_MAP_TCP, 0, 6881, 7000), peer)
                .await
                .unwrap();
        });
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        assert_eq!(
            adapter
                .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
                .await
                .unwrap_err(),
            MappingError::Conflict
        );
        server.await.unwrap();
        assert_eq!(deletes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_external_address_failure_removes_the_created_mapping() {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let gateway = socket.local_addr().unwrap();
        let deletes = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&deletes);
        let server = tokio::spawn(async move {
            let mut buffer = [0u8; 1500];
            let (_, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(buffer[1], NATPMP_OP_MAP_TCP);
            socket
                .send_to(&map_response(NATPMP_OP_MAP_TCP, 0, 6881, 6881), peer)
                .await
                .unwrap();
            let (_, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(buffer[1], NATPMP_OP_EXTERNAL);
            socket.send_to(&[0u8; 4], peer).await.unwrap();
            let (_, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(buffer[1], NATPMP_OP_MAP_TCP);
            assert_eq!(
                u32::from_be_bytes([buffer[8], buffer[9], buffer[10], buffer[11]]),
                0
            );
            observed.fetch_add(1, Ordering::SeqCst);
            socket
                .send_to(&map_response(NATPMP_OP_MAP_TCP, 0, 6881, 6881), peer)
                .await
                .unwrap();
        });
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        assert_eq!(
            adapter
                .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
                .await
                .unwrap_err(),
            MappingError::MalformedResponse
        );
        server.await.unwrap();
        assert_eq!(deletes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn missing_response_times_out() {
        let (gateway, _server) = silent_fixture().await;
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(80), 1).unwrap();
        assert_eq!(
            adapter
                .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
                .await
                .unwrap_err(),
            MappingError::Timeout
        );
    }

    #[tokio::test]
    async fn malformed_response_is_reported() {
        let (gateway, server) = fixture(vec![(NATPMP_OP_MAP_TCP, vec![0u8; 4])]).await;
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        assert_eq!(
            adapter
                .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
                .await
                .unwrap_err(),
            MappingError::MalformedResponse
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn delete_sends_a_zero_lifetime_request() {
        let (gateway, server) = fixture(vec![(
            NATPMP_OP_MAP_TCP,
            map_response(NATPMP_OP_MAP_TCP, 0, 6881, 6881),
        )])
        .await;
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        let mapping = Mapping::new(
            listener(PortProtocol::Tcp),
            MappingProtocol::NatPmp,
            "203.0.113.5:6881".parse().unwrap(),
            DEFAULT_LEASE,
        );
        adapter.delete(&mapping).await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn renew_reuses_the_mapped_external_port() {
        let (gateway, server) = fixture(vec![
            (
                NATPMP_OP_MAP_TCP,
                map_response(NATPMP_OP_MAP_TCP, 0, 6881, 7000),
            ),
            (
                NATPMP_OP_EXTERNAL,
                address_response(0, "203.0.113.7".parse().unwrap()),
            ),
        ])
        .await;
        let adapter = NatPmpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        let mapping = Mapping::new(
            listener(PortProtocol::Tcp),
            MappingProtocol::NatPmp,
            "203.0.113.5:7000".parse().unwrap(),
            DEFAULT_LEASE,
        );
        let mapped = adapter.refresh(&mapping).await.unwrap();
        assert_eq!(mapped.external, "203.0.113.7:7000".parse().unwrap());
        server.await.unwrap();
    }
}
