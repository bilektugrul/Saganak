//! Taking a torrent out of the engine while its files are renamed or moved, and bringing it back as it was.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::torrent::SeedStop;
use saganak_torrent::command::Command;

use super::api::TorrentCallError;
use crate::service::{Inner, lock};

const RELEASE_WAIT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct HoldState {
    pub cancelled: AtomicBool,
    pub done: AtomicU64,
    pub total: AtomicU64,
}

/// While it lives the torrent doesn't start and nothing else touches its files.
pub(super) struct Hold {
    inner: Arc<Inner>,
    id: DownloadId,
    pub state: Arc<HoldState>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        lock(&self.inner.torrent.held).remove(&self.id);
    }
}

impl Hold {
    /// `None` when somebody else has it.
    pub fn new(inner: &Arc<Inner>, id: DownloadId) -> Option<Self> {
        let state = Arc::new(HoldState::default());
        let mut held = lock(&inner.torrent.held);
        if held.contains_key(&id) {
            return None;
        }
        held.insert(id, Arc::clone(&state));
        Some(Self {
            inner: Arc::clone(inner),
            id,
            state,
        })
    }

    /// Lets the torrent go on with what it was doing, unless the user stopped it meanwhile.
    pub fn put_back(self, status: Status) {
        let (inner, id) = (Arc::clone(&self.inner), self.id);
        let stopped = self.state.cancelled.load(Ordering::Relaxed);
        inner.repo.update(id, |d| {
            if d.status == Status::Moving {
                d.status = status;
            }
            if !stopped {
                return;
            }
            if d.status == Status::Queued {
                d.status = Status::Paused;
            }
            if let Some(t) = d.torrent.as_mut().filter(|t| t.seed_stop == Some(SeedStop::Waiting)) {
                t.seed_stop = Some(SeedStop::User);
            }
        });
        inner.torrent.live.send_if_modified(|m| m.remove(&id).is_some());
        drop(self);
        if stopped {
            return;
        }
        inner.move_finished(id);
        inner.pump();
        inner.watch_torrents();
    }
}

impl Inner {
    pub(super) fn is_held(&self, id: DownloadId) -> bool {
        lock(&self.torrent.held).contains_key(&id)
    }

    /// Stops moving the torrent's files and brings them back; `false` when they aren't being moved.
    pub(crate) fn cancel_move(&self, id: DownloadId) -> bool {
        let moving = self.repo.with(id, |d| d.status == Status::Moving) == Some(true);
        if let Some(state) = lock(&self.torrent.held).get(&id).filter(|_| moving) {
            state.cancelled.store(true, Ordering::Relaxed);
        }
        moving
    }

    /// Stops what holds the torrent and waits until it is free.
    pub(crate) async fn wait_let_go(&self, id: DownloadId) {
        let held = || lock(&self.torrent.held).get(&id).cloned();
        while let Some(state) = held() {
            state.cancelled.store(true, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Takes the torrent out of the engine; the download comes with the status it goes back to.
    ///
    /// # Errors
    /// Its files are being checked or already changed.
    pub(super) async fn take_out(self: &Arc<Self>, id: DownloadId) -> Result<(Download, Hold), TorrentCallError> {
        let checking = |d: &Download| matches!(d.status, Status::Checking | Status::Metadata | Status::Moving);
        if self.repo.with(id, checking).ok_or(TorrentCallError::NotTorrent)? {
            return Err(TorrentCallError::Busy);
        }
        let hold = Hold::new(self, id).ok_or(TorrentCallError::Busy)?;
        if let Some(run) = self.running(id) {
            run.stop(crate::run::StopReason::Discard);
            run.wait_finished().await;
        }
        self.pause_seeding(id, SeedStop::Waiting);
        self.repo.update(id, |d| {
            if d.status.is_running() {
                d.status = Status::Queued;
            }
        });
        let d = self.repo.get(id).ok_or(TorrentCallError::NotTorrent)?;
        self.release_torrent(&d).await;
        Ok((d, hold))
    }

    /// The engine closes the torrent's files.
    pub(super) async fn release_torrent(&self, d: &Download) {
        let key = d.torrent.as_ref().and_then(|t| t.hash).and_then(|h| h.v1);
        if let (Some(key), Some(engine)) = (key, self.torrent.engine()) {
            let released = engine.call(|reply| Command::Release(key, reply));
            let _ = tokio::time::timeout(RELEASE_WAIT, released).await;
        }
        self.flush_torrent_counters();
        self.take_storage_notes();
        self.torrent.unbind(d.id);
    }
}
