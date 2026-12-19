#![allow(dead_code)]

pub mod bencode;
pub mod dht;
pub mod dns;
pub mod peer_set;
pub mod pex;
pub mod pipeline;
pub mod stats;

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    DnsSeed,
    Dht,
    Pex,
    Static,
}

impl Source {
    pub fn priority(self) -> u8 {
        // Endpoints from an explicit configuration are the most trusted,
        // followed by the operator-provided DNS seeds. DHT and especially PEX
        // are peer-supplied and must not outrank them.
        match self {
            Source::Static => 3,
            Source::DnsSeed => 2,
            Source::Dht => 1,
            Source::Pex => 0,
        }
    }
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
        let Some(addr) = normalize_addr(candidate, allow_loopback) else {
            continue;
        };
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

pub(crate) fn normalize_addr(addr: SocketAddr, allow_loopback: bool) -> Option<SocketAddr> {
    let addr = SocketAddr::new(normalize_ip(addr.ip()), addr.port());
    is_allowed(addr, allow_loopback).then_some(addr)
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
