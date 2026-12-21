//! Requests to the engine actor.

use tokio::sync::oneshot;

use crate::TorrentError;
use crate::config::EngineConfig;

pub type Reply<T> = oneshot::Sender<Result<T, TorrentError>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconfigured {
    Unchanged,
    Restarted,
    WhenIdle,
}

pub enum Command {
    Reconfigure(Box<EngineConfig>, Reply<Reconfigured>),
    Stop(Reply<()>),
}
