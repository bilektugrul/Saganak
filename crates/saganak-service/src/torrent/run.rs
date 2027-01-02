//! A torrent as a running download: from its file to the engine, followed until it finishes or stops.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::files;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::torrent::tiers::Tiers;
use saganak_domain::torrent::{
    FilePriority, FileReceipt, RelPath, SeedCounters, StopCondition, TorrentFiles, TorrentMeta, TorrentSpec,
    WaitReason, layout,
};
use saganak_engine::now_ms;
use saganak_net::{DownloadError, HttpClient};
use saganak_torrent::command::{AddSpec, Command};
use saganak_torrent::limits::limit;
use saganak_torrent::meta::{Rewrite, rewrite};
use saganak_torrent::relay::Relay;
use saganak_torrent::snapshot::{EngineTorrentState, TorrentSnapshot};
use saganak_torrent::status::HashKey;
use saganak_torrent::storage::{FileBackend, Parts, TorrentPlacement, part_name};
use saganak_torrent::{EngineHandle, Lease, LeaseKind};

use super::checks::foreign_files;
use super::lifecycle::deletable;
use super::trackers::tiers_of;
use crate::network_rules::Hold;
use crate::run::{Active, Run, StopReason};
use crate::service::{Inner, lock};

/// How long the network rule has to allow a held torrent before it goes on.
const SETTLED: Duration = Duration::from_secs(3);

pub(crate) struct TorrentProgress {
    pub have: AtomicU64,
    pub arriving: AtomicU64,
    pub total: AtomicU64,
    pub peers: AtomicUsize,
    pub checking: AtomicBool,
    /// Something came from other peers, so not all of it was here already.
    pub fetched: AtomicBool,
    /// What the engine had counted for it before this run.
    pub counted: u64,
    pub key: HashKey,
}

/// How following a torrent ended: it is done, or its network rule holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TorrentEnd {
    Done,
    Held,
}

/// Pauses the torrent in the engine when the run's future is dropped, unless it finished or the app is closing.
struct TorrentRunGuard {
    engine: EngineHandle,
    run: Arc<Run>,
    progress: Arc<TorrentProgress>,
    checked_once: bool,
    armed: bool,
    hub: Arc<Inner>,
    _lease: Lease,
}

impl Drop for TorrentRunGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let key = self.progress.key;
        if !self.progress.checking.load(Ordering::Relaxed) {
            let have = self.progress.have.load(Ordering::Relaxed);
            self.hub.repo.update_quiet(self.run.id, |d| d.downloaded_bytes = have);
        }
        match self.run.stop_reason() {
            Some(StopReason::Shutdown) => {}
            Some(StopReason::UserPause) if self.progress.checking.load(Ordering::Relaxed) && !self.checked_once => {
                lock(&self.hub.torrent.pause_after_check).insert(key);
            }
            _ => self.engine.pause_now(key),
        }
    }
}

fn hash_key(spec: &TorrentSpec) -> Result<HashKey, DownloadError> {
    spec.hash
        .and_then(|h| h.v1)
        .ok_or_else(|| DownloadError::Torrent("BitTorrent v2-only torrents aren't supported yet".into()))
}

fn full_path(dir: &Path, path: &RelPath) -> PathBuf {
    path.parts().fold(dir.to_owned(), |p, part| p.join(part))
}

pub(super) fn on_disk(backend: &dyn FileBackend, path: &RelPath) -> bool {
    backend.exists(path) || backend.exists(&part_name(path))
}

pub(crate) fn wanted_files(meta: &TorrentMeta, priorities: &[FilePriority]) -> BTreeSet<u32> {
    (0..meta.files.len())
        .filter(|i| !meta.files[*i].padding && priorities.get(*i).is_none_or(|p| *p != FilePriority::Skip))
        .filter_map(|i| u32::try_from(i).ok())
        .collect()
}

/// Where a torrent's files are and which are wanted.
pub(crate) struct Placing {
    pub backend: Arc<dyn FileBackend>,
    pub paths: Vec<Option<RelPath>>,
    pub wanted: BTreeSet<u32>,
    pub files: Arc<Mutex<TorrentFiles>>,
}

fn status_for(snap: &TorrentSnapshot) -> Option<Status> {
    match snap.state {
        EngineTorrentState::Initializing => Some(Status::Checking),
        EngineTorrentState::Live if !snap.finished => Some(Status::Downloading),
        _ => None,
    }
}

impl Inner {
    pub(crate) fn torrent_parts_dir(&self, hex: &str) -> PathBuf {
        self.platform.data_dir().join("torrent").join("parts").join(hex)
    }

    pub(crate) async fn torrent_relay(&self) -> Option<Arc<Relay>> {
        let reach = self.relay_reach();
        let config = self.relay_config();
        let relay = self
            .torrent
            .relay
            .get_or_try_init(|| async move {
                let client = HttpClient::new(&config).map_err(|e| e.to_string())?;
                Relay::start(client, reach).await.map_err(|e| e.to_string())
            })
            .await
            .ok()
            .cloned();
        self.tune_relay();
        self.link_relay();
        relay
    }

    pub(crate) async fn relayed_bytes(
        &self,
        d: &Download,
        key: HashKey,
        bytes: &[u8],
        meta: &TorrentMeta,
        spec: &TorrentSpec,
    ) -> Vec<u8> {
        let tiers = tiers_of(meta, spec);
        let Some(relay) = self.torrent_relay().await else {
            return bytes.to_vec();
        };
        let (planned, dropped) = self
            .plan_trackers(&relay, key, &tiers, spec.private || meta.private)
            .await;
        for (url, reason) in dropped {
            self.log.say(
                LogLevel::Info,
                LogCategory::Torrent,
                Some(d),
                "log_torrent_tracker_dropped",
                &[&saganak_domain::torrent::trackers::masked(&url), &format!("{reason:?}")],
                None,
            );
        }
        rewrite(
            bytes,
            &Rewrite {
                trackers: &planned,
                web_seeds: &spec.web_seeds,
            },
        )
        .unwrap_or_else(|_| bytes.to_vec())
    }

    async fn ensure_metadata(
        self: &Arc<Self>,
        run: &Run,
        d: &Download,
        key: &str,
    ) -> Result<Option<Arc<Vec<u8>>>, DownloadError> {
        if let Some(bytes) = self.known_torrent(key) {
            return Ok(Some(bytes));
        }
        self.set_status(d, Status::Metadata);
        let handle = self
            .torrent_lookup(&d.url)
            .map_err(|e| DownloadError::Torrent(e.to_string()))?;
        let request = handle.request;
        let asked = std::time::Instant::now();
        let found = tokio::select! {
            r = handle.result => r.map_err(|_| DownloadError::Torrent("lookup ended".into()))?,
            () = run.stopped() => {
                self.cancel_torrent_lookup(request).await;
                return Err(DownloadError::Torrent("stopped".into()));
            }
            () = self.held_by_rule(run) => {
                self.cancel_torrent_lookup(request).await;
                return Ok(None);
            }
        };
        let bytes = found.map_err(|e| DownloadError::Torrent(e.to_string()))?;
        self.log.say(
            LogLevel::Info,
            LogCategory::Torrent,
            Some(d),
            "log_torrent_metadata",
            &[&self.log.duration(asked.elapsed().as_secs().max(1))],
            None,
        );
        self.save_torrent(key, None, &bytes);
        Ok(Some(bytes))
    }

    /// A torrent keeps the working names it started with when the setting changes.
    fn names_with_part(&self, id: DownloadId, spec: &TorrentSpec, placing: &Placing) -> bool {
        if let Some(part_ext) = spec.part_ext {
            return part_ext;
        }
        let started = || {
            let mut paths = placing
                .wanted
                .iter()
                .filter_map(|i| placing.paths.get(*i as usize)?.as_ref());
            paths.any(|p| placing.backend.exists(&part_name(p)))
        };
        let part_ext = self.settings().torrent_part_extension || started();
        self.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.part_ext = Some(part_ext);
            }
        });
        part_ext
    }

    /// The files with their final name that Sağanak made.
    fn made_here(&self, id: DownloadId, placing: &Placing) -> BTreeSet<u32> {
        let receipts = self.db.torrents().receipts(id).unwrap_or_default();
        let made = receipts.iter().filter(|r| {
            let path = placing.paths.get(r.index as usize).and_then(Option::as_ref);
            path.is_some_and(|p| deletable(r, placing.backend.created(p)))
        });
        made.map(|r| r.index).collect()
    }

    pub(crate) fn add_spec(
        &self,
        d: &Download,
        spec: &TorrentSpec,
        key: HashKey,
        bytes: Vec<u8>,
        placing: Placing,
    ) -> AddSpec {
        let settings = self.settings();
        let part_ext = self.names_with_part(d.id, spec, &placing);
        let own = if part_ext && !spec.use_existing {
            BTreeSet::new()
        } else {
            self.made_here(d.id, &placing)
        };
        AddSpec {
            key,
            bytes: Arc::new(bytes),
            placement: TorrentPlacement {
                backend: placing.backend,
                paths: placing.paths,
                wanted: Arc::new(RwLock::new(placing.wanted.clone())),
                files: placing.files,
                own,
                parts: Parts::new(self.torrent_parts_dir(&saganak_torrent::bitv::hex(&key))),
                part_ext,
                use_existing: spec.use_existing,
                preallocate: settings.torrent_preallocate,
            },
            wanted: placing.wanted,
            open: None,
            priorities: Vec::new(),
            order: saganak_domain::torrent::PieceOrder::Default,
            paused: false,
            peers: spec.peers.iter().filter_map(|p| p.parse().ok()).collect(),
            down_bps: limit(d.speed_limit),
            up_bps: limit(spec.upload_limit),
            peer_limit: spec.peer_limit,
        }
    }

    pub(super) fn wait_torrent(&self, d: &Download, reason: WaitReason) {
        self.repo.update(d.id, |d| {
            d.status = Status::Paused;
            if let Some(t) = d.torrent.as_mut() {
                t.wait = Some(reason);
            }
        });
    }

    /// Whether files Sağanak didn't create are where the torrent's should go. A torrent that has already downloaded
    /// passed this once, so files without any receipt are its own: older versions left none on some folders.
    fn others_in_the_way(
        &self,
        d: &Download,
        spec: &TorrentSpec,
        paths: &[Option<RelPath>],
        wanted: &BTreeSet<u32>,
        backend: &dyn FileBackend,
    ) -> bool {
        let receipts = self.db.torrents().receipts(d.id).unwrap_or_default();
        let foreign = foreign_files(paths, wanted, &receipts, &|p| on_disk(backend, p), spec.use_existing);
        if foreign.is_empty() || !receipts.is_empty() || d.downloaded_bytes == 0 {
            return !foreign.is_empty();
        }
        let ours: Vec<FileReceipt> = foreign
            .into_iter()
            .map(|index| FileReceipt { index, created_ms: 0 })
            .collect();
        let _ = self.db.torrents().add_receipts(d.id, &ours);
        false
    }

    /// Whether the network rule stops this running torrent. A lost connection doesn't: its peers come back by
    /// themselves.
    fn rule_holds(&self, run: &Run) -> bool {
        run.stop_reason().is_none()
            && self
                .repo
                .get(run.id)
                .is_some_and(|d| matches!(self.hold_of(&d), Hold::Rule(_)))
    }

    async fn held_by_rule(&self, run: &Run) {
        let mut rules = self.watch_rules();
        while !self.rule_holds(run) {
            rules.changed().await;
        }
    }

    /// Waits until the network rule allows the download and goes on allowing it: connecting to peers anew takes long,
    /// so a network that comes and goes doesn't start it.
    async fn wait_network_settled(&self, run: &Run) {
        let settled = if self.platform.loopback_torrents() {
            Duration::ZERO
        } else {
            SETTLED
        };
        loop {
            self.wait_network(run).await;
            tokio::time::sleep(settled).await;
            if self.repo.get(run.id).is_none_or(|d| self.hold_of(&d) == Hold::None) {
                return;
            }
        }
    }

    /// Runs a torrent to its end, pausing it in the engine while its network rule holds it.
    pub(crate) async fn run_torrent_by_rule(
        self: &Arc<Self>,
        run: &Arc<Run>,
        mut d: Download,
    ) -> Result<(), DownloadError> {
        while self.run_torrent(run, d).await? == TorrentEnd::Held {
            self.wait_network_settled(run).await;
            let Some(now) = self.repo.get(run.id) else {
                return Ok(());
            };
            d = now;
        }
        Ok(())
    }

    /// Its files and folder; `None` when it can't start with them and waits for the user.
    fn place_torrent(
        &self,
        d: &Download,
        meta: &TorrentMeta,
        spec: &TorrentSpec,
    ) -> Result<Option<(Placing, SeedCounters)>, DownloadError> {
        let (files, counters) = self.db.torrents().state(d.id).ok().flatten().unwrap_or_default();
        let paths = layout::paths(meta, spec, &files.renamed);
        let wanted = wanted_files(meta, &files.priorities);
        if wanted.is_empty() {
            self.wait_torrent(d, WaitReason::NoFilesSelected);
            return Ok(None);
        }
        let backend = self
            .storage
            .torrent_backend(&d.storage)
            .map_err(|e| DownloadError::Storage(e.to_string()))?;
        if self.others_in_the_way(d, spec, &paths, &wanted, &*backend) {
            self.wait_torrent(d, WaitReason::ForeignFiles);
            return Ok(None);
        }
        let placing = Placing {
            backend,
            paths,
            wanted,
            files: Arc::new(Mutex::new(files)),
        };
        Ok(Some((placing, counters)))
    }

    async fn run_torrent(self: &Arc<Self>, run: &Arc<Run>, d: Download) -> Result<TorrentEnd, DownloadError> {
        let spec = d.torrent.clone().unwrap_or_default();
        let key = hash_key(&spec)?;
        let hex = spec.hash.map_or_else(String::new, |h| h.key());
        if !self.pass_torrent_gate(&d) {
            return Ok(TorrentEnd::Done);
        }
        let Some(bytes) = self.ensure_metadata(run, &d, &hex).await? else {
            return Ok(TorrentEnd::Held);
        };
        let meta = saganak_torrent::meta::read(&bytes, &self.read_limits())
            .map_err(|e| DownloadError::Torrent(e.to_string()))?;
        let Some(d) = self.adopted(d, &meta, &bytes).await? else {
            return Ok(TorrentEnd::Done);
        };
        let spec = d.torrent.clone().unwrap_or_default();
        let Some((placing, counters)) = self.place_torrent(&d, &meta, &spec)? else {
            return Ok(TorrentEnd::Done);
        };
        if spec.wait.is_some() {
            self.repo.update(d.id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.wait = None;
                }
            });
        }
        let spec = self.with_extra_trackers(&d, &meta, spec);
        let mut tiers = Tiers::new(&placing.wanted, &lock(&placing.files).priorities, now_ms());
        let open = tiers.open(&placing.wanted);
        let engine = self.torrent_engine().clone();
        let relayed = self.relayed_bytes(&d, key, &bytes, &meta, &spec).await;
        let files = Arc::clone(&placing.files);
        let counted = engine
            .snapshots()
            .borrow()
            .get(&key)
            .map_or(0, |snap| snap.downloaded_session);
        let progress = Arc::new(TorrentProgress {
            have: AtomicU64::new(d.downloaded_bytes),
            arriving: AtomicU64::new(0),
            total: AtomicU64::new(d.total_bytes.unwrap_or(0)),
            peers: AtomicUsize::new(0),
            checking: AtomicBool::new(false),
            fetched: AtomicBool::new(false),
            counted,
            key,
        });
        run.begin(&d.url, Active::Torrent(Arc::clone(&progress)));
        run.count_time(false);
        let lease = engine.lease(LeaseKind::Torrent(key));
        let add = AddSpec {
            open,
            ..self.add_spec(&d, &spec, key, relayed, placing)
        };
        lock(&self.torrent.pause_after_check).remove(&key);
        self.torrent.bind(d.id, key, files, counters);
        self.torrent.start(d.id);
        let mut guard = TorrentRunGuard {
            engine: engine.clone(),
            run: Arc::clone(run),
            progress: Arc::clone(&progress),
            checked_once: spec.pause_after_check,
            armed: true,
            hub: Arc::clone(self),
            _lease: lease,
        };
        engine
            .call(|reply| Command::Add(Box::new(add), reply))
            .await
            .map_err(|e| DownloadError::Torrent(e.to_string()))?;
        let mut finished = self
            .follow_torrent(run, &d, &engine, &progress, (&meta, &mut tiers))
            .await?;
        if finished.is_some() && self.settings().torrent_recheck_on_finish {
            engine
                .call(|reply| Command::Recheck(key, reply))
                .await
                .map_err(|e| DownloadError::Torrent(e.to_string()))?;
            finished = self
                .follow_torrent(run, &d, &engine, &progress, (&meta, &mut tiers))
                .await?;
        }
        let Some(finished) = finished else {
            drop(guard);
            self.leave_held(run);
            return Ok(TorrentEnd::Held);
        };
        guard.armed = false;
        drop(guard);
        self.finish_torrent(&finished, &meta, &spec, &progress, run.end_session());
        Ok(TorrentEnd::Done)
    }

    /// The torrent stays a running download without anything running.
    fn leave_held(&self, run: &Run) {
        let active = run.end_session();
        run.lock().active = None;
        self.repo.update_quiet(run.id, |d| d.active_ms = active);
        self.live.send_if_modified(|live| live.remove(&run.id).is_some());
        self.flush_torrent_counters();
    }

    /// The finished download, or `None` once its network rule holds it.
    async fn follow_torrent(
        &self,
        run: &Run,
        d: &Download,
        engine: &EngineHandle,
        progress: &TorrentProgress,
        (meta, tiers): (&TorrentMeta, &mut Tiers),
    ) -> Result<Option<Download>, DownloadError> {
        let mut rx = engine.snapshots();
        let mut rules = self.watch_rules();
        let mut shown = None;
        let mut counted = progress.counted;
        loop {
            let snap = rx.borrow_and_update().get(&progress.key).cloned();
            if let Some(snap) = snap {
                progress.have.store(snap.have, Ordering::Relaxed);
                progress.arriving.store(snap.arriving, Ordering::Relaxed);
                progress.total.store(snap.selected, Ordering::Relaxed);
                progress.peers.store(snap.peers.connected as usize, Ordering::Relaxed);
                progress
                    .checking
                    .store(snap.state == EngineTorrentState::Initializing, Ordering::Relaxed);
                self.publish_live(run);
                if snap.downloaded_session > counted {
                    progress.fetched.store(true, Ordering::Relaxed);
                }
                counted = counted.min(snap.downloaded_session);
                if let EngineTorrentState::Error(e) = &snap.state {
                    return Err(DownloadError::Torrent(e.clone()));
                }
                if snap.finished && snap.state == EngineTorrentState::Live {
                    return Ok(Some(self.repo.get(d.id).unwrap_or_else(|| d.clone())));
                }
                if snap.state == EngineTorrentState::Live {
                    self.follow_tiers(d.id, engine, &snap, progress.key, (meta, tiers))
                        .await;
                }
                let status = status_for(&snap);
                run.count_time(status == Some(Status::Downloading) && self.network.borrow().connected);
                if status.is_some() && status != shown {
                    self.log_check(d, shown, status, &snap);
                    let checked = shown == Some(Status::Checking);
                    shown = status;
                    if let Some(status) = status {
                        self.set_status(d, status);
                    }
                    if status == Some(Status::Downloading) {
                        if self.pauses_after_check(d) {
                            run.stop(StopReason::UserPause);
                        } else if checked && !self.goes_on_after_check(d.id) {
                            self.torrent.rest(d.id);
                            self.set_status(d, Status::Queued);
                            run.stop(StopReason::Discard);
                        }
                    }
                }
            }
            // Checking its files needs no network.
            if !progress.checking.load(Ordering::Relaxed) && self.rule_holds(run) {
                return Ok(None);
            }
            tokio::select! {
                changed = rx.changed() => if changed.is_err() {
                    return Err(DownloadError::Torrent("the torrent engine stopped".into()));
                },
                () = rules.changed() => {}
            }
        }
    }

    /// Asks for the next files once those with a higher priority are here.
    async fn follow_tiers(
        &self,
        id: DownloadId,
        engine: &EngineHandle,
        snap: &TorrentSnapshot,
        key: HashKey,
        (meta, tiers): (&TorrentMeta, &mut Tiers),
    ) {
        let Some(files) = self.torrent.files_of(id) else { return };
        let priorities = lock(&files).priorities.clone();
        let wanted = wanted_files(meta, &priorities);
        let moved = tiers.follow(&wanted, &priorities, snap.have, snap.open_done, now_ms());
        let open = tiers.open(&wanted);
        // The engine may have missed the last change while the torrent came back into it.
        if moved || (snap.open_done && open.is_none()) {
            let _ = engine.call(|reply| Command::SetOpen { key, open, reply }).await;
        }
    }

    /// It ran only to be checked, or was told to pause once its files are.
    fn pauses_after_check(&self, d: &Download) -> bool {
        let only = lock(&self.torrent.check_only).remove(&d.id) && d.finished_at.is_none();
        let mut asked = false;
        self.repo.update(d.id, |d| {
            if let Some(t) = d.torrent.as_mut().filter(|t| t.stop_after == StopCondition::Checked) {
                t.stop_after = StopCondition::Nothing;
                asked = true;
            }
        });
        only || asked
    }

    fn log_check(&self, d: &Download, before: Option<Status>, now: Option<Status>, snap: &TorrentSnapshot) {
        let (have, total) = (self.log.bytes(snap.have), self.log.bytes(snap.selected));
        let (key, args): (_, &[&dyn std::fmt::Display]) = match (before, now) {
            (_, Some(Status::Checking)) => ("log_torrent_checking", &[]),
            (Some(Status::Checking), _) => ("log_torrent_checked", &[&have, &total]),
            _ => return,
        };
        self.log
            .say(LogLevel::Info, LogCategory::Torrent, Some(d), key, args, None);
    }

    /// The torrent's folder or file on disk, where the folder has a path.
    pub(super) fn content_ref(
        &self,
        d: &Download,
        meta: &TorrentMeta,
        spec: &TorrentSpec,
        files: &TorrentFiles,
    ) -> Option<String> {
        let root = layout::content_root(meta, spec, &files.renamed)?;
        let dir = self.storage.local_dir(&d.storage)?;
        Some(full_path(&dir, &root).to_string_lossy().into_owned())
    }

    fn finish_torrent(
        self: &Arc<Self>,
        d: &Download,
        meta: &TorrentMeta,
        spec: &TorrentSpec,
        progress: &TorrentProgress,
        active: u64,
    ) {
        let key = progress.key;
        let root = self.content_ref(d, meta, spec, &self.stored_files(d.id));
        let now = now_ms();
        let checked_again = lock(&self.torrent.check_only).remove(&d.id) && d.finished_at.is_some();
        let mut first = false;
        let completed = self.repo.update(d.id, |d| {
            if d.status.is_running() || matches!(d.status, Status::Checking | Status::Metadata) {
                first = true;
                d.status = Status::Completed;
                if !checked_again {
                    d.finished_at = Some(now);
                }
                d.downloaded_bytes = d.total_bytes.unwrap_or(d.downloaded_bytes);
                d.active_ms = active;
                d.file_ref.clone_from(&root);
                if let Some(t) = d.torrent.as_mut() {
                    t.pause_after_check = false;
                    t.force_start = false;
                }
            }
        });
        if let Some(relay) = self.torrent.relay.get() {
            relay.mark_completed(key);
        }
        let Some(mut completed) = completed.filter(|_| first) else {
            self.torrent_engine().pause_now(key);
            return;
        };
        let moves = self.move_finished(d.id);
        if !moves {
            self.share_or_stop(d.id, key, true);
        }
        if checked_again {
            return;
        }
        self.log.say(
            LogLevel::Info,
            LogCategory::Queue,
            Some(&completed),
            "log_completed",
            &[
                &self.log.bytes(completed.total_bytes.unwrap_or(0)),
                &self.log.duration((completed.active_ms / 1000).max(1)),
                &self
                    .log
                    .bytes(completed.total_bytes.unwrap_or(0) / (completed.active_ms / 1000).max(1)),
            ],
            None,
        );
        if !moves {
            self.notifier.completed(&completed);
        }
        if progress.fetched.load(Ordering::Relaxed) || active > 0 {
            if spec.use_existing {
                // Part of it may have been here already, so its time says nothing about its speed.
                completed.active_ms = 0;
            }
            let wanted = wanted_files(meta, &self.stored_files(d.id).priorities);
            let files = wanted.iter().filter_map(|i| meta.files.get(*i as usize));
            let category = files::category_of_largest(files.map(|f| (f.path.as_str(), f.size)));
            self.stats
                .file_finished(&completed, category.unwrap_or_else(|| completed.category()), true);
        }
    }

    /// What a stopped torrent run leaves behind beyond the engine pause its guard already sent.
    pub(crate) fn on_torrent_stopped(&self, run: &Run) -> bool {
        let Some(Active::Torrent(progress)) = run.active() else {
            return false;
        };
        let key = progress.key;
        if run.stop_reason() == Some(StopReason::UserPause) {
            self.repo.update(run.id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.force_start = false;
                }
            });
        }
        if lock(&self.torrent.pause_after_check).contains(&key) {
            self.repo.update(run.id, |d| {
                d.status = Status::Checking;
                if let Some(t) = d.torrent.as_mut() {
                    t.pause_after_check = true;
                }
            });
            return true;
        }
        if run.stop_reason() == Some(StopReason::UserPause)
            && let Some(relay) = self.torrent.relay.get().cloned()
        {
            let time = self.stop_time();
            tokio::spawn(async move { relay.announce_stopped(key, time).await });
        }
        false
    }

    /// A torrent paused while checking: once the check is over it is paused for real.
    pub(crate) fn after_checks(&self, snaps: &saganak_torrent::snapshot::Snapshots) {
        let waiting: Vec<HashKey> = lock(&self.torrent.pause_after_check).iter().copied().collect();
        for key in waiting {
            let Some(id) = self.torrent.id_of(&key) else { continue };
            let still_checking = snaps
                .get(&key)
                .is_some_and(|s| s.state == EngineTorrentState::Initializing);
            let gave_up = self.repo.get(id).is_none_or(|d| d.status != Status::Checking);
            if still_checking && !gave_up {
                continue;
            }
            lock(&self.torrent.pause_after_check).remove(&key);
            if let Some(engine) = self.torrent.engine() {
                engine.pause_now(key);
            }
            self.repo.update(id, |d| {
                if d.status == Status::Checking {
                    d.status = Status::Paused;
                }
                if let Some(t) = d.torrent.as_mut() {
                    t.pause_after_check = false;
                }
            });
        }
    }
}
