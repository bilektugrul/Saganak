//! What the details of a torrent show and change.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::{Arc, Weak};
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::torrent::trackers::{BadLine, parse_text, to_text};
use saganak_domain::torrent::{
    FileDone, FilePriority, PieceOrder, SeedStop, TorrentFiles, TorrentMeta, TorrentSpec, WaitReason, layout,
};
use saganak_torrent::announce::{DropReason, Heard, refusal};
use saganak_torrent::change::Change;
use saganak_torrent::command::Command;
use saganak_torrent::details::{PeerRow, PieceMap, copies};
use saganak_torrent::level;
use saganak_torrent::snapshot::Detail;
use saganak_torrent::status::HashKey;

use super::machine;
use super::run::wanted_files;
use super::trackers::tiers_of;
use crate::run::StopReason;
use crate::service::{DownloadService, Inner, lock};

/// A torrent added to the engine again forgets what is watched, so a subscription repeats itself.
const WATCH_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TorrentCallError {
    #[error("not a torrent")]
    NotTorrent,
    #[error("the torrent's file list isn't known yet")]
    NoMetadata,
    #[error("{} lines aren't tracker addresses", .0.len())]
    BadTrackers(Vec<BadLine>),
    #[error("the torrent's files are being checked or changed")]
    Busy,
    #[error("this name can't be used")]
    BadName,
    #[error("the torrent has no folder of its own")]
    NoFolder,
    #[error("{0} already exists")]
    Taken(String),
    #[error("{0}")]
    Disk(String),
    #[error("not enough free space")]
    NoSpace { needed: u64, free: u64 },
    #[error("start it once first: until then its files belong to the app it came from")]
    Borrowed,
    #[error("{0}")]
    Engine(String),
}

pub(super) fn engine_error(e: impl std::fmt::Display) -> TorrentCallError {
    TorrentCallError::Engine(e.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRow {
    pub index: u32,
    /// Where the file goes, from the save folder on.
    pub path: String,
    pub size: u64,
    pub priority: FilePriority,
    pub done: FileDone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackerState {
    NotContacted,
    Working,
    Failed(String),
    Dropped(DropReason),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackerRow {
    /// From 0.
    pub tier: u32,
    pub url: String,
    pub state: TrackerState,
    pub warning: Option<String>,
    pub seeds: Option<u32>,
    pub leechers: Option<u32>,
    pub downloaded: Option<u32>,
    pub heard_at: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddPeersReport {
    pub added: usize,
    /// Texts that aren't an address with a port.
    pub bad: Vec<String>,
    /// Local addresses while those are turned off, or banned ones.
    pub refused: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailTab {
    Files,
    Trackers,
    Pieces,
}

/// Keeps one tab's figures coming while it is open.
pub struct TorrentSubscription {
    inner: Weak<Inner>,
    key: HashKey,
    runtime: tokio::runtime::Handle,
    task: tokio::task::AbortHandle,
}

impl Drop for TorrentSubscription {
    fn drop(&mut self) {
        self.task.abort();
        let (inner, key) = (Weak::clone(&self.inner), self.key);
        self.runtime.spawn(async move {
            if let Some(inner) = inner.upgrade() {
                inner.watch_detail(key, Detail::List).await;
            }
        });
    }
}

fn row_of(tier: u32, url: &str, dropped: Option<DropReason>, heard: Option<&Heard>) -> TrackerRow {
    let state = match (dropped, heard) {
        (Some(reason), _) => TrackerState::Dropped(reason),
        (None, Some(h)) => h.failure.clone().map_or(TrackerState::Working, TrackerState::Failed),
        (None, None) => TrackerState::NotContacted,
    };
    TrackerRow {
        tier,
        url: url.to_owned(),
        state,
        warning: heard.and_then(|h| h.warning.clone()),
        seeds: heard.and_then(|h| h.seeds),
        leechers: heard.and_then(|h| h.leechers),
        downloaded: heard.and_then(|h| h.downloaded),
        heard_at: heard.map(|h| h.at_ms),
    }
}

/// Which trackers have to be added and removed to turn the torrent's own list into `tiers`.
fn edits(own: &[Vec<String>], tiers: &[Vec<String>]) -> (Vec<Vec<String>>, Vec<String>) {
    let is_own = |url: &String| own.iter().flatten().any(|o| o == url);
    let extra = tiers
        .iter()
        .map(|t| t.iter().filter(|u| !is_own(u)).cloned().collect::<Vec<_>>())
        .filter(|t| !t.is_empty())
        .collect();
    let removed = own
        .iter()
        .flatten()
        .filter(|o| !tiers.iter().flatten().any(|u| u == *o))
        .cloned()
        .collect();
    (extra, removed)
}

/// Added trackers the user took out, and those they took out before; the lists in the settings don't bring them back.
fn left_out(before: &TorrentSpec, now: &[Vec<String>]) -> Vec<String> {
    let known: Vec<String> = before
        .extra_trackers
        .iter()
        .flatten()
        .chain(&before.removed_trackers)
        .cloned()
        .collect();
    edits(&[known], now).1
}

pub(super) struct Parts {
    pub d: Download,
    pub spec: TorrentSpec,
    pub key: HashKey,
    pub bytes: Arc<Vec<u8>>,
    pub meta: TorrentMeta,
}

impl Inner {
    pub(super) fn torrent_key(&self, id: DownloadId) -> Option<HashKey> {
        self.repo
            .with(id, |d| d.torrent.as_ref().and_then(|t| t.hash).and_then(|h| h.v1))
            .flatten()
    }

    pub(super) fn torrent_parts(&self, id: DownloadId) -> Result<Parts, TorrentCallError> {
        let d = self.repo.get(id).ok_or(TorrentCallError::NotTorrent)?;
        let spec = d.torrent.clone().ok_or(TorrentCallError::NotTorrent)?;
        let hash = spec.hash.ok_or(TorrentCallError::NotTorrent)?;
        let key = hash.v1.ok_or(TorrentCallError::NotTorrent)?;
        let bytes = self.known_torrent(&hash.key()).ok_or(TorrentCallError::NoMetadata)?;
        let meta = saganak_torrent::meta::read(&bytes, &self.read_limits()).map_err(engine_error)?;
        Ok(Parts {
            d,
            spec,
            key,
            bytes,
            meta,
        })
    }

    pub(super) fn stored_files(&self, id: DownloadId) -> TorrentFiles {
        if let Some(files) = self.torrent.files_of(id) {
            return lock(&files).clone();
        }
        let stored = self.db.torrents().state(id).ok().flatten();
        stored.map_or_default(|(files, _)| files)
    }

    async fn watch_detail(&self, key: HashKey, detail: Detail) {
        if let Some(engine) = self.torrent.engine() {
            engine.send(Command::Watch { key, detail }).await;
        }
    }

    async fn change_torrent(&self, id: DownloadId, key: HashKey, changes: Vec<Change>) {
        if self.torrent.id_of(&key) == Some(id)
            && let Some(engine) = self.torrent.engine()
        {
            let _ = engine.call(|reply| Command::Apply { key, changes, reply }).await;
        }
    }

    /// Tells the engine a torrent's own speed and peer limits.
    pub(crate) fn apply_torrent_limits(self: &Arc<Self>, id: DownloadId) {
        let Some(key) = self.torrent_key(id) else { return };
        let Some(d) = self.repo.get(id) else { return };
        let Some(spec) = d.torrent else { return };
        let bps = |v: u64| NonZeroU32::new(u32::try_from(v).unwrap_or(u32::MAX));
        let changes = vec![
            Change::Limits {
                down: bps(d.speed_limit),
                up: bps(spec.upload_limit),
            },
            Change::PeerLimit(spec.peer_limit),
        ];
        let inner = Arc::clone(self);
        tokio::spawn(async move { inner.change_torrent(id, key, changes).await });
    }

    async fn select_files(
        self: &Arc<Self>,
        id: DownloadId,
        changes: &[(u32, FilePriority)],
    ) -> Result<(), TorrentCallError> {
        if self.is_held(id) {
            return Err(TorrentCallError::Busy);
        }
        let parts = self.torrent_parts(id)?;
        let mut files = self.stored_files(id);
        files.priorities.resize(parts.meta.files.len(), FilePriority::Normal);
        let before = wanted_files(&parts.meta, &files.priorities);
        let chosen_before = files.priorities.clone();
        for (index, priority) in changes {
            if let Some(p) = files.priorities.get_mut(*index as usize) {
                *p = *priority;
            }
        }
        let wanted = wanted_files(&parts.meta, &files.priorities);
        let finished = matches!(parts.d.status, Status::Completed | Status::Seeding);
        if let Some(bound) = self.torrent.files_of(id) {
            lock(&bound).priorities.clone_from(&files.priorities);
        }
        let _ = self.db.torrents().put_files(id, &files);
        if wanted == before {
            return if finished || wanted.is_empty() {
                Ok(())
            } else {
                self.tell_files(id, parts.key, wanted, &files.priorities).await
            };
        }
        let size = |i: &u32| parts.meta.files.get(*i as usize).map_or(0, |f| f.size);
        let total: u64 = wanted.iter().map(size).sum();
        self.repo.update(id, |d| d.total_bytes = Some(total));
        if wanted.is_empty() {
            self.rest_without_files(id).await;
            return Ok(());
        }
        if finished && !wanted.is_subset(&before) {
            self.pause_seeding(id, SeedStop::Waiting);
            self.repo.update(id, |d| {
                d.status = Status::Queued;
                d.finished_at = None;
                if let Some(t) = d.torrent.as_mut() {
                    t.seed_stop = None;
                }
            });
            self.pump();
            return Ok(());
        }
        if finished {
            self.repo.update(id, |d| d.downloaded_bytes = total);
        }
        let told = self.tell_files(id, parts.key, wanted, &files.priorities).await;
        if told.is_err() {
            self.take_selection_back(&parts.d, chosen_before);
        } else if parts.spec.wait == Some(WaitReason::NoFilesSelected) {
            self.repo.update(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.wait = None;
                }
            });
        }
        told
    }

    /// The engine refused a selection, so the one before it holds.
    fn take_selection_back(&self, d: &Download, priorities: Vec<FilePriority>) {
        if let Some(bound) = self.torrent.files_of(d.id) {
            lock(&bound).priorities.clone_from(&priorities);
        }
        let mut files = self.stored_files(d.id);
        files.priorities = priorities;
        let _ = self.db.torrents().put_files(d.id, &files);
        self.repo.update(d.id, |now| {
            now.total_bytes = d.total_bytes;
            if d.status.is_seeding() || d.status == Status::Completed {
                now.downloaded_bytes = d.downloaded_bytes;
            }
        });
    }

    async fn tell_files(
        &self,
        id: DownloadId,
        key: HashKey,
        wanted: BTreeSet<u32>,
        priorities: &[FilePriority],
    ) -> Result<(), TorrentCallError> {
        let priorities = priorities.iter().map(|p| level(*p)).collect();
        let Some(engine) = self.torrent.engine().filter(|_| self.torrent.id_of(&key) == Some(id)) else {
            return Ok(());
        };
        match engine
            .call(|reply| Command::SetFiles {
                key,
                wanted,
                priorities,
                reply,
            })
            .await
        {
            // It takes the selection along when it joins.
            Ok(()) | Err(saganak_torrent::TorrentError::NotLoaded) => Ok(()),
            Err(e) => Err(engine_error(e)),
        }
    }

    /// The engine can't run a torrent without files, so it is paused until some are chosen.
    async fn rest_without_files(self: &Arc<Self>, id: DownloadId) {
        self.pause_seeding(id, SeedStop::FilesChanged);
        if let Some(run) = self.running(id) {
            run.stop(StopReason::UserPause);
            run.wait_finished().await;
        }
        self.repo.update(id, |d| {
            d.status = Status::Paused;
            if let Some(t) = d.torrent.as_mut() {
                t.wait = Some(WaitReason::NoFilesSelected);
                t.seed_stop = None;
            }
        });
    }

    fn tracker_rows(&self, parts: &Parts) -> Vec<TrackerRow> {
        let (reach, udp) = (self.tracker_reach(), !self.udp_trackers_left_out());
        let heard = self.torrent.announcer.get().map_or_default(|a| a.heard(parts.key));
        let mut rows = Vec::new();
        for (tier, urls) in (0u32..).zip(tiers_of(&parts.meta, &parts.spec)) {
            for url in urls {
                let dropped = refusal(&url, &reach, udp);
                rows.push(row_of(tier, &url, dropped, heard.get(&url)));
            }
        }
        rows
    }

    async fn check_again(self: &Arc<Self>, id: DownloadId) {
        let untouched = self.repo.with(id, Download::is_untouched) == Some(true);
        let Some(key) = self.torrent_key(id).filter(|_| !untouched && !self.is_held(id)) else {
            return;
        };
        if self.running(id).is_some() {
            if let Some(engine) = self.torrent.engine() {
                let _ = engine.call(|reply| Command::Recheck(key, reply)).await;
            }
            return;
        }
        let shareable = |d: &Download| matches!(d.status, Status::Completed | Status::Seeding | Status::Paused);
        if !self
            .repo
            .with(id, |d| shareable(d) || d.status == Status::Failed)
            .unwrap_or(false)
        {
            return;
        }
        self.pause_seeding(id, SeedStop::Waiting);
        self.flush_torrent_counters();
        if let Some(engine) = self.torrent.engine() {
            let _ = engine.call(|reply| Command::Remove(key, reply)).await;
        }
        saganak_torrent::forget_map(&self.platform.data_dir(), &key);
        lock(&self.torrent.check_only).insert(id);
        self.repo.update(id, |d| {
            d.status = Status::Queued;
            d.failure = None;
            if let Some(t) = d.torrent.as_mut() {
                t.seed_stop = None;
            }
        });
        self.pump();
    }
}

impl DownloadService {
    /// # Errors
    /// Not a torrent, or its file list isn't known yet.
    pub fn torrent_files(&self, id: DownloadId) -> Result<Vec<FileRow>, TorrentCallError> {
        let parts = self.inner.torrent_parts(id)?;
        let files = self.inner.stored_files(id);
        let paths = layout::paths(&parts.meta, &parts.spec, &files.renamed);
        let rows = (0u32..).zip(&parts.meta.files).zip(paths);
        Ok(rows
            .filter_map(|((index, file), path)| {
                let at = index as usize;
                Some(FileRow {
                    index,
                    path: path?.as_str().to_owned(),
                    size: file.size,
                    priority: files.priorities.get(at).copied().unwrap_or_default(),
                    done: files.done.get(at).copied().unwrap_or_default(),
                })
            })
            .collect())
    }

    /// Bytes present per file while the torrent runs; needs a subscription to the files.
    pub fn torrent_file_progress(&self, id: DownloadId) -> Option<Arc<[u64]>> {
        let key = self.inner.torrent_key(id)?;
        let snapshots = self.inner.torrent.engine()?.snapshots().borrow().clone();
        snapshots.get(&key)?.file_progress.clone()
    }

    /// With no file left selected the torrent pauses; new ones on a finished torrent are downloaded.
    ///
    /// # Errors
    /// Not a torrent, its file list isn't known yet, or the engine refused.
    pub async fn set_file_priorities(
        &self,
        id: DownloadId,
        changes: &[(u32, FilePriority)],
    ) -> Result<(), TorrentCallError> {
        self.inner.select_files(id, changes).await
    }

    /// Has the torrents' pieces fetched from the start on, or in any order.
    pub async fn set_in_order(&self, ids: &[DownloadId], on: bool) {
        let inner = &self.inner;
        let order = if on {
            PieceOrder::Sequential {
                first_last: inner.settings().torrent_first_last,
            }
        } else {
            PieceOrder::Default
        };
        for &id in ids {
            inner.repo.update(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.order = order;
                }
            });
            let Some(key) = inner.torrent_key(id).filter(|key| inner.torrent.id_of(key) == Some(id)) else {
                continue;
            };
            if let Some(engine) = inner.torrent.engine() {
                let _ = engine.call(|reply| Command::SetOrder { key, order, reply }).await;
            }
        }
    }

    /// # Errors
    /// Not a torrent, or its file isn't known yet.
    pub fn torrent_trackers(&self, id: DownloadId) -> Result<Vec<TrackerRow>, TorrentCallError> {
        let parts = self.inner.torrent_parts(id)?;
        Ok(self.inner.tracker_rows(&parts))
    }

    /// The hosts of the torrent's trackers without repeats; `None` while its file isn't known.
    pub fn torrent_hosts(&self, id: DownloadId) -> Option<Vec<String>> {
        let parts = self.inner.torrent_parts(id).ok()?;
        let mut hosts: Vec<String> = Vec::new();
        for host in tiers_of(&parts.meta, &parts.spec)
            .iter()
            .flatten()
            .filter_map(|url| saganak_domain::torrent::trackers::host(url))
        {
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        Some(hosts)
    }

    /// The trackers as text for editing: one per line, a blank line between tiers.
    ///
    /// # Errors
    /// Not a torrent, or its file isn't known yet.
    pub fn tracker_text(&self, id: DownloadId) -> Result<String, TorrentCallError> {
        let parts = self.inner.torrent_parts(id)?;
        Ok(to_text(&tiers_of(&parts.meta, &parts.spec)))
    }

    /// Replaces the trackers with those in `text`.
    ///
    /// # Errors
    /// A line isn't a tracker address; nothing changed then.
    pub async fn set_trackers(&self, id: DownloadId, text: &str) -> Result<(), TorrentCallError> {
        let (tiers, bad) = parse_text(text);
        if !bad.is_empty() {
            return Err(TorrentCallError::BadTrackers(bad));
        }
        let inner = &self.inner;
        let mut parts = inner.torrent_parts(id)?;
        let (extra, mut removed) = edits(&parts.meta.trackers, &tiers);
        removed.extend(left_out(&parts.spec, &tiers));
        removed.sort_unstable();
        removed.dedup();
        parts.spec.extra_trackers.clone_from(&extra);
        parts.spec.removed_trackers.clone_from(&removed);
        inner.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.extra_trackers = extra;
                t.removed_trackers = removed;
            }
        });
        if inner.torrent.id_of(&parts.key) == Some(id) {
            inner.tell_trackers(&parts.d, parts.key, &parts.meta, &parts.spec).await;
        }
        Ok(())
    }

    /// The connected peers; empty while the torrent doesn't run.
    pub async fn torrent_peers(&self, id: DownloadId) -> Vec<PeerRow> {
        let inner = &self.inner;
        let (Some(key), Some(engine)) = (inner.torrent_key(id), inner.torrent.engine()) else {
            return Vec::new();
        };
        let mut rows = engine
            .call(|reply| Command::Peers(key, reply))
            .await
            .unwrap_or_default();
        if rows.is_empty() || !inner.settings().torrent_peer_countries {
            return rows;
        }
        let inner = Arc::clone(inner);
        let work = tokio::task::spawn_blocking(move || {
            inner.torrent.countries.tell(&mut rows);
            rows
        });
        work.await.unwrap_or_default()
    }

    /// # Errors
    /// Not a torrent.
    pub async fn add_peers(&self, id: DownloadId, peers: &[String]) -> Result<AddPeersReport, TorrentCallError> {
        let inner = &self.inner;
        let key = inner.torrent_key(id).ok_or(TorrentCallError::NotTorrent)?;
        let lan = inner.settings().torrent_lan_peers;
        let banned = machine::banned(&inner.db);
        let mut report = AddPeersReport::default();
        let mut good: Vec<SocketAddr> = Vec::new();
        for text in peers.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
            match text.parse::<SocketAddr>() {
                Err(_) => report.bad.push(text.to_owned()),
                Ok(at) if banned.contains(&at.ip()) || !(lan || saganak_net::addr::is_public(at.ip())) => {
                    report.refused.push(text.to_owned());
                }
                Ok(at) => good.push(at),
            }
        }
        report.added = good.len();
        if !good.is_empty() {
            inner.repo.update(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    for peer in good.iter().map(ToString::to_string) {
                        if !t.peers.contains(&peer) {
                            t.peers.push(peer);
                        }
                    }
                }
            });
            inner.change_torrent(id, key, vec![Change::AddPeers(good)]).await;
        }
        Ok(report)
    }

    /// Whether the user still has to be told that Windows may ask about letting peers in; until the answer torrents
    /// run without listening.
    pub fn firewall_question(&self) -> bool {
        let inner = &self.inner;
        cfg!(windows)
            && inner.torrent.engine().is_some()
            && inner.settings().torrent_incoming
            && !inner.platform.loopback_torrents()
            && !inner.torrents_proxied()
            && !machine::flag(&inner.db, machine::FIREWALL_ASKED)
    }

    /// `true` the first time only: whether to ask to open torrents with the app.
    pub fn links_question(&self) -> bool {
        let asked = machine::flag(&self.inner.db, machine::LINKS_ASKED);
        machine::set_flag(&self.inner.db, machine::LINKS_ASKED, true);
        !asked
    }

    /// Torrents may listen from now on.
    pub fn answer_firewall(&self) {
        machine::set_flag(&self.inner.db, machine::FIREWALL_ASKED, true);
        self.inner.reconfigure_torrents(false);
    }

    pub fn banned_peers(&self) -> Vec<IpAddr> {
        machine::banned(&self.inner.db)
    }

    /// Never connects to these addresses again, and closes what is open to them.
    pub fn ban_peers(&self, ips: &[IpAddr]) {
        let mut all = self.banned_peers();
        all.extend_from_slice(ips);
        self.set_banned_peers(all);
    }

    pub fn unban_peers(&self, ips: &[IpAddr]) {
        let mut all = self.banned_peers();
        all.retain(|ip| !ips.contains(ip));
        self.set_banned_peers(all);
    }

    fn set_banned_peers(&self, mut ips: Vec<IpAddr>) {
        ips.sort_unstable();
        ips.dedup();
        machine::set_banned(&self.inner.db, &ips);
        self.inner.reconfigure_torrents(false);
    }

    /// `None` while the engine doesn't have the torrent.
    pub async fn torrent_pieces(&self, id: DownloadId) -> Option<PieceMap> {
        let key = self.inner.torrent_key(id)?;
        let engine = self.inner.torrent.engine()?;
        engine.call(|reply| Command::Pieces(key, reply)).await.ok()
    }

    /// How many copies of the torrent its peers have together, in hundredths; `None` while it isn't downloading.
    pub async fn torrent_availability(&self, id: DownloadId) -> Option<u32> {
        if self.inner.repo.with(id, |d| d.status) != Some(Status::Downloading) {
            return None;
        }
        let key = self.inner.torrent_key(id)?;
        let engine = self.inner.torrent.engine()?;
        let counts = engine.call(|reply| Command::Availability(key, reply)).await.ok()?;
        copies(&counts)
    }

    /// Reads every piece again. A paused torrent is paused again afterwards; a finished one fetches what is damaged,
    /// so one whose files still belong to another app is left alone.
    pub async fn recheck_torrents(&self, ids: &[DownloadId]) {
        for &id in ids {
            self.inner.check_again(id).await;
        }
    }

    /// Asks the trackers for peers now, at most once a minute per torrent.
    pub async fn reannounce(&self, ids: &[DownloadId]) {
        for &id in ids {
            if let Some(key) = self.inner.torrent_key(id) {
                self.inner.ask_trackers_again(key).await;
            }
        }
    }

    /// Has to be called on a runtime.
    pub fn subscribe_torrent(&self, id: DownloadId, tab: DetailTab) -> Option<TorrentSubscription> {
        let key = self.inner.torrent_key(id)?;
        let inner = Arc::downgrade(&self.inner);
        let weak = Weak::clone(&inner);
        let task = tokio::spawn(async move {
            if tab == DetailTab::Trackers {
                let announcer = weak.upgrade().and_then(|i| i.torrent.announcer.get().cloned());
                if let Some(announcer) = announcer {
                    announcer.refresh_counts(key).await;
                }
                return;
            }
            let detail = if tab == DetailTab::Files {
                Detail::Files
            } else {
                Detail::Pieces
            };
            loop {
                let Some(inner) = weak.upgrade() else { break };
                inner.watch_detail(key, detail).await;
                drop(inner);
                tokio::time::sleep(WATCH_EVERY).await;
            }
        });
        Some(TorrentSubscription {
            inner,
            key,
            runtime: tokio::runtime::Handle::current(),
            task: task.abort_handle(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edited_tracker_list_becomes_additions_and_removals() {
        let own = [vec!["http://a/x".to_owned(), "http://b/x".to_owned()]];
        let new = [
            vec!["http://b/x".to_owned(), "http://c/x".to_owned()],
            vec!["udp://d:1".to_owned()],
        ];
        let (extra, removed) = edits(&own, &new);
        assert_eq!(extra, [vec!["http://c/x"], vec!["udp://d:1"]]);
        assert_eq!(removed, ["http://a/x"]);
    }

    #[test]
    fn a_tracker_row_tells_what_happened_last() {
        let heard = |failure: Option<&str>| Heard {
            at_ms: 5,
            failure: failure.map(str::to_owned),
            ..Heard::default()
        };
        let state = |url, dropped, heard: Option<&Heard>| row_of(0, url, dropped, heard).state;
        assert_eq!(state("http://a/x", None, Some(&heard(None))), TrackerState::Working);
        assert_eq!(
            state("http://a/x", None, Some(&heard(Some("no")))),
            TrackerState::Failed("no".into())
        );
        assert_eq!(state("http://a/x", None, None), TrackerState::NotContacted);
        assert_eq!(state("udp://a:1", None, None), TrackerState::NotContacted);
        assert_eq!(
            state("udp://a:1", Some(DropReason::UdpBehindProxy), None),
            TrackerState::Dropped(DropReason::UdpBehindProxy)
        );
    }
}
