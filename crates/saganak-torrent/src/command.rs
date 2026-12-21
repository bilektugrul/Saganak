//! Requests to the engine actor.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::Arc;

use tokio::sync::oneshot;

use crate::TorrentError;
use crate::config::EngineConfig;
use crate::snapshot::Detail;
use crate::status::HashKey;
use crate::storage::TorrentPlacement;

pub type Reply<T> = oneshot::Sender<Result<T, TorrentError>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconfigured {
    Unchanged,
    Restarted,
    WhenIdle,
}

pub struct AddSpec {
    pub key: HashKey,
    pub bytes: Arc<Vec<u8>>,
    pub placement: TorrentPlacement,
    pub wanted: BTreeSet<u32>,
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
    SetFiles {
        key: HashKey,
        wanted: BTreeSet<u32>,
        reply: Reply<()>,
    },
    Watch {
        key: HashKey,
        detail: Detail,
    },
}
