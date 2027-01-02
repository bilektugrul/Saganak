//! Changing a running torrent's limits, peers or trackers. The engine reads them only when a torrent is added, so it
//! leaves the session and comes back with its resume data, which takes moments and checks nothing.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, ManagedTorrentState};
use tokio::time::Instant;

use crate::TorrentError;
use crate::command::Reply;
use crate::counted::Counted;
use crate::engine::{Actor, Known, has_failed, id};
use crate::status::HashKey;

/// Changes made within this time are applied together.
const GATHER: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_millis(500);
/// How long the list keeps showing a torrent as before while it comes back.
const SETTLES: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Limits {
        down: Option<NonZeroU32>,
        up: Option<NonZeroU32>,
    },
    /// 0 follows the settings.
    PeerLimit(u16),
    AddPeers(Vec<SocketAddr>),
    /// The `.torrent` rewritten with other trackers or web seeds.
    SetTorrent(Arc<Vec<u8>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Unchanged,
    Readded,
    /// The files are being checked; it follows by itself afterwards.
    Deferred,
    /// The torrent is paused and takes the change along when it resumes.
    AfterResume,
}

/// What a torrent is added with, kept so it can be added again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Terms {
    pub bytes: Arc<Vec<u8>>,
    pub peers: Vec<SocketAddr>,
    pub down_bps: Option<NonZeroU32>,
    pub up_bps: Option<NonZeroU32>,
    pub peer_limit: u16,
}

impl Terms {
    /// Whether anything changed.
    fn take(&mut self, change: Change) -> bool {
        let before = self.clone();
        match change {
            Change::Limits { down, up } => {
                self.down_bps = down;
                self.up_bps = up;
            }
            Change::PeerLimit(limit) => self.peer_limit = limit,
            Change::AddPeers(peers) => {
                for peer in peers {
                    if !self.peers.contains(&peer) {
                        self.peers.push(peer);
                    }
                }
            }
            Change::SetTorrent(bytes) => self.bytes = bytes,
        }
        *self != before
    }
}

/// Changes a torrent in the session doesn't follow yet.
#[derive(Default)]
pub(crate) struct Waiting {
    /// When to add it again; `None` when nothing waits, or it is paused.
    pub due: Option<Instant>,
    pub changed: bool,
    pub replies: Vec<Reply<Applied>>,
}

impl Waiting {
    fn answer(&mut self, applied: Applied) {
        for reply in self.replies.drain(..) {
            let _ = reply.send(Ok(applied));
        }
    }
}

/// How a torrent comes back into the session.
#[derive(Clone, Copy)]
pub(crate) struct Return {
    /// Off, every piece is read again.
    pub trust_resume_data: bool,
    pub paused: bool,
}

impl Known {
    /// It is added again soon, or when it resumes.
    pub(crate) fn change_waits(&mut self) {
        self.waiting.changed = true;
        if self.paused_at.is_none() {
            self.waiting.due.get_or_insert_with(|| Instant::now() + GATHER);
        }
    }
}

/// The connected peers we reached ourselves; the address of one that came to us leads nowhere.
// The filter type librqbit takes here isn't exported, so it can't be named.
#[allow(clippy::default_trait_access)]
fn reached(handle: &ManagedTorrent) -> Vec<SocketAddr> {
    handle.live().map_or_default(|live| {
        live.per_peer_stats_snapshot(Default::default())
            .peers
            .into_iter()
            .filter(|(_, peer)| peer.counters.connections > 0)
            .filter_map(|(addr, _)| addr.parse().ok())
            .collect()
    })
}

impl Actor {
    pub(crate) fn change(&mut self, key: HashKey, changes: Vec<Change>, reply: Reply<Applied>) {
        let Some(known) = self.torrents.get_mut(&key) else {
            let _ = reply.send(Err(TorrentError::NotLoaded));
            return;
        };
        let mut different = false;
        for change in changes {
            different |= known.terms.take(change);
        }
        if !different && !known.waiting.changed {
            let _ = reply.send(Ok(Applied::Unchanged));
            return;
        }
        known.change_waits();
        known.waiting.replies.push(reply);
        if known.paused_at.is_some() {
            known.waiting.answer(Applied::AfterResume);
        }
    }

    pub(crate) fn next_readd(&self) -> Option<Instant> {
        self.torrents.values().filter_map(|t| t.waiting.due).min()
    }

    pub(crate) async fn apply_changes(&mut self) {
        let now = Instant::now();
        let due: Vec<HashKey> = self
            .torrents
            .iter()
            .filter(|(_, t)| t.waiting.due.is_some_and(|at| at <= now))
            .map(|(key, _)| *key)
            .collect();
        for key in due {
            self.apply_change(key).await;
        }
        self.snapshot(true);
    }

    async fn apply_change(&mut self, key: HashKey) {
        let checking = self
            .handle_of(key)
            .is_ok_and(|(_, h)| h.with_state(|s| matches!(s, ManagedTorrentState::Initializing(_))));
        let Some(known) = self.torrents.get_mut(&key) else {
            return;
        };
        known.waiting.due = None;
        if known.paused_at.is_some() {
            known.waiting.answer(Applied::AfterResume);
            return;
        }
        if checking {
            known.waiting.answer(Applied::Deferred);
            known.waiting.due = Some(Instant::now() + RETRY);
            return;
        }
        if self.readd(key).await.is_ok()
            && let Some(known) = self.torrents.get_mut(&key)
        {
            known.waiting.answer(Applied::Readded);
        }
    }

    /// Takes the torrent out of the session and adds it back with its current terms, running.
    pub(crate) async fn readd(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let how = Return {
            trust_resume_data: true,
            paused: false,
        };
        self.come_back(key, how).await
    }

    pub(crate) async fn come_back(&mut self, key: HashKey, how: Return) -> Result<(), TorrentError> {
        let result = self.leave_and_return(key, how).await;
        let tick = self.tick;
        let Some(known) = self.torrents.get_mut(&key) else {
            return result;
        };
        known.waiting.changed = false;
        known.waiting.due = None;
        known.paused_at = how.paused.then_some(tick);
        known.settling = how.trust_resume_data.then(|| Instant::now() + SETTLES);
        known.pieces_done = u64::MAX;
        if how.trust_resume_data {
            known.counted.paused(None);
        } else {
            known.counted = Counted::default();
        }
        known.failed = result.as_ref().err().map(ToString::to_string);
        if let Some(why) = &known.failed {
            for reply in known.waiting.replies.drain(..) {
                let _ = reply.send(Err(TorrentError::Engine(why.clone())));
            }
        }
        result
    }

    async fn leave_and_return(&self, key: HashKey, how: Return) -> Result<(), TorrentError> {
        let (session, handle) = self.handle_of(key)?;
        let known = self.torrents.get(&key).ok_or(TorrentError::NotLoaded)?;
        let placement = self.registry.get(&key).ok_or(TorrentError::NotLoaded)?;
        let wanted = placement.wanted.read().unwrap_or_else(PoisonError::into_inner).clone();
        let reached = reached(&handle);
        if !handle.is_paused() && !has_failed(&handle) {
            session.pause(&handle).await?;
        }
        let dir = self.config.data_dir.join("torrent").join("session");
        let kept = if how.trust_resume_data {
            crate::bitv::keep(&dir, &key, self.pieces(key).ok().as_ref().map(|p| &*p.have))?
        } else {
            None
        };
        drop(handle);
        session.delete(id(key), false).await?;
        self.registry.handles.close(&key);
        if let Some(kept) = kept {
            // Without the resume data the files are checked again, nothing worse.
            let _ = crate::bitv::put_back(kept).await;
        }
        let asked = known.open.as_ref().unwrap_or(&wanted);
        self.join_session(&known.terms, reached, asked, how.paused).await?;
        Ok(())
    }

    /// `met` are peers known to be there, besides those the torrent is always given.
    pub(crate) async fn join_session(
        &self,
        terms: &Terms,
        mut met: Vec<SocketAddr>,
        wanted: &BTreeSet<u32>,
        paused: bool,
    ) -> Result<Arc<ManagedTorrent>, TorrentError> {
        let session = self.session.as_ref().ok_or(TorrentError::NotLoaded)?;
        let unused = self.config.data_dir.join("torrent").join("unused");
        met.extend(&terms.peers);
        let peer_limit = if terms.peer_limit > 0 {
            terms.peer_limit
        } else {
            self.config.peer_limit
        };
        let options = AddTorrentOptions {
            paused,
            only_files: Some(wanted.iter().map(|&i| i as usize).collect()),
            overwrite: true,
            output_folder: Some(unused.to_string_lossy().into_owned()),
            ratelimits: librqbit::limits::LimitsConfig {
                upload_bps: terms.up_bps,
                download_bps: terms.down_bps,
            },
            initial_peers: (!met.is_empty()).then_some(met),
            peer_limit: Some(usize::from(peer_limit)),
            ..AddTorrentOptions::default()
        };
        let added = session
            .add_torrent(AddTorrent::from_bytes(terms.bytes.as_ref().clone()), Some(options))
            .await?;
        match added {
            AddTorrentResponse::Added(_, handle) => Ok(handle),
            AddTorrentResponse::AlreadyManaged(_, handle) => {
                if !paused && handle.is_paused() {
                    crate::recheck::unpause(session, &handle).await?;
                }
                Ok(handle)
            }
            AddTorrentResponse::ListOnly(_) => Err(TorrentError::Engine("listed only".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_note_real_changes_only() {
        let peer = |port| SocketAddr::from(([192, 0, 2, 1], port));
        let mut terms = Terms {
            bytes: Arc::new(vec![1]),
            peers: vec![peer(1)],
            down_bps: None,
            up_bps: None,
            peer_limit: 0,
        };
        assert!(!terms.take(Change::AddPeers(vec![peer(1)])));
        assert!(terms.take(Change::AddPeers(vec![peer(1), peer(2), peer(2)])));
        assert_eq!(terms.peers, [peer(1), peer(2)]);
        assert!(!terms.take(Change::SetTorrent(Arc::new(vec![1]))));
        assert!(terms.take(Change::SetTorrent(Arc::new(vec![2]))));
        assert!(!terms.take(Change::PeerLimit(0)));
        let down = NonZeroU32::new(5);
        assert!(terms.take(Change::Limits { down, up: None }));
        assert!(!terms.take(Change::Limits { down, up: None }));
    }
}
