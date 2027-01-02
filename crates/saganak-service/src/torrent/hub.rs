//! Owns the torrent engine for the service and keeps the app's view of every torrent in it.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use saganak_domain::download::DownloadId;
use saganak_domain::torrent::{SeedCounters, SessionFrom, TorrentFiles};
use saganak_engine::now_ms;
use saganak_torrent::EngineHandle;
use saganak_torrent::config::EngineConfig;
use saganak_torrent::snapshot::{EngineTorrentState, Snapshots};
use saganak_torrent::status::{EngineStatus, HashKey};
use saganak_torrent::storage::{HandleBudget, StorageRegistry};
use tokio::sync::watch;

use super::coalesce::{self, Dirty};
use super::live::{TorrentLive, from_snapshot};
use super::mapping::PortMapping;
use super::session::{Session, SessionTotals};
use super::traffic;
use crate::service::{Inner, lock};

/// How often a running torrent's progress is written to the list.
const SAVE_EVERY: Duration = Duration::from_secs(5);
const COUNTERS_EVERY: Duration = Duration::from_secs(60);

pub type LiveMap = BTreeMap<DownloadId, Arc<TorrentLive>>;

#[derive(Default, Clone, Copy)]
struct Counters {
    /// What earlier engine sessions added up to.
    base: SeedCounters,
    latest: SeedCounters,
    /// Uploaded in this engine session as last seen.
    session: u64,
    /// The upload total when sharing time was last counted.
    counted_at: u64,
}

impl Counters {
    fn seeding(&mut self, ms: u64) {
        self.base.seeding_ms += ms;
        if self.latest.uploaded > self.counted_at {
            self.base.idle_ms = 0;
        } else {
            self.base.idle_ms += ms;
        }
        self.counted_at = self.latest.uploaded;
        self.latest = SeedCounters {
            uploaded: self.latest.uploaded,
            ..self.base
        };
    }

    /// The engine counts from zero again when a torrent is added back, so what it had counted joins the base.
    fn uploaded(&mut self, session: u64) {
        if session < self.session {
            self.base.uploaded = self.latest.uploaded;
        }
        self.session = session;
        self.latest = SeedCounters {
            uploaded: self.base.uploaded + session,
            ..self.base
        };
    }

    const fn seen_complete(&mut self, at: i64) {
        self.base.complete_at = at;
        self.latest.complete_at = at;
    }
}

pub(crate) struct TorrentHub {
    engine: OnceLock<EngineHandle>,
    pub registry: Arc<StorageRegistry>,
    files: Mutex<HashMap<DownloadId, Arc<Mutex<TorrentFiles>>>>,
    counters: Mutex<HashMap<DownloadId, Counters>>,
    /// Kept while the torrent is out of the engine, until it is deleted for good.
    sessions: Mutex<HashMap<DownloadId, Session>>,
    keys: Mutex<HashMap<HashKey, DownloadId>>,
    saved: Mutex<HashMap<DownloadId, Instant>>,
    traffic: Mutex<HashMap<HashKey, (u64, u64)>>,
    pub live: watch::Sender<LiveMap>,
    pub dirty: Dirty,
    pub blobs: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    pub lookups: Mutex<HashMap<u64, (Option<HashKey>, tokio::task::AbortHandle)>>,
    pub announcer: tokio::sync::OnceCell<Arc<saganak_torrent::announce::Announcer>>,
    /// Torrents running only to be checked again; an unfinished one is paused afterwards, a finished one
    /// repaired.
    pub check_only: Mutex<std::collections::HashSet<DownloadId>>,
    pub splitter: OnceLock<saganak_torrent::splitter::Splitter>,
    pub tracker_splitter: OnceLock<saganak_torrent::splitter::Splitter>,
    pub pause_after_check: Mutex<std::collections::HashSet<HashKey>>,
    /// Finished files the storage hasn't been told about yet.
    pub finished: Mutex<Vec<(DownloadId, u32)>>,
    /// Files to open once they are finished; only for this run.
    pub open_when_done: Mutex<std::collections::BTreeSet<(DownloadId, u32)>>,
    pub proxy_noted: std::sync::atomic::AtomicBool,
    /// The app didn't end properly last time.
    pub doubted: std::sync::atomic::AtomicBool,
    /// What the engine was last told to run with.
    pub config: tokio::sync::Mutex<Option<EngineConfig>>,
    pub seeding: Mutex<BTreeMap<DownloadId, super::seeding::Seeder>>,
    pub seed_timer: std::sync::atomic::AtomicBool,
    /// The system took the background away; nothing is shared until the app is back on screen.
    pub background_lost: std::sync::atomic::AtomicBool,
    pub pace: Mutex<HashMap<DownloadId, super::queue::Pace>>,
    /// A share question is about to be announced.
    pub asking: std::sync::atomic::AtomicBool,
    pub ip_filter: super::ipfilter::IpFilter,
    pub opened: super::mapping::Opened,
    pub countries: super::countries::Countries,
    /// Torrents out of the engine while their files are renamed or moved.
    pub held: Mutex<HashMap<DownloadId, Arc<super::hold::HoldState>>>,
    /// Held while an imported torrent's files are taken over, one torrent at a time.
    pub adopting: Mutex<()>,
    /// Held while the public trackers are downloaded.
    pub fetching_trackers: tokio::sync::Mutex<()>,
}

impl TorrentHub {
    pub fn new() -> Self {
        Self {
            engine: OnceLock::new(),
            registry: StorageRegistry::new(HandleBudget::for_this_system()),
            files: Mutex::default(),
            counters: Mutex::default(),
            sessions: Mutex::default(),
            keys: Mutex::default(),
            saved: Mutex::default(),
            traffic: Mutex::default(),
            live: watch::Sender::new(BTreeMap::new()),
            dirty: Dirty::default(),
            blobs: Mutex::default(),
            lookups: Mutex::default(),
            announcer: tokio::sync::OnceCell::new(),
            check_only: Mutex::default(),
            splitter: OnceLock::new(),
            tracker_splitter: OnceLock::new(),
            pause_after_check: Mutex::default(),
            finished: Mutex::default(),
            open_when_done: Mutex::default(),
            proxy_noted: std::sync::atomic::AtomicBool::new(false),
            doubted: std::sync::atomic::AtomicBool::new(false),
            config: tokio::sync::Mutex::default(),
            seeding: Mutex::default(),
            seed_timer: std::sync::atomic::AtomicBool::new(false),
            background_lost: std::sync::atomic::AtomicBool::new(false),
            pace: Mutex::default(),
            asking: std::sync::atomic::AtomicBool::new(false),
            ip_filter: super::ipfilter::IpFilter::default(),
            opened: super::mapping::Opened::default(),
            countries: super::countries::Countries::default(),
            held: Mutex::default(),
            adopting: Mutex::default(),
            fetching_trackers: tokio::sync::Mutex::default(),
        }
    }

    /// A torrent the engine now serves for this download.
    pub fn bind(&self, id: DownloadId, key: HashKey, files: Arc<Mutex<TorrentFiles>>, counters: SeedCounters) {
        lock(&self.keys).insert(key, id);
        lock(&self.files).insert(id, files);
        let mut all = lock(&self.counters);
        // What was last written may be a minute old.
        let counters = all.get(&id).map_or(counters, |c| c.latest);
        all.insert(
            id,
            Counters {
                base: counters,
                latest: counters,
                session: 0,
                counted_at: counters.uploaded,
            },
        );
    }

    /// The torrent left the engine; what it shared is added to its totals.
    pub fn unbind(&self, id: DownloadId) -> Option<SeedCounters> {
        lock(&self.keys).retain(|_, v| *v != id);
        lock(&self.files).remove(&id);
        lock(&self.saved).remove(&id);
        self.live.send_if_modified(|m| m.remove(&id).is_some());
        lock(&self.counters).remove(&id).map(|c| c.latest)
    }

    /// How far moving its files is, shown like a check's progress.
    pub fn show_moved(&self, id: DownloadId, thousandths: u16) {
        self.live.send_if_modified(|map| {
            if map.get(&id).is_some_and(|l| l.checking == Some(thousandths)) {
                return false;
            }
            let live = TorrentLive {
                checking: Some(thousandths),
                ..TorrentLive::default()
            };
            map.insert(id, Arc::new(live));
            true
        });
    }

    pub fn bound_keys(&self) -> Vec<HashKey> {
        lock(&self.keys).keys().copied().collect()
    }

    pub fn engine(&self) -> Option<&EngineHandle> {
        self.engine.get()
    }

    pub fn id_of(&self, key: &HashKey) -> Option<DownloadId> {
        lock(&self.keys).get(key).copied()
    }

    /// Builds new live figures and replaces only those that changed, so unchanged torrents keep their `Arc`.
    pub fn apply(&self, snaps: &Snapshots) -> Vec<(DownloadId, u64, bool)> {
        let keys = lock(&self.keys).clone();
        let mut counters = lock(&self.counters);
        let mut built = Vec::with_capacity(snaps.len());
        let mut progress = Vec::new();
        let now = now_ms();
        for (key, snap) in snaps {
            let Some(&id) = keys.get(key) else { continue };
            let entry = counters.entry(id).or_default();
            entry.uploaded(snap.uploaded_session);
            if snap.peers.seeders > 0 {
                entry.seen_complete(now);
            }
            built.push((id, from_snapshot(snap, &entry.base)));
            progress.push((id, snap.have, snap.finished));
        }
        drop(counters);
        let present: Vec<DownloadId> = built.iter().map(|(id, _)| *id).collect();
        self.live.send_if_modified(|map| {
            let mut changed = false;
            for (id, live) in built {
                if map.get(&id).is_none_or(|old| **old != live) {
                    map.insert(id, Arc::new(live));
                    changed = true;
                }
            }
            let before = map.len();
            let held = lock(&self.held);
            map.retain(|id, _| present.contains(id) || held.contains_key(id));
            changed || map.len() != before
        });
        progress
    }

    pub fn files_of(&self, id: DownloadId) -> Option<Arc<Mutex<TorrentFiles>>> {
        lock(&self.files).get(&id).cloned()
    }

    pub fn seed_counters(&self, id: DownloadId) -> Option<SeedCounters> {
        lock(&self.counters).get(&id).map(|c| c.latest)
    }

    pub fn count_seeding(&self, id: DownloadId, time: Duration) {
        if let Some(c) = lock(&self.counters).get_mut(&id) {
            c.seeding(u64::try_from(time.as_millis()).unwrap_or(u64::MAX));
        }
    }

    fn count_sessions(&self, snaps: &Snapshots, moved: &[traffic::Moved]) {
        let keys = lock(&self.keys).clone();
        let mut sessions = lock(&self.sessions);
        for m in moved {
            if let Some(id) = keys.get(&m.key) {
                sessions.entry(*id).or_default().moved(m.down, m.up);
            }
        }
        for (key, snap) in snaps {
            if let Some(id) = keys.get(key) {
                let session = sessions.entry(*id).or_default();
                session.look(snap.fetched_session, snap.downloaded_session, snap.unfinished);
                if snap.state == EngineTorrentState::Paused {
                    session.paused();
                }
                session.arriving(snap.arriving);
            }
        }
    }

    /// The torrent was paused, or waits for its turn; its next start is a new one.
    pub fn rest(&self, id: DownloadId) {
        if let Some(session) = lock(&self.sessions).get_mut(&id) {
            session.rest();
        }
    }

    pub fn start(&self, id: DownloadId) {
        if let Some(session) = lock(&self.sessions).get_mut(&id) {
            session.start();
        }
    }

    pub fn session_totals(&self, id: DownloadId, from: SessionFrom) -> SessionTotals {
        lock(&self.sessions).get(&id).map_or_default(|s| match from {
            SessionFrom::Opened => s.since_opened(),
            SessionFrom::Started => s.since_started(),
        })
    }

    pub fn forget_session(&self, id: DownloadId) {
        lock(&self.sessions).remove(&id);
    }

    pub fn counters_to_save(&self) -> Vec<(DownloadId, SeedCounters)> {
        lock(&self.counters).iter().map(|(id, c)| (*id, c.latest)).collect()
    }
}

impl Inner {
    /// The engine, started on first use; its session starts only while a lease is held.
    pub(crate) fn torrent_engine(self: &Arc<Self>) -> &EngineHandle {
        self.torrent.engine.get_or_init(|| {
            let config = self.torrent_config();
            self.tune_storage();
            if let Ok(mut current) = self.torrent.config.try_lock() {
                *current = Some(config.clone());
            }
            let engine = EngineHandle::spawn(config, Arc::clone(&self.torrent.registry));
            watch_snapshots(Arc::downgrade(self), engine.snapshots());
            announce_changes(Arc::downgrade(self));
            save_counters(Arc::downgrade(self));
            super::disk::watch_disks(self);
            super::finished::watch_finished(Arc::downgrade(self));
            super::multicast::watch_multicast(self, &engine);
            super::network::watch_network(Arc::downgrade(self), self.network.clone());
            super::speed::watch_speed(Arc::downgrade(self), &engine);
            super::mapping::watch_mapping(Arc::downgrade(self));
            super::lists::watch_lists(Arc::downgrade(self));
            engine
        })
    }

    fn on_snapshots(self: &Arc<Self>, snaps: &Snapshots) {
        let all_moved = traffic::deltas(&mut lock(&self.torrent.traffic), snaps);
        self.torrent.count_sessions(snaps, &all_moved);
        for moved in all_moved {
            if self.torrent.id_of(&moved.key).is_some() {
                self.stats.add_bytes(traffic::DOMAIN_URL, moved.down, moved.speed);
                self.stats.add_uploaded(traffic::DOMAIN_URL, moved.up);
            }
        }
        self.after_checks(snaps);
        self.take_storage_notes();
        let now = Instant::now();
        for (id, have, finished) in self.torrent.apply(snaps) {
            let due = {
                let mut saved = lock(&self.torrent.saved);
                let last = saved.get(&id).copied();
                let due = finished || last.is_none_or(|at| now.duration_since(at) >= SAVE_EVERY);
                if due {
                    saved.insert(id, now);
                }
                due
            };
            if !due {
                continue;
            }
            let active = self.running(id).map(|run| run.active_ms());
            let changed = self.repo.update_quiet(id, |d| {
                d.downloaded_bytes = have;
                d.active_ms = active.unwrap_or(d.active_ms);
            });
            if changed == Some(true) {
                self.torrent.dirty.mark(id);
            }
        }
    }

    /// What the storage noticed since the last look: files we made, finished files and disk trouble.
    pub(super) fn take_storage_notes(&self) {
        use saganak_domain::log::{LogCategory, LogLevel};
        use saganak_torrent::storage::StorageNote;
        let mut receipts: HashMap<DownloadId, Vec<saganak_domain::torrent::FileReceipt>> = HashMap::new();
        let mut finished = Vec::new();
        for (key, note) in self.torrent.registry.notes.take() {
            let Some(id) = self.torrent.id_of(&key) else { continue };
            let d = self.repo.get(id);
            match note {
                StorageNote::Created(r) => receipts.entry(id).or_default().push(r),
                StorageNote::Done(i) => {
                    finished.push(id);
                    lock(&self.torrent.finished).push((id, i));
                }
                StorageNote::Reopened(i) => {
                    finished.push(id);
                    lock(&self.torrent.finished).retain(|waiting| *waiting != (id, i));
                }
                StorageNote::NoSpace => self.hold_torrent(id, saganak_domain::torrent::WaitReason::DiskAlmostFull),
                StorageNote::Gone => self.hold_torrent(id, saganak_domain::torrent::WaitReason::DiskGone),
                StorageNote::NameTaken(i) => {
                    self.log.say(
                        LogLevel::Warn,
                        LogCategory::Storage,
                        d.as_ref(),
                        "log_torrent_name_taken",
                        &[&i],
                        None,
                    );
                }
                StorageNote::Error { file, error } => {
                    self.log.say(
                        LogLevel::Error,
                        LogCategory::Storage,
                        d.as_ref(),
                        "log_torrent_damaged",
                        &[&file],
                        Some(&error),
                    );
                }
                StorageNote::NamePending(_) => {}
            }
        }
        for (id, list) in receipts {
            let _ = self.db.torrents().add_receipts(id, &list);
        }
        finished.dedup();
        for id in finished {
            if let Some(files) = lock(&self.torrent.files).get(&id).cloned() {
                let done = lock(&files).done.clone();
                let _ = self.db.torrents().put_done(id, &done);
            }
        }
    }

    pub(crate) fn flush_torrent_counters(&self) {
        let rows = self.torrent.counters_to_save();
        if !rows.is_empty() {
            let _ = self.db.torrents().put_counters(&rows);
        }
    }
}

fn watch_snapshots(inner: Weak<Inner>, mut rx: watch::Receiver<Arc<Snapshots>>) {
    tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            let snaps = Arc::clone(&rx.borrow_and_update());
            let Some(inner) = inner.upgrade() else { break };
            inner.on_snapshots(&snaps);
        }
    });
}

fn announce_changes(inner: Weak<Inner>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(coalesce::EVERY).await;
            let Some(inner) = inner.upgrade() else { break };
            let ids = inner.torrent.dirty.take();
            if !ids.is_empty() {
                inner.repo.announce_ids(ids);
            }
        }
    });
}

fn save_counters(inner: Weak<Inner>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(COUNTERS_EVERY).await;
            let Some(inner) = inner.upgrade() else { break };
            inner.flush_torrent_counters();
        }
    });
}

impl crate::DownloadService {
    pub fn torrent_live(&self) -> watch::Receiver<LiveMap> {
        self.inner.torrent.live.subscribe()
    }

    /// The engine's state without starting it; `None` while it hasn't been needed yet.
    pub fn torrent_status(&self) -> Option<EngineStatus> {
        let mut status = self.inner.torrent.engine()?.status().borrow().clone();
        status.port_mapped = match self.port_mapping() {
            PortMapping::Open => Some(true),
            PortMapping::Failed => Some(false),
            PortMapping::Off | PortMapping::Trying | PortMapping::PublicNetwork => None,
        };
        Some(status)
    }

    /// Whether a system proxy was found, which torrents don't use.
    pub fn torrent_system_proxy(&self) -> bool {
        self.inner.torrent_gate() == Ok(super::gate::GateNote::SystemProxyIgnored)
    }

    pub fn torrent_engine(&self) -> watch::Receiver<EngineStatus> {
        self.inner.torrent_engine().status()
    }
}

#[cfg(test)]
mod tests {
    use saganak_torrent::snapshot::{PeerCounts, TorrentSnapshot};

    use super::*;

    fn snap(have: u64) -> TorrentSnapshot {
        TorrentSnapshot {
            state: EngineTorrentState::Live,
            have,
            done: have,
            arriving: 0,
            total: 1000,
            selected: 1000,
            down_bps: 10,
            up_bps: 0,
            uploaded_session: 0,
            downloaded_session: have,
            fetched_session: have,
            unfinished: 0,
            peers: PeerCounts::default(),
            finished: false,
            checked: 0,
            pieces_done: 0,
            buckets: None,
            file_progress: None,
        }
    }

    #[test]
    fn unchanged_torrents_keep_their_figures() {
        let hub = TorrentHub::new();
        let (a, b) = (DownloadId(1), DownloadId(2));
        hub.bind(a, [1; 20], Arc::default(), SeedCounters::default());
        hub.bind(b, [2; 20], Arc::default(), SeedCounters::default());
        let mut snaps = Snapshots::new();
        snaps.insert([1; 20], snap(10));
        snaps.insert([2; 20], snap(20));
        hub.apply(&snaps);
        let first = hub.live.borrow().clone();
        snaps.insert(
            [2; 20],
            TorrentSnapshot {
                down_bps: 99,
                ..snap(30)
            },
        );
        hub.apply(&snaps);
        let second = hub.live.borrow().clone();
        assert!(Arc::ptr_eq(&first[&a], &second[&a]));
        assert!(!Arc::ptr_eq(&first[&b], &second[&b]));
        hub.unbind(a);
        assert!(!hub.live.borrow().contains_key(&a));
    }

    #[test]
    fn the_last_complete_copy_is_remembered() {
        let hub = TorrentHub::new();
        let id = DownloadId(1);
        hub.bind(id, [1; 20], Arc::default(), SeedCounters::default());
        let look = |seeders, uploaded_session| {
            let snap = TorrentSnapshot {
                peers: PeerCounts {
                    seeders,
                    ..PeerCounts::default()
                },
                uploaded_session,
                ..snap(10)
            };
            hub.apply(&[([1; 20], snap)].into());
            hub.count_seeding(id, Duration::from_secs(1));
            hub.seed_counters(id).unwrap().complete_at
        };
        assert_eq!(look(0, 0), 0);
        let seen = look(1, 0);
        assert!(seen > 0);
        assert_eq!(look(0, 500), seen, "uploads and shared time leave it alone");
    }

    #[test]
    fn a_session_outlives_the_engines_part_in_it() {
        let hub = TorrentHub::new();
        let id = DownloadId(1);
        hub.bind(id, [1; 20], Arc::default(), SeedCounters::default());
        let moved = traffic::Moved {
            key: [1; 20],
            down: 10,
            up: 3,
            speed: 0,
        };
        let stranger = traffic::Moved { key: [2; 20], ..moved };
        hub.count_sessions(&[([1; 20], snap(10))].into(), &[moved, stranger]);
        hub.unbind(id);
        let totals = SessionTotals {
            down: 10,
            up: 3,
            wasted: 0,
        };
        assert_eq!(hub.session_totals(id, SessionFrom::Opened), totals);
        hub.rest(id);
        hub.start(id);
        assert_eq!(hub.session_totals(id, SessionFrom::Opened), totals);
        assert_eq!(hub.session_totals(id, SessionFrom::Started), SessionTotals::default());
        hub.forget_session(id);
        assert_eq!(hub.session_totals(id, SessionFrom::Opened), SessionTotals::default());
    }

    #[test]
    fn uploads_add_up_when_a_torrent_is_added_back() {
        let mut c = Counters::default();
        c.base.uploaded = 1000;
        c.latest = c.base;
        for (session, total) in [(0, 1000), (300, 1300), (500, 1500), (0, 1500), (40, 1540), (10, 1550)] {
            c.uploaded(session);
            assert_eq!(c.latest.uploaded, total, "{session}");
        }
    }

    #[test]
    fn idle_time_starts_over_with_every_upload() {
        let mut c = Counters::default();
        c.seeding(5000);
        c.seeding(5000);
        assert_eq!((c.latest.seeding_ms, c.latest.idle_ms), (10_000, 10_000));
        c.uploaded(10);
        c.seeding(5000);
        assert_eq!((c.latest.seeding_ms, c.latest.idle_ms), (15_000, 0));
        c.seeding(2000);
        assert_eq!((c.latest.uploaded, c.latest.idle_ms), (10, 2000));
    }
}
