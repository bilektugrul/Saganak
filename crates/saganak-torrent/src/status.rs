//! What the engine tells the rest of the app.

use std::net::SocketAddr;

/// A torrent's v1 info hash.
pub type HashKey = [u8; 20];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct EngineStatus {
    pub running: bool,
    pub listen: Option<SocketAddr>,
    pub utp: bool,
    pub dht_nodes: usize,
    pub port_mapped: Option<bool>,
    pub incoming_seen: bool,
    /// Connections refused because of the block list since the engine started.
    pub blocked: u64,
    pub pending_reconfigure: bool,
    pub start_error: Option<StartError>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    PortBusy(u16),
    Blocklist(String),
    Dht(String),
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    Started,
    Stopped,
}
