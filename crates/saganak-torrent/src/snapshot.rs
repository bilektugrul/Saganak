//! What the app sees of each torrent, refreshed often but cheaply.

use std::collections::HashMap;
use std::sync::Arc;

use crate::status::HashKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineTorrentState {
    Initializing,
    Live,
    Paused,
    Error(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PeerCounts {
    pub connected: u32,
    pub connecting: u32,
    pub seeders: u32,
    pub seen: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorrentSnapshot {
    pub state: EngineTorrentState,
    pub have: u64,
    /// Of the whole torrent, complete and checked.
    pub done: u64,
    /// Came already, but in pieces that aren't complete and checked.
    pub arriving: u64,
    pub total: u64,
    pub selected: u64,
    pub down_bps: u64,
    pub up_bps: u64,
    pub uploaded_session: u64,
    /// Counted over its pauses, like `fetched_session`, until it is checked again or leaves the engine.
    pub downloaded_session: u64,
    /// Everything peers sent, also what was of no use.
    pub fetched_session: u64,
    /// What the pieces that aren't complete and checked hold on disk.
    pub unfinished: u64,
    pub peers: PeerCounts,
    /// All wanted files are here.
    pub finished: bool,
    /// The files asked for now are here, though others are wanted too.
    pub open_done: bool,
    pub checked: u64,
    pub pieces_done: u64,
    pub buckets: Option<Arc<[u8]>>,
    pub file_progress: Option<Arc<[u64]>>,
}

/// What a view of the app wants beyond the list's numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    List,
    Files,
    Pieces,
}

pub type Snapshots = HashMap<HashKey, TorrentSnapshot>;

pub const BUCKETS: usize = 64;
