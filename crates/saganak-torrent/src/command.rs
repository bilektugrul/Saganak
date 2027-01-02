//! Requests to the engine actor.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::Arc;

use saganak_domain::torrent::PieceOrder;
use saganak_domain::torrent::magnet::Magnet;
use tokio::sync::{oneshot, watch};

use crate::TorrentError;
use crate::change::{Applied, Change};
use crate::config::EngineConfig;
use crate::details::{PeerRow, PieceMap};
use crate::lookup::LookupProgress;
use crate::snapshot::Detail;
use crate::status::HashKey;
use crate::storage::TorrentPlacement;

pub type Reply<T> = oneshot::Sender<Result<T, TorrentError>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconfigured {
    Unchanged,
    /// Running torrents follow without a restart.
    Followed,
    Restarted,
    WhenIdle,
}

pub struct AddSpec {
    pub key: HashKey,
    pub bytes: Arc<Vec<u8>>,
    pub placement: TorrentPlacement,
    pub wanted: BTreeSet<u32>,
    /// The wanted files to ask for first; `None` for all.
    pub open: Option<BTreeSet<u32>>,
    /// The engine's own number for each file's priority; without one a wanted file gets the normal one.
    pub priorities: Vec<u8>,
    pub order: PieceOrder,
    pub paused: bool,
    pub peers: Vec<SocketAddr>,
    pub down_bps: Option<NonZeroU32>,
    pub up_bps: Option<NonZeroU32>,
    pub peer_limit: u16,
}

pub enum Command {
    Reconfigure(Box<EngineConfig>, Reply<Reconfigured>),
    Stop(Reply<()>),
    Add(Box<AddSpec>, Reply<()>),
    /// Paused inside the engine: resuming needs no check.
    Pause(HashKey, Reply<()>),
    Resume(HashKey, Reply<()>),
    /// Leaves the engine keeping its resume data.
    Release(HashKey, Reply<()>),
    /// Leaves the engine and forgets its resume data.
    Remove(HashKey, Reply<()>),
    /// Reads every piece again.
    Recheck(HashKey, Reply<()>),
    /// `false` when it is paused or announced a moment ago.
    Reannounce(HashKey, Reply<bool>),
    Pieces(HashKey, Reply<PieceMap>),
    Peers(HashKey, Reply<Vec<PeerRow>>),
    /// How many peers have each piece.
    Availability(HashKey, Reply<Vec<i32>>),
    /// Peers a tracker named, for a torrent or a lookup.
    AddPeers {
        key: HashKey,
        peers: Vec<SocketAddr>,
        private: bool,
    },
    /// The system's addresses changed, so what listens on the old ones is of no use.
    ReopenSockets,
    /// For all torrents together, in bytes per second; 0 is no limit.
    SetSessionLimits {
        down: u64,
        up: u64,
    },
    /// Changes limits, peers or trackers; several within two seconds are applied at once.
    Apply {
        key: HashKey,
        changes: Vec<Change>,
        reply: Reply<Applied>,
    },
    SetFiles {
        key: HashKey,
        wanted: BTreeSet<u32>,
        priorities: Vec<u8>,
        reply: Reply<()>,
    },
    SetOrder {
        key: HashKey,
        order: PieceOrder,
        reply: Reply<()>,
    },
    /// Which of the wanted files are asked for now; `None` for all.
    SetOpen {
        key: HashKey,
        open: Option<BTreeSet<u32>>,
        reply: Reply<()>,
    },
    Watch {
        key: HashKey,
        detail: Detail,
    },
    /// Fetches a magnet's `.torrent` bytes; dropping the reply's receiver or `CancelLookup` stops it.
    Lookup {
        request: u64,
        magnet: Box<Magnet>,
        progress: watch::Sender<LookupProgress>,
        reply: Reply<Arc<Vec<u8>>>,
    },
    CancelLookup {
        request: u64,
    },
}
