//! What the details of one torrent show, asked for only while they are open.

use std::sync::Arc;

use saganak_net::countries::Country;

/// Which pieces are there, one bit each from the highest down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PieceMap {
    pub have: Arc<[u8]>,
    pub total: u32,
    /// The pieces that began to come but aren't checked yet.
    pub arriving: Arc<[u32]>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerRow {
    pub addr: String,
    pub client: Option<String>,
    /// `TCP` or `µTP`.
    pub kind: Option<String>,
    pub encrypted: bool,
    pub incoming: bool,
    pub downloaded: u64,
    pub uploaded: u64,
    pub down_bps: u64,
    pub up_bps: u64,
    pub pieces: u32,
    pub errors: u32,
    /// Not known to the engine; the service fills it in.
    pub country: Option<Country>,
}
