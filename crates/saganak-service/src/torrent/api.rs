//! What the details of a torrent show and change.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::{Arc, Weak};
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::torrent::trackers::{BadLine, TrackerScheme, parse_text, scheme, to_text};
use saganak_domain::torrent::{
    FileDone, FilePriority, SeedStop, ShareChoice, StopCondition, TorrentFiles, TorrentMeta, TorrentSpec, WaitReason,
    layout, magnet,
};
use saganak_torrent::command::Command;
use saganak_torrent::details::{PeerRow, PieceMap};
use saganak_torrent::meta::{ReadLimits, Rewrite, rewrite};
use saganak_torrent::readd::Change;
use saganak_torrent::relay::{DropReason, Heard, TrackerPlan, plan};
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
    #[error("{0}")]
    Engine(String),
}

fn engine_error(e: impl std::fmt::Display) -> TorrentCallError {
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
    /// Asked by the engine itself, which doesn't tell how it went.
    Udp,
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
        (None, None) if scheme(url) == TrackerScheme::Udp => TrackerState::Udp,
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

struct Parts {
    d: Download,
    spec: TorrentSpec,
    key: HashKey,
    bytes: Arc<Vec<u8>>,
    meta: TorrentMeta,
}

impl Inner {
    fn torrent_key(&self, id: DownloadId) -> Option<HashKey> {
        self.repo
            .with(id, |d| d.torrent.as_ref().and_then(|t| t.hash).and_then(|h| h.v1))
            .flatten()
    }

    fn torrent_parts(&self, id: DownloadId) -> Result<Parts, TorrentCallError> {
        let d = self.repo.get(id).ok_or(TorrentCallError::NotTorrent)?;
        let spec = d.torrent.clone().ok_or(TorrentCallError::NotTorrent)?;
        let hash = spec.hash.ok_or(TorrentCallError::NotTorrent)?;
        let key = hash.v1.ok_or(TorrentCallError::NotTorrent)?;
        let bytes = self.known_torrent(&hash.key()).ok_or(TorrentCallError::NoMetadata)?;
        let meta = saganak_torrent::meta::read(&bytes, &ReadLimits::default()).map_err(engine_error)?;
        Ok(Parts {
            d,
            spec,
            key,
            bytes,
            meta,
        })
    }

    fn stored_files(&self, id: DownloadId) -> TorrentFiles {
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
        let parts = self.torrent_parts(id)?;
        let mut files = self.stored_files(id);
        files.priorities.resize(parts.meta.files.len(), FilePriority::Normal);
        let before = wanted_files(&parts.meta, &files.priorities);
        for (index, priority) in changes {
            if let Some(p) = files.priorities.get_mut(*index as usize) {
                *p = *priority;
            }
        }
        let wanted = wanted_files(&parts.meta, &files.priorities);
        if let Some(bound) = self.torrent.files_of(id) {
            lock(&bound).priorities.clone_from(&files.priorities);
        }
        let _ = self.db.torrents().put_files(id, &files);
        if wanted == before {
            return Ok(());
        }
        let size = |i: &u32| parts.meta.files.get(*i as usize).map_or(0, |f| f.size);
        let total: u64 = wanted.iter().map(size).sum();
        self.repo.update(id, |d| d.total_bytes = Some(total));
        if wanted.is_empty() {
            self.rest_without_files(id).await;
            return Ok(());
        }
        let finished = matches!(parts.d.status, Status::Completed | Status::Seeding);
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
        let had_none = parts.spec.wait == Some(WaitReason::NoFilesSelected);
        if had_none {
            self.repo.update(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.wait = None;
                }
            });
        }
        self.tell_files(id, parts.key, wanted).await
    }

    async fn tell_files(&self, id: DownloadId, key: HashKey, wanted: BTreeSet<u32>) -> Result<(), TorrentCallError> {
        let Some(engine) = self.torrent.engine().filter(|_| self.torrent.id_of(&key) == Some(id)) else {
            return Ok(());
        };
        match engine.call(|reply| Command::SetFiles { key, wanted, reply }).await {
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
        let settings = self.settings();
        let lan = settings.torrent_lan_peers;
        let proxied = self.torrents_proxied();
        let heard = self.torrent.relay.get().map_or_default(|relay| relay.heard(parts.key));
        // Names are looked up when the torrent starts; here they count as reachable.
        let anywhere = |_: &str| vec![IpAddr::from([1, 1, 1, 1])];
        let mut rows = Vec::new();
        for (tier, urls) in (0u32..).zip(tiers_of(&parts.meta, &parts.spec)) {
            for url in urls {
                let dropped = match plan(&url, lan, proxied, &anywhere) {
                    TrackerPlan::Drop(reason) => Some(reason),
                    TrackerPlan::Relay(_) | TrackerPlan::UdpLiteral(_) => None,
                };
                rows.push(row_of(tier, &url, dropped, heard.get(url.trim())));
            }
        }
        rows
    }

    async fn check_again(self: &Arc<Self>, id: DownloadId) {
        let Some(key) = self.torrent_key(id) else { return };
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
        let session = self.platform.data_dir().join("torrent").join("session");
        let _ = std::fs::remove_file(session.join(format!("{}.bitv", saganak_torrent::bitv::hex(&key))));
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

    /// # Errors
    /// Not a torrent, or its file isn't known yet.
    pub fn torrent_trackers(&self, id: DownloadId) -> Result<Vec<TrackerRow>, TorrentCallError> {
        let parts = self.inner.torrent_parts(id)?;
        Ok(self.inner.tracker_rows(&parts))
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
        let (extra, removed) = edits(&parts.meta.trackers, &tiers);
        parts.spec.extra_trackers.clone_from(&extra);
        parts.spec.removed_trackers.clone_from(&removed);
        inner.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.extra_trackers = extra;
                t.removed_trackers = removed;
            }
        });
        if inner.torrent.id_of(&parts.key) == Some(id) {
            let bytes = inner
                .relayed_bytes(&parts.d, parts.key, &parts.bytes, &parts.meta, &parts.spec)
                .await;
            let change = Change::SetTorrent(Arc::new(bytes));
            inner.change_torrent(id, parts.key, vec![change]).await;
        }
        Ok(())
    }

    /// The connected peers; empty while the torrent doesn't run.
    pub async fn torrent_peers(&self, id: DownloadId) -> Vec<PeerRow> {
        let inner = &self.inner;
        let (Some(key), Some(engine)) = (inner.torrent_key(id), inner.torrent.engine()) else {
            return Vec::new();
        };
        engine
            .call(|reply| Command::Peers(key, reply))
            .await
            .unwrap_or_default()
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

    pub fn banned_peers(&self) -> Vec<IpAddr> {
        machine::banned(&self.inner.db)
    }

    /// Never connects to these addresses again; the engine starts anew to close what is open.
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

    /// Sharing that ended at a limit goes on when the new choice allows more.
    pub fn set_share(&self, ids: &[DownloadId], choice: ShareChoice) {
        let inner = &self.inner;
        for &id in ids {
            let Some(d) = inner.repo.update(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.share = choice;
                }
            }) else {
                continue;
            };
            let at_limit = d
                .torrent
                .as_ref()
                .is_some_and(|t| matches!(t.seed_stop, Some(SeedStop::Limit(_))));
            if at_limit && inner.share_stop(&d, true).is_none() {
                inner.share_agreed(id);
            }
        }
    }

    pub fn set_stop_condition(&self, id: DownloadId, stop: StopCondition) {
        self.inner.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.stop_after = stop;
            }
        });
    }

    /// Bytes per second, 0 for no limit; 0 peers follows the settings.
    pub fn set_torrent_limits(&self, id: DownloadId, down: u64, up: u64, peers: u16) {
        self.inner.repo.update(id, |d| {
            d.speed_limit = down;
            if let Some(t) = d.torrent.as_mut() {
                t.upload_limit = up;
                t.peer_limit = peers;
            }
        });
        self.inner.apply_torrent_limits(id);
    }

    /// With trackers it may carry the user's private key.
    pub fn torrent_magnet(&self, id: DownloadId, with_trackers: bool) -> Option<String> {
        let d = self.inner.repo.get(id)?;
        let spec = d.torrent.as_ref()?;
        let hash = spec.hash?;
        let name = Some(spec.name.as_str()).filter(|n| !n.is_empty());
        if !with_trackers {
            return Some(magnet::bare(&hash, name));
        }
        let trackers = self.inner.torrent_parts(id).map_or_else(
            |_| spec.extra_trackers.concat(),
            |p| tiers_of(&p.meta, &p.spec).concat(),
        );
        Some(magnet::build(&hash, name, &trackers))
    }

    /// The `.torrent` file; with trackers it may carry the user's private key.
    ///
    /// # Errors
    /// Not a torrent, or its file isn't known yet.
    pub fn export_torrent(&self, id: DownloadId, with_trackers: bool) -> Result<Vec<u8>, TorrentCallError> {
        let parts = self.inner.torrent_parts(id)?;
        if !with_trackers {
            return saganak_torrent::meta::export(&parts.bytes, false).map_err(engine_error);
        }
        let own = Rewrite {
            trackers: &tiers_of(&parts.meta, &parts.spec),
            web_seeds: &parts.meta.web_seeds,
        };
        rewrite(&parts.bytes, &own).map_err(engine_error)
    }

    /// Reads every piece again. A paused torrent is paused again afterwards; a finished one fetches what is damaged.
    pub async fn recheck_torrents(&self, ids: &[DownloadId]) {
        for &id in ids {
            self.inner.check_again(id).await;
        }
    }

    /// Asks the trackers for peers now, at most once a minute per torrent.
    pub async fn reannounce(&self, ids: &[DownloadId]) {
        for &id in ids {
            if let (Some(key), Some(engine)) = (self.inner.torrent_key(id), self.inner.torrent.engine()) {
                let _ = engine.call(|reply| Command::Reannounce(key, reply)).await;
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
                let relay = weak.upgrade().and_then(|i| i.torrent.relay.get().cloned());
                if let Some(relay) = relay {
                    relay.refresh_counts(key).await;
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
        assert_eq!(state("udp://a:1", None, None), TrackerState::Udp);
        assert_eq!(
            state("udp://a:1", Some(DropReason::UdpBehindProxy), None),
            TrackerState::Dropped(DropReason::UdpBehindProxy)
        );
    }
}
