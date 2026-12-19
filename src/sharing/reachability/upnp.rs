use super::mapping::{
    io_error, is_local_ipv4, validate_lease, validate_listener, Listener, MappedEndpoint, Mapping,
    MappingError, MappingProtocol, PortProtocol, ProtocolAdapter,
};
use async_trait::async_trait;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

const SSDP_ADDRESS: &str = "239.255.255.250:1900";
const MAX_HTTP_BYTES: usize = 64 * 1024;

pub struct HttpUrl {
    pub host: Ipv4Addr,
    pub port: u16,
    pub path: String,
}

enum SoapOutcome {
    Ok(String),
    Fault(u16),
}

#[derive(Debug)]
pub struct UpnpGateway {
    control_url: String,
    service_type: String,
    timeout: Duration,
}

impl UpnpGateway {
    pub async fn discover(scan_timeout: Duration) -> Result<Self, MappingError> {
        if scan_timeout.is_zero() {
            return Err(MappingError::InvalidInput(
                "SSDP timeout must be non-zero".to_string(),
            ));
        }
        let socket = UdpSocket::bind("0.0.0.0:0").await.map_err(io_error)?;
        let search = "M-SEARCH * HTTP/1.1\r\n\
            HOST: 239.255.255.250:1900\r\n\
            MAN: \"ssdp:discover\"\r\n\
            MX: 1\r\n\
            ST: ssdp:all\r\n\r\n";
        socket
            .send_to(search.as_bytes(), SSDP_ADDRESS)
            .await
            .map_err(io_error)?;
        let deadline = Instant::now() + scan_timeout;
        let mut buffer = [0u8; 2048];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(MappingError::NoGateway);
            }
            match timeout(remaining, socket.recv_from(&mut buffer)).await {
                Ok(Ok((size, sender))) => {
                    if let Some(location) = parse_ssdp_location(&buffer[..size]) {
                        // SSDP is unauthenticated: only accept a description
                        // hosted by the same private host that sent the
                        // datagram. This prevents a spoofed response from
                        // steering the gateway discovery at an arbitrary URL.
                        let Ok(url) = parse_http_url(&location) else {
                            continue;
                        };
                        if IpAddr::V4(url.host) != sender.ip() || !is_local_ipv4(url.host) {
                            continue;
                        }
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            return Err(MappingError::NoGateway);
                        }
                        if let Ok(gateway) = Self::from_description(&location, remaining).await {
                            return Ok(gateway);
                        }
                    }
                }
                Ok(Err(error)) => return Err(io_error(error)),
                Err(_) => return Err(MappingError::NoGateway),
            }
        }
    }

    pub async fn from_description(
        location: &str,
        action_timeout: Duration,
    ) -> Result<Self, MappingError> {
        if action_timeout.is_zero() {
            return Err(MappingError::InvalidInput(
                "UPnP timeout must be non-zero".to_string(),
            ));
        }
        parse_http_url(location)?;
        let (status, body) = http_request(location, "GET", None, "", action_timeout).await?;
        if status != 200 {
            return Err(MappingError::NoGateway);
        }
        let (service_type, control_url) = find_service(&body).ok_or(MappingError::NoGateway)?;
        if control_url.trim().is_empty() {
            return Err(MappingError::MalformedResponse);
        }
        let control_url = resolve_control_url(location, &control_url)?;
        Ok(Self {
            control_url,
            service_type,
            timeout: action_timeout,
        })
    }

    async fn soap_action(
        &self,
        action: &str,
        arguments: &str,
    ) -> Result<SoapOutcome, MappingError> {
        let envelope = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
             <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
             <u:{action} xmlns:u=\"{}\">{arguments}</u:{action}></s:Body></s:Envelope>",
            self.service_type
        );
        let soap_action = format!("{}#{action}", self.service_type);
        let (status, body) = http_request(
            &self.control_url,
            "POST",
            Some(&soap_action),
            &envelope,
            self.timeout,
        )
        .await?;
        if status == 200 {
            return Ok(SoapOutcome::Ok(body));
        }
        match soap_error_code(&body) {
            Some(code) => Ok(SoapOutcome::Fault(code)),
            None => Err(MappingError::Refused),
        }
    }

    async fn existing_mapping(
        &self,
        external_port: u16,
        protocol: PortProtocol,
    ) -> Result<Option<(IpAddr, u16)>, MappingError> {
        let arguments = format!(
            "<NewRemoteHost></NewRemoteHost>\
             <NewExternalPort>{external_port}</NewExternalPort>\
             <NewProtocol>{}</NewProtocol>",
            upnp_protocol(protocol)
        );
        match self
            .soap_action("GetSpecificPortMappingEntry", &arguments)
            .await?
        {
            SoapOutcome::Fault(714) => Ok(None),
            SoapOutcome::Fault(code) => Err(upnp_error(code)),
            SoapOutcome::Ok(body) => {
                let client =
                    tag_text(&body, "NewInternalClient").ok_or(MappingError::MalformedResponse)?;
                let port =
                    tag_text(&body, "NewInternalPort").ok_or(MappingError::MalformedResponse)?;
                let address = client
                    .parse::<IpAddr>()
                    .map_err(|_| MappingError::MalformedResponse)?;
                let port = port
                    .parse::<u16>()
                    .map_err(|_| MappingError::MalformedResponse)?;
                Ok(Some((address, port)))
            }
        }
    }

    async fn ensure_no_conflict(&self, listener: &Listener) -> Result<(), MappingError> {
        match self
            .existing_mapping(listener.addr.port(), listener.protocol)
            .await?
        {
            Some((address, port))
                if address == listener.addr.ip() && port == listener.addr.port() =>
            {
                Ok(())
            }
            Some(_) => Err(MappingError::Conflict),
            None => Ok(()),
        }
    }

    async fn add_mapping(
        &self,
        listener: &Listener,
        external_port: u16,
        lease: Duration,
    ) -> Result<(), MappingError> {
        let arguments = format!(
            "<NewRemoteHost></NewRemoteHost>\
             <NewExternalPort>{external_port}</NewExternalPort>\
             <NewProtocol>{}</NewProtocol>\
             <NewInternalPort>{}</NewInternalPort>\
             <NewInternalClient>{}</NewInternalClient>\
             <NewEnabled>1</NewEnabled>\
             <NewPortMappingDescription>arca-sharing</NewPortMappingDescription>\
             <NewLeaseDuration>{}</NewLeaseDuration>",
            upnp_protocol(listener.protocol),
            listener.addr.port(),
            listener.addr.ip(),
            lease.as_secs()
        );
        match self.soap_action("AddPortMapping", &arguments).await? {
            SoapOutcome::Ok(_) => Ok(()),
            SoapOutcome::Fault(code) => Err(upnp_error(code)),
        }
    }

    async fn delete_mapping(
        &self,
        external_port: u16,
        protocol: PortProtocol,
    ) -> Result<(), MappingError> {
        let arguments = format!(
            "<NewRemoteHost></NewRemoteHost>\
             <NewExternalPort>{external_port}</NewExternalPort>\
             <NewProtocol>{}</NewProtocol>",
            upnp_protocol(protocol)
        );
        match self.soap_action("DeletePortMapping", &arguments).await? {
            SoapOutcome::Ok(_) | SoapOutcome::Fault(714) => Ok(()),
            SoapOutcome::Fault(code) => Err(upnp_error(code)),
        }
    }

    async fn external_address(&self) -> Result<Ipv4Addr, MappingError> {
        let body = match self.soap_action("GetExternalIPAddress", "").await? {
            SoapOutcome::Ok(body) => body,
            SoapOutcome::Fault(code) => return Err(upnp_error(code)),
        };
        let value =
            tag_text(&body, "NewExternalIPAddress").ok_or(MappingError::MalformedResponse)?;
        let address = value
            .parse::<Ipv4Addr>()
            .map_err(|_| MappingError::Refused)?;
        if address.is_unspecified() {
            return Err(MappingError::Refused);
        }
        Ok(address)
    }
}

pub struct UpnpAdapter {
    gateway: UpnpGateway,
}

impl UpnpAdapter {
    pub fn new(gateway: UpnpGateway) -> Self {
        Self { gateway }
    }
}

#[async_trait]
impl ProtocolAdapter for UpnpAdapter {
    fn protocol(&self) -> MappingProtocol {
        MappingProtocol::Upnp
    }

    async fn add(
        &self,
        listener: &Listener,
        lease: Duration,
    ) -> Result<MappedEndpoint, MappingError> {
        validate_listener(listener)?;
        validate_lease(lease)?;
        self.gateway.ensure_no_conflict(listener).await?;
        self.gateway
            .add_mapping(listener, listener.addr.port(), lease)
            .await?;
        let address = match self.gateway.external_address().await {
            Ok(address) => address,
            Err(error) => {
                let _ = self
                    .gateway
                    .delete_mapping(listener.addr.port(), listener.protocol)
                    .await;
                return Err(error);
            }
        };
        Ok(MappedEndpoint {
            external: SocketAddr::new(IpAddr::V4(address), listener.addr.port()),
            lease,
        })
    }

    async fn refresh(&self, mapping: &Mapping) -> Result<MappedEndpoint, MappingError> {
        validate_lease(mapping.lease)?;
        self.gateway.ensure_no_conflict(&mapping.listener).await?;
        self.gateway
            .add_mapping(
                &mapping.listener,
                mapping.listener.addr.port(),
                mapping.lease,
            )
            .await?;
        let address = match self.gateway.external_address().await {
            Ok(address) => address,
            Err(error) => {
                let _ = self
                    .gateway
                    .delete_mapping(mapping.listener.addr.port(), mapping.listener.protocol)
                    .await;
                return Err(error);
            }
        };
        Ok(MappedEndpoint {
            external: SocketAddr::new(IpAddr::V4(address), mapping.listener.addr.port()),
            lease: mapping.lease,
        })
    }

    async fn delete(&self, mapping: &Mapping) -> Result<(), MappingError> {
        self.gateway
            .delete_mapping(mapping.external.port(), mapping.listener.protocol)
            .await
    }
}

fn upnp_protocol(protocol: PortProtocol) -> &'static str {
    match protocol {
        PortProtocol::Tcp => "TCP",
        PortProtocol::Udp => "UDP",
    }
}

pub fn parse_http_url(url: &str) -> Result<HttpUrl, MappingError> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| MappingError::InvalidInput("gateway URL must use http".to_string()))?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => {
            let port = port
                .parse::<u16>()
                .map_err(|_| MappingError::MalformedResponse)?;
            (host, port)
        }
        None => (authority, 80),
    };
    let host = host.parse::<Ipv4Addr>().map_err(|_| {
        MappingError::InvalidInput("gateway URL host must be an IPv4 literal".to_string())
    })?;
    if port == 0 {
        return Err(MappingError::InvalidInput(
            "gateway URL port must be non-zero".to_string(),
        ));
    }
    if !is_local_ipv4(host) {
        return Err(MappingError::InvalidInput(
            "gateway URL must be a local, private or link-local address".to_string(),
        ));
    }
    Ok(HttpUrl {
        host,
        port,
        path: path.to_string(),
    })
}

fn resolve_control_url(location: &str, control: &str) -> Result<String, MappingError> {
    let base = parse_http_url(location)?;
    if control.starts_with("http://") {
        let resolved = parse_http_url(control)?;
        if resolved.host != base.host {
            return Err(MappingError::MalformedResponse);
        }
        return Ok(control.to_string());
    }
    let origin = format!("http://{}:{}", base.host, base.port);
    if control.starts_with('/') {
        return Ok(format!("{origin}{control}"));
    }
    let prefix = location
        .rsplit_once('/')
        .map(|(prefix, _)| prefix)
        .unwrap_or(location);
    Ok(format!("{prefix}/{control}"))
}

pub fn parse_ssdp_location(message: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(message);
    for line in text.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("location") {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

pub fn tag_text<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim())
}

pub fn find_service(xml: &str) -> Option<(String, String)> {
    let mut rest = xml;
    while let Some(start) = rest.find("<service>") {
        let after = &rest[start + "<service>".len()..];
        let end = after.find("</service>")?;
        let block = &after[..end];
        if let (Some(service_type), Some(control_url)) = (
            tag_text(block, "serviceType"),
            tag_text(block, "controlURL"),
        ) {
            if service_type.contains("WANIPConnection") || service_type.contains("WANPPPConnection")
            {
                return Some((service_type.to_string(), control_url.to_string()));
            }
        }
        rest = &after[end + "</service>".len()..];
    }
    None
}

fn soap_error_code(body: &str) -> Option<u16> {
    tag_text(body, "errorCode").and_then(|value| value.parse().ok())
}

fn upnp_error(code: u16) -> MappingError {
    match code {
        718 => MappingError::Conflict,
        _ => MappingError::Refused,
    }
}

async fn http_request(
    url: &str,
    method: &str,
    soap_action: Option<&str>,
    body: &str,
    request_timeout: Duration,
) -> Result<(u16, String), MappingError> {
    let url = parse_http_url(url)?;
    let address = SocketAddr::new(IpAddr::V4(url.host), url.port);
    let mut stream = match timeout(request_timeout, TcpStream::connect(address)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => return Err(io_error(error)),
        Err(_) => return Err(MappingError::Timeout),
    };
    let mut request = format!(
        "{method} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n",
        url.path, url.host, url.port
    );
    if let Some(action) = soap_action {
        request.push_str("Content-Type: text/xml; charset=\"utf-8\"\r\n");
        request.push_str(&format!("SOAPAction: \"{action}\"\r\n"));
    }
    if method == "POST" {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    request.push_str(body);
    match timeout(request_timeout, stream.write_all(request.as_bytes())).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return Err(io_error(error)),
        Err(_) => return Err(MappingError::Timeout),
    }
    read_http_response(&mut stream, request_timeout).await
}

async fn read_http_response(
    stream: &mut TcpStream,
    read_timeout: Duration,
) -> Result<(u16, String), MappingError> {
    let deadline = Instant::now() + read_timeout;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(MappingError::Timeout);
        }
        let size = match timeout(remaining, stream.read(&mut chunk)).await {
            Ok(Ok(size)) => size,
            Ok(Err(error)) => return Err(io_error(error)),
            Err(_) => return Err(MappingError::Timeout),
        };
        if size == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..size]);
        if buffer.len() > MAX_HTTP_BYTES {
            return Err(MappingError::MalformedResponse);
        }
        if response_complete(&buffer) {
            break;
        }
    }
    parse_http_response(&buffer)
}

fn header_end(buffer: &[u8]) -> Option<usize> {
    buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
}

fn content_length(headers: &str) -> Option<usize> {
    headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            value.trim().parse().ok()
        } else {
            None
        }
    })
}

fn response_complete(buffer: &[u8]) -> bool {
    let Some(end) = header_end(buffer) else {
        return false;
    };
    let headers = String::from_utf8_lossy(&buffer[..end]);
    match content_length(&headers) {
        Some(length) => end
            .checked_add(length)
            .is_some_and(|total| buffer.len() >= total),
        None => false,
    }
}

pub fn parse_http_response(buffer: &[u8]) -> Result<(u16, String), MappingError> {
    let end = header_end(buffer).ok_or(MappingError::MalformedResponse)?;
    let headers = String::from_utf8_lossy(&buffer[..end]);
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or(MappingError::MalformedResponse)?;
    let body = String::from_utf8_lossy(&buffer[end..]).into_owned();
    Ok((status, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sharing::reachability::mapping::DEFAULT_LEASE;
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    fn listener(protocol: PortProtocol) -> Listener {
        Listener::new("192.168.1.10:6881".parse().unwrap(), protocol)
    }

    fn description(control: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?><root><device><serviceList><service>\
             <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>\
             <controlURL>{control}</controlURL>\
             </service></serviceList></device></root>"
        )
    }

    fn envelope(inner: &str) -> String {
        format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
             <s:Body>{inner}</s:Body></s:Envelope>"
        )
    }

    fn soap_ok(action: &str) -> String {
        envelope(&format!(
            "<u:{action}Response xmlns:u=\"urn:schemas-upnp-org:service:WANIPConnection:1\">\
             </u:{action}Response>"
        ))
    }

    fn soap_fault(code: u16) -> String {
        envelope(&format!(
            "<s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring>\
             <detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\">\
             <errorCode>{code}</errorCode><errorDescription>error</errorDescription>\
             </UPnPError></detail></s:Fault>"
        ))
    }

    fn mapping_entry(client: &str, port: u16) -> String {
        envelope(&format!(
            "<u:GetSpecificPortMappingEntryResponse \
             xmlns:u=\"urn:schemas-upnp-org:service:WANIPConnection:1\">\
             <NewInternalClient>{client}</NewInternalClient>\
             <NewInternalPort>{port}</NewInternalPort>\
             </u:GetSpecificPortMappingEntryResponse>"
        ))
    }

    fn external_address(address: &str) -> String {
        envelope(&format!(
            "<u:GetExternalIPAddressResponse \
             xmlns:u=\"urn:schemas-upnp-org:service:WANIPConnection:1\">\
             <NewExternalIPAddress>{address}</NewExternalIPAddress>\
             </u:GetExternalIPAddressResponse>"
        ))
    }

    async fn read_request(stream: &mut TcpStream) {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let size = timeout(Duration::from_secs(2), stream.read(&mut chunk))
                .await
                .unwrap()
                .unwrap();
            if size == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..size]);
            let Some(end) = header_end(&buffer) else {
                continue;
            };
            let headers = String::from_utf8_lossy(&buffer[..end]);
            let length = content_length(&headers).unwrap_or(0);
            if buffer.len() >= end + length {
                break;
            }
        }
    }

    async fn spawn_http(responses: Vec<(u16, String)>) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            for (status, body) in responses {
                let (mut stream, _) = timeout(Duration::from_secs(2), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
                read_request(&mut stream).await;
                let reason = if status == 200 {
                    "OK"
                } else {
                    "Internal Server Error"
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: text/xml\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
                stream.flush().await.unwrap();
            }
        });
        (address, task)
    }

    async fn spawn_silent() -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut stream, _) = timeout(Duration::from_secs(2), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut buffer = [0u8; 1024];
            let _ = stream.read(&mut buffer).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
        });
        (address, task)
    }

    #[tokio::test]
    async fn maps_with_conflict_check_and_external_address() {
        let (address, server) = spawn_http(vec![
            (200, description("/control")),
            (500, soap_fault(714)),
            (200, soap_ok("AddPortMapping")),
            (200, external_address("203.0.113.7")),
        ])
        .await;
        let location = format!("http://{address}/desc.xml");
        let gateway = UpnpGateway::from_description(&location, Duration::from_millis(300))
            .await
            .unwrap();
        let adapter = UpnpAdapter::new(gateway);
        let mapped = adapter
            .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
            .await
            .unwrap();
        assert_eq!(mapped.external, "203.0.113.7:6881".parse().unwrap());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn another_services_mapping_is_a_conflict() {
        let (address, server) = spawn_http(vec![
            (200, description("/control")),
            (200, mapping_entry("192.168.1.99", 6881)),
        ])
        .await;
        let location = format!("http://{address}/desc.xml");
        let gateway = UpnpGateway::from_description(&location, Duration::from_millis(300))
            .await
            .unwrap();
        let adapter = UpnpAdapter::new(gateway);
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
    async fn an_existing_identical_mapping_is_reused() {
        let (address, server) = spawn_http(vec![
            (200, description("/control")),
            (200, mapping_entry("192.168.1.10", 6881)),
            (200, soap_ok("AddPortMapping")),
            (200, external_address("203.0.113.8")),
        ])
        .await;
        let location = format!("http://{address}/desc.xml");
        let gateway = UpnpGateway::from_description(&location, Duration::from_millis(300))
            .await
            .unwrap();
        let adapter = UpnpAdapter::new(gateway);
        let mapped = adapter
            .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
            .await
            .unwrap();
        assert_eq!(mapped.external, "203.0.113.8:6881".parse().unwrap());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_refused_mapping_is_reported() {
        let (address, server) = spawn_http(vec![
            (200, description("/control")),
            (500, soap_fault(714)),
            (500, soap_fault(501)),
        ])
        .await;
        let location = format!("http://{address}/desc.xml");
        let gateway = UpnpGateway::from_description(&location, Duration::from_millis(300))
            .await
            .unwrap();
        let adapter = UpnpAdapter::new(gateway);
        assert_eq!(
            adapter
                .add(&listener(PortProtocol::Tcp), DEFAULT_LEASE)
                .await
                .unwrap_err(),
            MappingError::Refused
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_soap_conflict_is_reported() {
        let (address, server) = spawn_http(vec![
            (200, description("/control")),
            (500, soap_fault(714)),
            (500, soap_fault(718)),
        ])
        .await;
        let location = format!("http://{address}/desc.xml");
        let gateway = UpnpGateway::from_description(&location, Duration::from_millis(300))
            .await
            .unwrap();
        let adapter = UpnpAdapter::new(gateway);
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
    async fn an_external_address_failure_removes_the_created_mapping() {
        let (address, server) = spawn_http(vec![
            (200, description("/control")),
            (500, soap_fault(714)),
            (200, soap_ok("AddPortMapping")),
            (200, envelope("")),
            (200, soap_ok("DeletePortMapping")),
        ])
        .await;
        let location = format!("http://{address}/desc.xml");
        let gateway = UpnpGateway::from_description(&location, Duration::from_millis(300))
            .await
            .unwrap();
        let adapter = UpnpAdapter::new(gateway);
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
    async fn delete_is_idempotent_for_a_missing_mapping() {
        let (address, server) =
            spawn_http(vec![(200, description("/control")), (500, soap_fault(714))]).await;
        let location = format!("http://{address}/desc.xml");
        let gateway = UpnpGateway::from_description(&location, Duration::from_millis(300))
            .await
            .unwrap();
        let adapter = UpnpAdapter::new(gateway);
        let mapping = Mapping::new(
            listener(PortProtocol::Tcp),
            MappingProtocol::Upnp,
            "203.0.113.7:6881".parse().unwrap(),
            DEFAULT_LEASE,
        );
        adapter.delete(&mapping).await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_zero_lease_is_refused() {
        let (address, server) = spawn_http(vec![(200, description("/control"))]).await;
        let location = format!("http://{address}/desc.xml");
        let gateway = UpnpGateway::from_description(&location, Duration::from_millis(300))
            .await
            .unwrap();
        let adapter = UpnpAdapter::new(gateway);
        assert_eq!(
            adapter
                .add(&listener(PortProtocol::Tcp), Duration::ZERO)
                .await
                .unwrap_err(),
            MappingError::InvalidInput("mapping lease must be non-zero".to_string())
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_silent_description_times_out() {
        let (address, _server) = spawn_silent().await;
        let location = format!("http://{address}/desc.xml");
        assert_eq!(
            UpnpGateway::from_description(&location, Duration::from_millis(80))
                .await
                .unwrap_err(),
            MappingError::Timeout
        );
    }

    #[tokio::test]
    async fn a_description_without_a_control_url_is_rejected() {
        let (address, server) = spawn_http(vec![(200, "<root></root>".to_string())]).await;
        let location = format!("http://{address}/desc.xml");
        assert_eq!(
            UpnpGateway::from_description(&location, Duration::from_millis(300))
                .await
                .unwrap_err(),
            MappingError::NoGateway
        );
        server.await.unwrap();
    }

    #[test]
    fn ssdp_location_is_parsed() {
        let message = b"HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.1:5000/desc.xml\r\n\r\n";
        assert_eq!(
            parse_ssdp_location(message),
            Some("http://192.168.1.1:5000/desc.xml".to_string())
        );
        assert_eq!(parse_ssdp_location(b"HTTP/1.1 200 OK\r\n\r\n"), None);
    }

    #[test]
    fn gateway_urls_must_be_local_http_ipv4() {
        assert!(parse_http_url("https://127.0.0.1/desc.xml").is_err());
        assert!(parse_http_url("http://8.8.8.8/desc.xml").is_err());
        assert!(parse_http_url("http://127.0.0.1:0/desc.xml").is_err());
        let url = parse_http_url("http://192.168.1.1:5000/desc.xml").unwrap();
        assert_eq!(url.host, "192.168.1.1".parse::<Ipv4Addr>().unwrap());
        assert_eq!(url.port, 5000);
        assert_eq!(url.path, "/desc.xml");
    }

    #[test]
    fn absolute_control_url_must_stay_on_the_gateway_host() {
        let location = "http://192.168.1.1:5000/desc.xml";
        assert_eq!(
            resolve_control_url(location, "http://192.168.1.1:5000/control").unwrap(),
            "http://192.168.1.1:5000/control"
        );
        assert_eq!(
            resolve_control_url(location, "http://127.0.0.1:9000/control").unwrap_err(),
            MappingError::MalformedResponse
        );
        assert_eq!(
            resolve_control_url(location, "/control").unwrap(),
            "http://192.168.1.1:5000/control"
        );
    }

    #[test]
    fn response_completion_rejects_overflowing_content_length() {
        let overflow = b"HTTP/1.1 200 OK\r\nContent-Length: 18446744073709551615\r\n\r\n";
        assert!(!response_complete(overflow));
        let complete = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        assert!(response_complete(complete));
    }
}
