//! Checking a torrent's files again, and asking its trackers for peers again.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use librqbit::{ManagedTorrent, ManagedTorrentState, Session};
use tokio::time::Instant;

use crate::TorrentError;
use crate::engine::{Actor, fetched};
use crate::readd::Return;
use crate::status::HashKey;

const ANNOUNCE_GAP: Duration = Duration::from_secs(60);

/// Lets a paused torrent go on. librqbit forgets a piece whose hash was being checked when it paused: the piece is
/// neither there nor asked for again. Selecting the files anew queues every missing piece.
pub(crate) async fn unpause(session: &Arc<Session>, handle: &Arc<ManagedTorrent>) -> anyhow::Result<()> {
    let unfinished = handle.with_state(|s| matches!(s, ManagedTorrentState::Paused(_))) && !handle.stats().finished;
    if unfinished && let Some(files) = handle.only_files() {
        session.update_only_files(handle, &HashSet::new()).await?;
        session.update_only_files(handle, &files.into_iter().collect()).await?;
    }
    session.unpause(handle).await
}

impl Actor {
    /// Forgets which pieces were there and reads every one again; the torrent goes on or stays paused as it was.
    pub(crate) async fn recheck(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let paused = self
            .torrents
            .get(&key)
            .ok_or(TorrentError::NotLoaded)?
            .paused_at
            .is_some();
        let how = Return {
            trust_resume_data: false,
            paused,
        };
        self.come_back(key, how).await
    }

    /// Pausing and resuming within the session starts its announces over; connected peers come back by themselves.
    /// `false` when it is paused or did so within the last minute.
    pub(crate) async fn reannounce(&mut self, key: HashKey) -> Result<bool, TorrentError> {
        let (session, handle) = self.handle_of(key)?;
        let recent = self
            .torrents
            .get(&key)
            .is_some_and(|t| t.announced_at.is_some_and(|at| at.elapsed() < ANNOUNCE_GAP));
        if recent || handle.live().is_none() {
            return Ok(false);
        }
        let last = fetched(&handle);
        session.pause(&handle).await?;
        unpause(session, &handle).await?;
        if let Some(known) = self.torrents.get_mut(&key) {
            known.counted.paused(last);
            known.announced_at = Some(Instant::now());
        }
        Ok(true)
    }
}
