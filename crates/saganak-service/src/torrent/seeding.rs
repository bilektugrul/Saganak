//! Sharing finished torrents: when it starts, how long it goes on and what ends it.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use saganak_domain::download::{Download, DownloadId, ErrorKind, Failure, Status};
use saganak_domain::network::TransferKind;
use saganak_domain::settings::DeleteMode;
use saganak_domain::torrent::queue::may_start_seeding;
use saganak_domain::torrent::share::{ShareFacts, SharePolicy, effective_limits, seed_decision};
use saganak_domain::torrent::{
    LimitAction, SeedCounters, SeedStop, ShareAfter, ShareChoice, TorrentOrigin, TorrentSpec, WaitReason, layout,
};
use saganak_torrent::command::Command;
use saganak_torrent::snapshot::EngineTorrentState;
use saganak_torrent::status::HashKey;
use saganak_torrent::storage::FileBackend;
use saganak_torrent::{Lease, LeaseKind};

use super::adopt::Takeover;
use super::asks::ShareAnswer;
use super::queue::caps;
use super::run::{Placing, wanted_files};
use crate::service::{DownloadService, Inner, lock};

const TICK: Duration = Duration::from_secs(5);
const TICK_IN_TESTS: Duration = Duration::from_secs(1);
/// Longer gaps are sleep, which isn't sharing time.
const LONGEST_TICK: Duration = Duration::from_secs(30);
/// Ticks without a trace in the engine before a torrent is put back into it.
const LOST_AFTER: u8 = 3;

pub(crate) struct Seeder {
    key: HashKey,
    at: Instant,
    lost: u8,
    _lease: Lease,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intact {
    Yes,
    Missing(Vec<u32>),
    Changed(Vec<u32>),
}

/// Whether finished files are as Sağanak left them; `seen` holds each file's length and when it was last changed.
pub fn files_intact(expected: &[(u32, u64)], seen: &[(u32, Option<(u64, i64)>)], finished_at_ms: i64) -> Intact {
    let mut missing = Vec::new();
    let mut changed = Vec::new();
    for ((index, size), (_, found)) in expected.iter().zip(seen) {
        match found {
            None => missing.push(*index),
            Some((len, modified)) if len != size || *modified > finished_at_ms + 2000 => changed.push(*index),
            Some(_) => {}
        }
    }
    if !missing.is_empty() {
        Intact::Missing(missing)
    } else if !changed.is_empty() {
        Intact::Changed(changed)
    } else {
        Intact::Yes
    }
}

/// Stops that end by themselves once their reason is gone.
const fn waits(stop: Option<SeedStop>) -> bool {
    matches!(stop, Some(SeedStop::Metered | SeedStop::Background | SeedStop::Waiting))
}

fn stop_of(d: &Download) -> Option<SeedStop> {
    d.torrent.as_ref().and_then(|t| t.seed_stop)
}

fn is_forced(d: &Download) -> bool {
    d.torrent.as_ref().is_some_and(|t| t.force_start)
}

/// Why a torrent couldn't go on sharing.
enum NotSharing {
    Stop(SeedStop),
    Fail(ErrorKind, String),
}

fn broken(e: impl std::fmt::Display) -> NotSharing {
    NotSharing::Fail(ErrorKind::Torrent, e.to_string())
}

impl Inner {
    /// The torrent's sharing totals, also while it isn't in the engine.
    pub(super) fn seed_counters_of(&self, id: DownloadId) -> SeedCounters {
        self.torrent.seed_counters(id).unwrap_or_else(|| {
            let kept = self.db.torrents().state(id).ok().flatten();
            kept.map_or_default(|(_, counters)| counters)
        })
    }

    pub(super) fn share_facts(&self, d: &Download, spec: &TorrentSpec, counters: &SeedCounters) -> ShareFacts {
        ShareFacts {
            uploaded: counters.uploaded,
            downloaded: d.downloaded_bytes,
            size: d.total_bytes.unwrap_or(0),
            seeding_ms: counters.seeding_ms,
            idle_ms: counters.idle_ms,
            other_seeds: spec.hash.and_then(|h| h.v1).and_then(|key| self.other_seeds(key)),
            private: spec.private,
        }
    }

    /// Why this finished torrent shouldn't be shared now; `None` shares it. One that was `agreed` to isn't asked about
    /// again.
    pub(super) fn share_stop(&self, d: &Download, agreed: bool) -> Option<SeedStop> {
        let settings = self.settings();
        let spec = d.torrent.as_ref()?;
        let facts = self.share_facts(d, spec, &self.seed_counters_of(d.id));
        let policy = SharePolicy {
            after: if agreed {
                ShareAfter::Always
            } else {
                settings.torrent_share_after
            },
            consented: self.remembered_share().map(|a| a != ShareAnswer::Never),
            network_ok: self.network_permits(TransferKind::Share),
            background_ok: !self.torrent.background_lost.load(Ordering::Relaxed)
                && (settings.torrent_seed_in_background || !self.platform.in_background()),
            global: settings.torrent_share_limits,
            at_startup: false,
            auto_resume: settings.auto_resume,
        };
        let choice = if spec.force_start {
            ShareChoice::Unlimited
        } else {
            spec.share
        };
        seed_decision(&facts, &policy, &choice).or_else(|| self.torrent_gate().is_err().then_some(SeedStop::Waiting))
    }

    /// How many others share the torrent, as far as its trackers said.
    fn other_seeds(&self, key: HashKey) -> Option<u32> {
        let heard = self.torrent.relay.get()?.heard(key);
        // Trackers count this computer too once it finished.
        let history: Vec<(u64, u32)> = heard
            .values()
            .filter_map(|h| Some((u64::try_from(h.at_ms).ok()?, h.seeds?.saturating_sub(1))))
            .collect();
        if history.is_empty() {
            return None;
        }
        let snapshots = self.torrent.engine().map(|e| Arc::clone(&e.snapshots().borrow()));
        let connected = snapshots.and_then(|s| s.get(&key).map(|t| t.peers.seeders));
        let now = u64::try_from(saganak_engine::now_ms()).unwrap_or(0);
        Some(saganak_torrent::scrape::other_seeds(
            &history,
            connected.unwrap_or(0),
            now,
        ))
    }

    fn room_to_seed(&self, force: bool) -> bool {
        may_start_seeding(&self.torrent_counts(), &caps(&self.settings()), force)
    }

    /// What a torrent that just finished does next; with `running` it is still in the engine.
    pub(crate) fn share_or_stop(self: &Arc<Self>, id: DownloadId, key: HashKey, running: bool) {
        if self.remembered_share() == Some(ShareAnswer::Always) {
            self.share_without_end(id);
        }
        let Some(d) = self.repo.get(id) else { return };
        let stop = self.share_stop(&d, false).or_else(|| {
            let full = !self.room_to_seed(false);
            full.then(|| {
                self.torrent.rest(id);
                SeedStop::Waiting
            })
        });
        if let Some(stop) = stop {
            if running {
                self.torrent_engine().pause_now(key);
            }
            self.note_seed_stop(id, Some(stop));
            match stop {
                SeedStop::Limit(_) => self.after_limit(&d),
                SeedStop::AwaitingConsent => self.ask_to_share(),
                _ => {}
            }
        } else if running {
            self.mark_seeding(id, key);
        } else {
            self.start_seeding(id);
        }
        self.watch_torrents();
    }

    pub(super) fn note_seed_stop(&self, id: DownloadId, stop: Option<SeedStop>) {
        self.repo.update(id, |d| {
            if d.status == Status::Seeding {
                d.status = Status::Completed;
            }
            if let Some(t) = d.torrent.as_mut() {
                t.seed_stop = stop;
            }
        });
    }

    /// `false` when it was already sharing.
    fn mark_seeding(self: &Arc<Self>, id: DownloadId, key: HashKey) -> bool {
        let lease = self.torrent_engine().lease(LeaseKind::Torrent(key));
        {
            let mut seeding = lock(&self.torrent.seeding);
            if seeding.contains_key(&id) {
                return false;
            }
            let seeder = Seeder {
                key,
                at: Instant::now(),
                lost: 0,
                _lease: lease,
            };
            seeding.insert(id, seeder);
        }
        self.repo.update(id, |d| {
            d.status = Status::Seeding;
            d.failure = None;
            if let Some(t) = d.torrent.as_mut() {
                t.seed_stop = None;
            }
        });
        true
    }

    /// Shares a finished torrent that isn't running in the engine.
    fn start_seeding(self: &Arc<Self>, id: DownloadId) {
        let key = self
            .repo
            .with(id, |d| d.torrent.as_ref().and_then(|t| t.hash).and_then(|h| h.v1));
        let Some(Some(key)) = key.filter(|_| !self.is_held(id)) else {
            return;
        };
        if !self.platform.keep_alive() {
            if self.repo.get(id).as_ref().and_then(stop_of) != Some(SeedStop::Background) {
                self.note_seed_stop(id, Some(SeedStop::Background));
            }
            return;
        }
        if self.mark_seeding(id, key) {
            self.torrent.start(id);
            self.join_in_background(id, key);
        }
    }

    /// The system no longer lets the app run in the background.
    pub(crate) fn lose_background(self: &Arc<Self>) {
        self.torrent.background_lost.store(true, Ordering::Relaxed);
        let ids: Vec<DownloadId> = lock(&self.torrent.seeding).keys().copied().collect();
        for id in ids {
            self.stop_seeding(id, SeedStop::Background);
        }
    }

    fn join_in_background(self: &Arc<Self>, id: DownloadId, key: HashKey) {
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            let joined = inner.join_as_seed(id, key).await;
            // The next start shares it again.
            if inner.closing.load(Ordering::Relaxed) {
                return;
            }
            match joined {
                Ok(()) if lock(&inner.torrent.seeding).contains_key(&id) => {}
                // Stopped while it was joining.
                Ok(()) => inner.torrent_engine().pause_now(key),
                Err(NotSharing::Stop(stop)) => inner.stop_seeding(id, stop),
                Err(NotSharing::Fail(kind, message)) => inner.fail_seeding(id, kind, message),
            }
        });
    }

    async fn join_as_seed(self: &Arc<Self>, id: DownloadId, key: HashKey) -> Result<(), NotSharing> {
        let d = self.repo.get(id).ok_or_else(|| broken("gone"))?;
        let spec = d.torrent.clone().unwrap_or_default();
        let hex = spec.hash.map_or_else(String::new, |h| h.key());
        let bytes = self
            .known_torrent(&hex)
            .ok_or_else(|| broken("the torrent file is gone"))?;
        let meta = saganak_torrent::meta::read(&bytes, &self.read_limits()).map_err(broken)?;
        let (stored, counters) = self.db.torrents().state(id).ok().flatten().unwrap_or_default();
        let paths = layout::paths(&meta, &spec, &stored.renamed);
        let wanted = wanted_files(&meta, &stored.priorities);
        let backend = self.storage.torrent_backend(&d.storage).map_err(broken)?;
        let expected: Vec<(u32, u64)> = wanted
            .iter()
            .map(|i| (*i, meta.files.get(*i as usize).map_or(0, |f| f.size)))
            .collect();
        let finished_at = d.finished_at.unwrap_or(i64::MAX - 2000).max(spec.moved_at.unwrap_or(0));
        let (seen_by, looked) = (Arc::clone(&backend), paths.clone());
        let intact = tokio::task::spawn_blocking(move || {
            let seen: Vec<_> = expected
                .iter()
                .map(|(i, _)| (*i, look(&*seen_by, looked.get(*i as usize).and_then(Option::as_ref))))
                .collect();
            files_intact(&expected, &seen, finished_at)
        })
        .await
        .map_err(broken)?;
        match intact {
            Intact::Yes => {}
            Intact::Missing(files) => {
                let message = format!("{} files are missing", files.len());
                return Err(NotSharing::Fail(ErrorKind::MissingFiles, message));
            }
            Intact::Changed(_) => return Err(NotSharing::Stop(SeedStop::FilesChanged)),
        }
        if d.adopt.is_some() {
            match self.take_over_torrent(id, &meta, &bytes, true).await.map_err(broken)? {
                Takeover::Done => {}
                Takeover::Stopped => return Ok(()),
                Takeover::Waits(WaitReason::OtherAppOpen) => return Err(NotSharing::Stop(SeedStop::OtherAppOpen)),
                Takeover::Waits(_) => return Err(NotSharing::Stop(SeedStop::FilesChanged)),
            }
        }
        let engine = self.torrent_engine().clone();
        if engine.call(|r| Command::Resume(key, r)).await.is_ok() {
            return Ok(());
        }
        let files = self.torrent.files_of(id).unwrap_or_else(|| {
            let files = Arc::new(Mutex::new(stored));
            self.torrent.bind(id, key, Arc::clone(&files), counters);
            files
        });
        let relayed = self.relayed_bytes(&d, key, &bytes, &meta, &spec).await;
        let placing = Placing {
            backend,
            paths,
            wanted,
            files,
        };
        let add = self.add_spec(&d, &spec, key, relayed, placing);
        engine
            .call(|reply| Command::Add(Box::new(add), reply))
            .await
            .map_err(broken)
    }

    pub(crate) fn stop_seeding(self: &Arc<Self>, id: DownloadId, why: SeedStop) {
        let Some(seeder) = lock(&self.torrent.seeding).remove(&id) else {
            return;
        };
        self.torrent_engine().pause_now(seeder.key);
        self.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.force_start = false;
            }
        });
        self.note_seed_stop(id, Some(why));
        self.flush_torrent_counters();
        if let Some(relay) = self.torrent.relay.get().cloned() {
            let time = self.stop_time();
            tokio::spawn(async move { relay.announce_stopped(seeder.key, time).await });
        }
    }

    fn fail_seeding(&self, id: DownloadId, kind: ErrorKind, message: String) {
        if let Some(seeder) = lock(&self.torrent.seeding).remove(&id)
            && let Some(engine) = self.torrent.engine()
        {
            engine.pause_now(seeder.key);
        }
        let failed = self.repo.update(id, |d| {
            d.status = Status::Failed;
            d.failure = Some(Failure {
                kind,
                message: Some(message),
            });
        });
        if let Some(d) = failed.filter(|_| kind == ErrorKind::MissingFiles && self.settings().torrent_notify_errors) {
            self.notifier
                .torrent_error(&d, crate::ports::TorrentProblem::MissingFiles);
        }
    }

    fn after_limit(self: &Arc<Self>, d: &Download) {
        let choice = d.torrent.as_ref().map_or_default(|t| t.share);
        let settings = self.settings();
        if settings.torrent_notify_seed_done {
            self.notifier.seeding_done(d);
        }
        let global = settings.torrent_share_limits;
        // Its ratio may have been past the limit before it came here.
        let imported = d.torrent.as_ref().is_some_and(|t| t.origin == TorrentOrigin::Import);
        let mode = match effective_limits(&choice, &global).map(|l| l.action) {
            Some(LimitAction::RemoveWithFiles) if imported => DeleteMode::Record,
            Some(LimitAction::Remove) => DeleteMode::Record,
            Some(LimitAction::RemoveWithFiles) => DeleteMode::RecordAndFiles,
            Some(LimitAction::StopSeeding | LimitAction::SuperSeed) | None => return,
        };
        let service = DownloadService {
            inner: Arc::clone(self),
        };
        let id = d.id;
        tokio::spawn(async move { service.delete(&[id], mode).await });
    }

    /// Counts sharing time, ends sharing that is over and starts what may share again.
    pub(crate) fn seed_tick(self: &Arc<Self>) {
        let now = Instant::now();
        let snapshots = self.torrent.engine().map(|e| Arc::clone(&e.snapshots().borrow()));
        let mut live = Vec::new();
        let mut lost = Vec::new();
        for (id, seeder) in lock(&self.torrent.seeding).iter_mut() {
            let delta = now
                .duration_since(std::mem::replace(&mut seeder.at, now))
                .min(LONGEST_TICK);
            match snapshots.as_ref().and_then(|s| s.get(&seeder.key)).map(|s| &s.state) {
                Some(EngineTorrentState::Error(e)) => live.push((*id, Duration::ZERO, Some(e.clone()))),
                Some(state) => {
                    seeder.lost = 0;
                    let counted = if *state == EngineTorrentState::Live {
                        delta
                    } else {
                        Duration::ZERO
                    };
                    live.push((*id, counted, None));
                }
                None => {
                    seeder.lost += 1;
                    if seeder.lost >= LOST_AFTER {
                        seeder.lost = 0;
                        lost.push((*id, seeder.key));
                    }
                }
            }
        }
        for (id, counted, error) in live {
            if let Some(message) = error {
                self.fail_seeding(id, ErrorKind::Torrent, message);
                continue;
            }
            self.torrent.count_seeding(id, counted);
            let Some(d) = self.repo.get(id) else { continue };
            if let Some(stop) = self.share_stop(&d, true) {
                self.stop_seeding(id, stop);
                if matches!(stop, SeedStop::Limit(_)) {
                    self.after_limit(&d);
                }
            }
        }
        for (id, key) in lost {
            self.join_in_background(id, key);
        }
        self.start_waiting_seeds();
    }

    fn start_waiting_seeds(self: &Arc<Self>) {
        let mut waiting: Vec<Download> = self
            .repo
            .all()
            .into_iter()
            .filter(|d| d.status == Status::Completed && waits(stop_of(d)))
            .collect();
        waiting.sort_unstable_by_key(|d| (d.queue_pos.is_none(), d.queue_pos, d.finished_at, d.id));
        for d in waiting {
            match self.share_stop(&d, true) {
                None if self.room_to_seed(is_forced(&d)) => self.start_seeding(d.id),
                stop if stop.is_some() && stop != stop_of(&d) => self.note_seed_stop(d.id, stop),
                _ => {}
            }
        }
    }

    /// Ends sharing on the user's word; `false` when it isn't sharing.
    pub(crate) fn pause_seeding(self: &Arc<Self>, id: DownloadId, why: SeedStop) -> bool {
        let sharing = lock(&self.torrent.seeding).contains_key(&id);
        if sharing {
            self.stop_seeding(id, why);
        }
        sharing
    }

    pub(crate) fn pause_all_seeding(self: &Arc<Self>) {
        let ids: Vec<DownloadId> = lock(&self.torrent.seeding).keys().copied().collect();
        for id in ids {
            self.stop_seeding(id, SeedStop::PauseAll);
        }
    }

    /// Shares a finished torrent because the user said so, past a limit it already reached. `false` when it isn't one.
    pub(crate) fn resume_seeding(self: &Arc<Self>, d: &Download) -> bool {
        let Some(stop) = stop_of(d).filter(|_| d.status == Status::Completed) else {
            return false;
        };
        if matches!(stop, SeedStop::Limit(_)) {
            self.repo.update(d.id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.force_start = true;
                }
            });
        }
        self.share_agreed(d.id);
        true
    }

    /// Shares a finished torrent the user agreed to share, or notes what it waits for.
    pub(super) fn share_agreed(self: &Arc<Self>, id: DownloadId) {
        let Some(d) = self.repo.get(id) else { return };
        if !waits(stop_of(&d)) {
            self.torrent.rest(id);
        }
        match self.share_stop(&d, true) {
            None if self.room_to_seed(is_forced(&d)) => self.start_seeding(id),
            None => {
                self.torrent.rest(id);
                self.note_seed_stop(id, Some(SeedStop::Waiting));
            }
            Some(stop) => {
                self.note_seed_stop(id, Some(stop));
                if matches!(stop, SeedStop::Limit(_)) {
                    self.after_limit(&d);
                }
            }
        }
        self.watch_torrents();
    }

    pub(crate) fn resume_all_seeding(self: &Arc<Self>) {
        for d in self.repo.all() {
            if stop_of(&d) == Some(SeedStop::PauseAll) {
                self.resume_seeding(&d);
            }
        }
    }

    /// Torrents that were sharing when the app closed go on, unless nothing is to start by itself.
    pub(crate) fn resume_seeds_at_start(self: &Arc<Self>) {
        let resume = self.settings().auto_resume;
        for id in self.repo.ids_where(|d| d.status == Status::Seeding) {
            let stop = if resume { SeedStop::Waiting } else { SeedStop::User };
            self.note_seed_stop(id, Some(stop));
        }
        if self.repo.any(|d| d.status == Status::Completed && waits(stop_of(d))) {
            self.watch_torrents();
        }
    }

    /// Starts the torrent timer once there is something for it to do.
    pub(super) fn watch_torrents(self: &Arc<Self>) {
        if self.torrent.seed_timer.swap(true, Ordering::AcqRel) {
            return;
        }
        let tick = if self.platform.loopback_torrents() {
            TICK_IN_TESTS
        } else {
            TICK
        };
        let inner: Weak<Self> = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(tick);
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                timer.tick().await;
                let Some(inner) = inner.upgrade() else { break };
                inner.watch_pace();
                inner.seed_tick();
            }
        });
    }
}

fn look(backend: &dyn FileBackend, path: Option<&saganak_domain::torrent::RelPath>) -> Option<(u64, i64)> {
    backend.len_and_modified(path?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_left_as_they_were_are_shared() {
        let expected = [(0, 10), (2, 20)];
        let ok = |i, len, modified| (i, Some((len, modified)));
        let table = [
            ([ok(0, 10, 900), ok(2, 20, 3000)], Intact::Yes),
            ([ok(0, 10, 900), ok(2, 20, 3001)], Intact::Changed(vec![2])),
            ([ok(0, 11, 900), ok(2, 20, 900)], Intact::Changed(vec![0])),
            ([(0, None), ok(2, 21, 900)], Intact::Missing(vec![0])),
        ];
        for (seen, want) in table {
            assert_eq!(files_intact(&expected, &seen, 1000), want, "{seen:?}");
        }
    }
}
