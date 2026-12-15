#![allow(dead_code)]

pub mod dns;

use std::net::SocketAddr;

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
