use super::mapping::{
    io_error, validate_gateway, validate_lease, validate_listener, Listener, MappedEndpoint,
    Mapping, MappingError, MappingProtocol, PortProtocol, ProtocolAdapter,
};
use async_trait::async_trait;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::time::timeout;

const PCP_VERSION: u8 = 2;
const INITIAL_RETRY: Duration = Duration::from_millis(500);
const PCP_OP_MAP: u8 = 1;
const PCP_OP_PEER: u8 = 2;
const PCP_RESPONSE_FLAG: u8 = 0x80;

pub struct PcpAdapter {
    gateway: SocketAddr,
    timeout: Duration,
    max_attempts: usize,
}

impl PcpAdapter {
    pub fn new(
        gateway: SocketAddr,
        timeout: Duration,
        max_attempts: usize,
    ) -> Result<Self, MappingError> {
        validate_gateway(gateway)?;
        if timeout.is_zero() {
            return Err(MappingError::InvalidInput(
                "PCP timeout must be non-zero".to_string(),
            ));
        }
        if max_attempts == 0 {
            return Err(MappingError::InvalidInput(
                "PCP attempts must be non-zero".to_string(),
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

    async fn add_mapping(
        &self,
        listener: &Listener,
        suggested_external: u16,
        lease: Duration,
    ) -> Result<MappedEndpoint, MappingError> {
        let nonce = fresh_nonce()?;
        let request = map_request(listener, suggested_external, lease.as_secs() as u32, &nonce);
        let response = self.exchange(&request).await?;
        let (granted, external, address) =
            parse_map_response(&response, &nonce, listener.addr.port())?;
        if external != suggested_external {
            let _ = self.delete_mapping(listener, external).await;
            return Err(MappingError::Conflict);
        }
        Ok(MappedEndpoint {
            external: SocketAddr::new(IpAddr::V4(address), external),
            lease: granted,
        })
    }

    async fn delete_mapping(
        &self,
        listener: &Listener,
        external_port: u16,
    ) -> Result<(), MappingError> {
        let nonce = fresh_nonce()?;
        let request = map_request(listener, external_port, 0, &nonce);
        let response = self.exchange(&request).await?;
        parse_delete_response(&response, &nonce, listener.addr.port())
    }
}

#[async_trait]
impl ProtocolAdapter for PcpAdapter {
    fn protocol(&self) -> MappingProtocol {
        MappingProtocol::Pcp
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

fn fresh_nonce() -> Result<[u8; 12], MappingError> {
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|error| MappingError::Io(error.to_string()))?;
    Ok(nonce)
}

fn protocol_byte(protocol: PortProtocol) -> u8 {
    match protocol {
        PortProtocol::Tcp => 6,
        PortProtocol::Udp => 17,
    }
}

fn client_address(listener: &Listener) -> Ipv6Addr {
    match listener.addr.ip() {
        IpAddr::V4(address) => address.to_ipv6_mapped(),
        IpAddr::V6(address) => address,
    }
}

fn map_request(
    listener: &Listener,
    suggested_external: u16,
    lifetime: u32,
    nonce: &[u8; 12],
) -> Vec<u8> {
    let mut request = vec![0u8; 60];
    request[0] = PCP_VERSION;
    request[1] = PCP_OP_MAP;
    request[4..8].copy_from_slice(&lifetime.to_be_bytes());
    request[8..24].copy_from_slice(&client_address(listener).octets());
    request[24..36].copy_from_slice(nonce);
    request[36] = protocol_byte(listener.protocol);
    request[40..42].copy_from_slice(&listener.addr.port().to_be_bytes());
    request[42..44].copy_from_slice(&suggested_external.to_be_bytes());
    request
}

pub fn encode_peer_request(
    listener: &Listener,
    suggested_external: u16,
    lifetime: u32,
    nonce: &[u8; 12],
    remote: SocketAddr,
) -> Result<Vec<u8>, MappingError> {
    let IpAddr::V4(remote_ip) = remote.ip() else {
        return Err(MappingError::InvalidInput(
            "PCP peer address must be IPv4".to_string(),
        ));
    };
    if remote.port() == 0 {
        return Err(MappingError::InvalidInput(
            "PCP peer port must be non-zero".to_string(),
        ));
    }
    let mut request = vec![0u8; 78];
    request[0] = PCP_VERSION;
    request[1] = PCP_OP_PEER;
    request[4..8].copy_from_slice(&lifetime.to_be_bytes());
    request[8..24].copy_from_slice(&client_address(listener).octets());
    request[24..36].copy_from_slice(nonce);
    request[36] = protocol_byte(listener.protocol);
    request[40..42].copy_from_slice(&listener.addr.port().to_be_bytes());
    request[42..44].copy_from_slice(&suggested_external.to_be_bytes());
    request[60..62].copy_from_slice(&remote.port().to_be_bytes());
    request[62..78].copy_from_slice(&remote_ip.to_ipv6_mapped().octets());
    Ok(request)
}

pub fn parse_map_response(
    bytes: &[u8],
    nonce: &[u8; 12],
    expected_internal: u16,
) -> Result<(Duration, u16, Ipv4Addr), MappingError> {
    if bytes.len() < 24 {
        return Err(MappingError::MalformedResponse);
    }
    if bytes[0] != PCP_VERSION {
        return Err(MappingError::Unsupported);
    }
    if bytes[1] & PCP_RESPONSE_FLAG == 0 || bytes[1] & 0x7f != PCP_OP_MAP {
        return Err(MappingError::MalformedResponse);
    }
    let result = bytes[3];
    if result != 0 {
        return Err(result_error(result));
    }
    if bytes.len() < 60 {
        return Err(MappingError::MalformedResponse);
    }
    if &bytes[24..36] != nonce {
        return Err(MappingError::MalformedResponse);
    }
    let internal = u16::from_be_bytes([bytes[40], bytes[41]]);
    if internal != expected_internal {
        return Err(MappingError::MalformedResponse);
    }
    let lifetime = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if lifetime == 0 {
        return Err(MappingError::Refused);
    }
    let external = u16::from_be_bytes([bytes[42], bytes[43]]);
    let address = ipv4_mapped(&bytes[44..60])?;
    Ok((Duration::from_secs(u64::from(lifetime)), external, address))
}

pub fn parse_delete_response(
    bytes: &[u8],
    nonce: &[u8; 12],
    expected_internal: u16,
) -> Result<(), MappingError> {
    if bytes.len() < 36 {
        return Err(MappingError::MalformedResponse);
    }
    if bytes[0] != PCP_VERSION {
        return Err(MappingError::Unsupported);
    }
    if bytes[1] & PCP_RESPONSE_FLAG == 0 || bytes[1] & 0x7f != PCP_OP_MAP {
        return Err(MappingError::MalformedResponse);
    }
    let result = bytes[3];
    if result != 0 {
        return Err(result_error(result));
    }
    if &bytes[24..36] != nonce {
        return Err(MappingError::MalformedResponse);
    }
    if bytes.len() >= 42 {
        let internal = u16::from_be_bytes([bytes[40], bytes[41]]);
        if internal != expected_internal {
            return Err(MappingError::MalformedResponse);
        }
    }
    Ok(())
}

fn ipv4_mapped(bytes: &[u8]) -> Result<Ipv4Addr, MappingError> {
    let octets: [u8; 16] = bytes
        .try_into()
        .map_err(|_| MappingError::MalformedResponse)?;
    match Ipv6Addr::from(octets).to_ipv4_mapped() {
        Some(address) if !address.is_unspecified() => Ok(address),
        _ => Err(MappingError::Refused),
    }
}

fn result_error(result: u8) -> MappingError {
    match result {
        1 | 4 | 5 | 6 | 9 => MappingError::Unsupported,
        3 | 7 => MappingError::MalformedResponse,
        2 | 8 | 10 | 11..=13 => MappingError::Conflict,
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

    fn map_response(request: &[u8], result: u8, external: u16, address: Ipv4Addr) -> Vec<u8> {
        let mut response = vec![0u8; 60];
        response[0] = PCP_VERSION;
        response[1] = PCP_RESPONSE_FLAG | PCP_OP_MAP;
        response[3] = result;
        response[4..8].copy_from_slice(&3600u32.to_be_bytes());
        response[24..36].copy_from_slice(&request[24..36]);
        response[36] = request[36];
        response[40..42].copy_from_slice(&request[40..42]);
        response[42..44].copy_from_slice(&external.to_be_bytes());
        response[44..60].copy_from_slice(&address.to_ipv6_mapped().octets());
        response
    }

    async fn fixture<F>(count: usize, handler: F) -> (SocketAddr, JoinHandle<()>)
    where
        F: Fn(&[u8]) -> Vec<u8> + Send + 'static,
    {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut buffer = [0u8; 1500];
            for _ in 0..count {
                let (size, peer) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                    .await
                    .unwrap()
                    .unwrap();
                let response = handler(&buffer[..size]);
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
    async fn maps_tcp_and_returns_the_external_address() {
        let (gateway, server) = fixture(1, |request| {
            map_response(request, 0, 6881, "203.0.113.9".parse().unwrap())
        })
        .await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        let mapped = adapter
            .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
            .await
            .unwrap();
        assert_eq!(mapped.external, "203.0.113.9:6881".parse().unwrap());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn maps_udp() {
        let (gateway, server) = fixture(1, |request| {
            map_response(request, 0, 6881, "203.0.113.10".parse().unwrap())
        })
        .await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        let mapped = adapter
            .add(&listener(PortProtocol::Udp), DEFAULT_LEASE)
            .await
            .unwrap();
        assert_eq!(mapped.external, "203.0.113.10:6881".parse().unwrap());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_refusal_is_reported_as_a_conflict() {
        let (gateway, server) = fixture(1, |request| {
            map_response(request, 2, 0, Ipv4Addr::UNSPECIFIED)
        })
        .await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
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
        let deletes = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&deletes);
        let (gateway, server) = fixture(2, move |request| {
            let lifetime = u32::from_be_bytes([request[4], request[5], request[6], request[7]]);
            if lifetime == 0 {
                observed.fetch_add(1, Ordering::SeqCst);
            }
            map_response(request, 0, 7000, "203.0.113.9".parse().unwrap())
        })
        .await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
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
    async fn missing_response_times_out() {
        let (gateway, _server) = silent_fixture().await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(80), 1).unwrap();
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
        let (gateway, server) = fixture(1, |_| vec![0u8; 4]).await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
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
    async fn a_wrong_nonce_is_rejected() {
        let (gateway, server) = fixture(1, |request| {
            let mut response = map_response(request, 0, 6881, "203.0.113.9".parse().unwrap());
            response[24] ^= 0xff;
            response
        })
        .await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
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
        let (gateway, server) = fixture(1, |request| {
            assert_eq!(
                u32::from_be_bytes([request[4], request[5], request[6], request[7]]),
                0
            );
            map_response(request, 0, 6881, "203.0.113.9".parse().unwrap())
        })
        .await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        let mapping = Mapping::new(
            listener(PortProtocol::Tcp),
            MappingProtocol::Pcp,
            "203.0.113.9:6881".parse().unwrap(),
            DEFAULT_LEASE,
        );
        adapter.delete(&mapping).await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn renew_reuses_the_mapped_external_port() {
        let (gateway, server) = fixture(1, |request| {
            assert_eq!(u16::from_be_bytes([request[42], request[43]]), 7000);
            map_response(request, 0, 7000, "203.0.113.11".parse().unwrap())
        })
        .await;
        let adapter = PcpAdapter::new(gateway, Duration::from_millis(300), 2).unwrap();
        let mapping = Mapping::new(
            listener(PortProtocol::Tcp),
            MappingProtocol::Pcp,
            "203.0.113.9:7000".parse().unwrap(),
            DEFAULT_LEASE,
        );
        let mapped = adapter.refresh(&mapping).await.unwrap();
        assert_eq!(mapped.external, "203.0.113.11:7000".parse().unwrap());
        server.await.unwrap();
    }

    #[test]
    fn peer_request_encodes_the_remote_peer() {
        let nonce = [7u8; 12];
        let remote: SocketAddr = "198.51.100.9:7000".parse().unwrap();
        let request =
            encode_peer_request(&listener(PortProtocol::Udp), 6881, 3600, &nonce, remote).unwrap();
        assert_eq!(request.len(), 78);
        assert_eq!(request[1], PCP_OP_PEER);
        assert_eq!(u16::from_be_bytes([request[60], request[61]]), 7000);
        assert_eq!(
            Ipv6Addr::from(<[u8; 16]>::try_from(&request[62..78]).unwrap()).to_ipv4_mapped(),
            Some("198.51.100.9".parse().unwrap())
        );
    }
}
