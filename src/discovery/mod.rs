#![allow(dead_code)]

pub mod dht;
pub mod dns;

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    DnsSeed,
    Dht,
    Pex,
    Static,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Endpoint {
    pub addr: SocketAddr,
    pub source: Source,
}

impl Endpoint {
    pub fn new(addr: SocketAddr, source: Source) -> Self {
        Self { addr, source }
    }
}

pub(crate) fn normalize_endpoints<I>(
    candidates: I,
    source: Source,
    max_endpoints: usize,
    allow_loopback: bool,
) -> Vec<Endpoint>
where
    I: IntoIterator<Item = SocketAddr>,
{
    let mut seen = HashSet::new();
    let mut endpoints = Vec::new();
    for candidate in candidates {
        let addr = SocketAddr::new(normalize_ip(candidate.ip()), candidate.port());
        if !is_allowed(addr, allow_loopback) {
            continue;
        }
        if !seen.insert(addr) {
            continue;
        }
        endpoints.push(Endpoint::new(addr, source));
        if endpoints.len() >= max_endpoints {
            break;
        }
    }
    endpoints
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(address) => address
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(address)),
        other => other,
    }
}

fn is_allowed(addr: SocketAddr, allow_loopback: bool) -> bool {
    if addr.port() == 0 {
        return false;
    }
    match addr.ip() {
        IpAddr::V4(ip) => {
            !(ip.is_unspecified()
                || (!allow_loopback && ip.is_loopback())
                || ip.is_multicast()
                || ip.is_broadcast())
        }
        IpAddr::V6(ip) => {
            !(ip.is_unspecified() || (!allow_loopback && ip.is_loopback()) || ip.is_multicast())
        }
    }
}
