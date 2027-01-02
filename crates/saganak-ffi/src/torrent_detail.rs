//! A torrent's details and what can be done with it, for Kotlin. Nothing here is polled in one big record: each tab
//! asks for its own, and a subscription keeps only the open tab's figures coming.

use std::sync::{Arc, Mutex, PoisonError};

use saganak_domain::download::{DownloadId, StorageKind, StorageTarget};
use saganak_domain::torrent::{FileDone, FilePriority, LimitAction, SeedStop, ShareChoice, ShareLimits, TorrentSpec};
use saganak_net::countries::Country;
use saganak_service::torrent::{
    DetailTab, TorrentCallError, TorrentGeneral, TorrentSubscription, TrackerRow, TrackerState,
};
use saganak_torrent::details::{PeerRow, PieceMap};

use crate::Core;

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentFileRow {
    pub index: u32,
    pub path: String,
    pub size: u64,
    /// A `FilePriority` name.
    pub priority: String,
    pub done: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTracker {
    pub tier: u32,
    pub url: String,
    /// `NOT_CONTACTED`, `WORKING`, `FAILED` or `DROPPED`.
    pub state: String,
    /// The failure or the tracker's own warning.
    pub detail: Option<String>,
    /// -1 when the tracker didn't say.
    pub seeds: i64,
    pub leechers: i64,
    /// Epoch ms; 0 before the first answer.
    pub heard_at: i64,
}

impl From<TrackerRow> for FfiTracker {
    fn from(t: TrackerRow) -> Self {
        let (state, detail) = match t.state {
            TrackerState::NotContacted => ("NOT_CONTACTED", None),
            TrackerState::Working => ("WORKING", t.warning),
            TrackerState::Failed(why) => ("FAILED", Some(why)),
            TrackerState::Dropped(_) => ("DROPPED", None),
        };
        Self {
            tier: t.tier,
            url: t.url,
            state: state.to_owned(),
            detail,
            seeds: t.seeds.map_or(-1, i64::from),
            leechers: t.leechers.map_or(-1, i64::from),
            heard_at: t.heard_at.unwrap_or(0),
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiPeer {
    pub addr: String,
    pub client: Option<String>,
    pub incoming: bool,
    pub down_bps: u64,
    pub up_bps: u64,
    pub downloaded: u64,
    pub uploaded: u64,
    pub pieces: u32,
    /// Its two letters, such as "TR".
    pub country: Option<String>,
    pub country_name: Option<String>,
    /// `TCP` or `µTP`.
    pub kind: Option<String>,
    pub encrypted: bool,
}

impl From<PeerRow> for FfiPeer {
    fn from(p: PeerRow) -> Self {
        let texts = saganak_i18n::texts();
        let code = p.country.map(Country::code);
        let country = code.and_then(|c| texts.country(c));
        Self {
            addr: p.addr,
            client: p.client,
            incoming: p.incoming,
            down_bps: p.down_bps,
            up_bps: p.up_bps,
            downloaded: p.downloaded,
            uploaded: p.uploaded,
            pieces: p.pieces,
            country: code.map(str::to_owned),
            country_name: country.map(|(_, name)| name.to_owned()),
            kind: p.kind,
            encrypted: p.encrypted,
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiPieces {
    /// One bit each from the highest down.
    pub have: Vec<u8>,
    pub total: u32,
    /// The pieces on their way, in order.
    pub arriving: Vec<u32>,
    /// How many copies the peers have together, in hundredths; only from `torrent_pieces` and while it downloads.
    pub availability: Option<u32>,
}

impl From<PieceMap> for FfiPieces {
    fn from(map: PieceMap) -> Self {
        Self {
            have: map.have.to_vec(),
            total: map.total,
            arriving: map.arriving.to_vec(),
            availability: None,
        }
    }
}

/// What a torrent's status page shows beside its sharing; -1 for what isn't known.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentGeneral {
    /// Since what `torrent_session_from` names.
    pub session_down: u64,
    pub session_up: u64,
    pub wasted: u64,
    /// -1 while it isn't running.
    pub connections: i64,
    pub seeds: i64,
    pub others: i64,
    pub peer_limit: u32,
    /// -1 when no tracker told.
    pub swarm_seeds: i64,
    pub swarm_leechers: i64,
    pub next_announce_ms: i64,
    /// Epoch ms; 0 for never.
    pub complete_at: i64,
    /// Only while it runs.
    pub pieces: Option<FfiPieces>,
}

impl From<TorrentGeneral> for FfiTorrentGeneral {
    fn from(g: TorrentGeneral) -> Self {
        let shown = |v: Option<u32>| v.map_or(-1, i64::from);
        Self {
            session_down: g.session.down,
            session_up: g.session.up,
            wasted: g.session.wasted,
            connections: shown(g.peers.map(|p| p.connected + p.connecting)),
            seeds: shown(g.peers.map(|p| p.seeders)),
            others: shown(g.peers.map(|p| p.connected.saturating_sub(p.seeders))),
            peer_limit: g.peer_limit,
            swarm_seeds: shown(g.swarm_seeds),
            swarm_leechers: shown(g.swarm_leechers),
            next_announce_ms: g
                .next_announce_ms
                .map_or(-1, |ms| i64::try_from(ms).unwrap_or(i64::MAX)),
            complete_at: g.sharing.complete_at.unwrap_or(0),
            pieces: g.pieces.map(Into::into),
        }
    }
}

/// Who made the torrent file, and when.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentOrigin {
    pub created_by: Option<String>,
    /// Epoch ms; 0 when it doesn't say.
    pub created_at: i64,
}

/// Limits as Kotlin sees them; -1 for one that isn't set.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiShareLimits {
    pub ratio_percent: i64,
    pub seeding_minutes: i64,
    pub inactive_minutes: i64,
    pub other_seeds: i64,
    /// A `LimitAction` name.
    pub action: String,
    pub match_all: bool,
}

impl From<&ShareLimits> for FfiShareLimits {
    fn from(l: &ShareLimits) -> Self {
        let shown = |v: Option<u32>| v.map_or(-1, i64::from);
        Self {
            ratio_percent: shown(l.ratio_percent),
            seeding_minutes: shown(l.seeding_minutes),
            inactive_minutes: shown(l.inactive_minutes),
            other_seeds: shown(l.other_seeds),
            action: l.action.as_str().to_owned(),
            match_all: l.match_all,
        }
    }
}

impl From<&FfiShareLimits> for ShareLimits {
    fn from(l: &FfiShareLimits) -> Self {
        let kept = |v: i64| u32::try_from(v).ok();
        Self {
            ratio_percent: kept(l.ratio_percent),
            seeding_minutes: kept(l.seeding_minutes),
            inactive_minutes: kept(l.inactive_minutes),
            other_seeds: kept(l.other_seeds),
            action: l.action.parse().unwrap_or(LimitAction::StopSeeding),
            match_all: l.match_all,
        }
    }
}

/// How a torrent is shared, and its own limits.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiSharing {
    pub uploaded: u64,
    pub ratio_percent: u32,
    pub seeding_ms: u64,
    /// Until a limit ends it; -1 when none will.
    pub time_left_ms: i64,
    /// Why a finished one isn't shared, as in `SeedStop`: `USER`, `RATIO`, `METERED`…
    pub stopped: Option<String>,
    /// `GLOBAL`, `UNLIMITED` or `OWN`.
    pub choice: String,
    pub limits: FfiShareLimits,
    pub upload_limit: u64,
    /// 0 follows the settings.
    pub peer_limit: u32,
    pub force_start: bool,
}

fn stop_name(stop: SeedStop) -> &'static str {
    use saganak_domain::torrent::LimitHit;
    match stop {
        SeedStop::AwaitingConsent => "AWAITING_CONSENT",
        SeedStop::Declined => "DECLINED",
        SeedStop::User => "USER",
        SeedStop::PauseAll => "PAUSE_ALL",
        SeedStop::Limit(LimitHit::Ratio) => "RATIO",
        SeedStop::Limit(LimitHit::SeedingTime) => "SEEDING_TIME",
        SeedStop::Limit(LimitHit::Inactive) => "INACTIVE",
        SeedStop::Limit(LimitHit::OtherSeeds) => "OTHER_SEEDS",
        SeedStop::Metered => "METERED",
        SeedStop::Background => "BACKGROUND",
        SeedStop::Waiting => "WAITING",
        SeedStop::FilesChanged => "FILES_CHANGED",
        SeedStop::OtherAppOpen => "OTHER_APP_OPEN",
    }
}

pub fn choice_of(choice: &str, limits: &FfiShareLimits) -> ShareChoice {
    match choice {
        "UNLIMITED" => ShareChoice::Unlimited,
        "OWN" => ShareChoice::Own(limits.into()),
        _ => ShareChoice::Global,
    }
}

pub fn choice_shown(spec: &TorrentSpec, global: &ShareLimits) -> (String, FfiShareLimits) {
    match &spec.share {
        ShareChoice::Global => ("GLOBAL".to_owned(), global.into()),
        ShareChoice::Unlimited => ("UNLIMITED".to_owned(), global.into()),
        ShareChoice::Own(l) => ("OWN".to_owned(), l.into()),
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiAddPeers {
    pub added: u32,
    pub bad: Vec<String>,
    pub refused: Vec<String>,
}

#[derive(uniffi::Error, thiserror::Error, Debug)]
pub enum FfiTorrentCallError {
    #[error("{detail}")]
    Failed {
        /// `NOT_TORRENT`, `NO_METADATA`, `BAD_TRACKERS`, `BUSY`, `BAD_NAME`, `NO_FOLDER`, `TAKEN`, `NO_SPACE`, `BORROWED`,
        /// `DISK` or `ENGINE`.
        kind: String,
        detail: String,
    },
}

impl From<TorrentCallError> for FfiTorrentCallError {
    fn from(e: TorrentCallError) -> Self {
        let kind = match &e {
            TorrentCallError::NotTorrent => "NOT_TORRENT",
            TorrentCallError::NoMetadata => "NO_METADATA",
            TorrentCallError::BadTrackers(_) => "BAD_TRACKERS",
            TorrentCallError::Busy => "BUSY",
            TorrentCallError::BadName => "BAD_NAME",
            TorrentCallError::NoFolder => "NO_FOLDER",
            TorrentCallError::Taken(_) => "TAKEN",
            TorrentCallError::Disk(_) => "DISK",
            TorrentCallError::NoSpace { .. } => "NO_SPACE",
            TorrentCallError::Borrowed => "BORROWED",
            TorrentCallError::Engine(_) => "ENGINE",
        };
        Self::Failed {
            kind: kind.to_owned(),
            detail: e.to_string(),
        }
    }
}

/// Keeps one tab's figures coming; ends with `end` or when dropped.
#[derive(uniffi::Object)]
pub struct FfiSubscription(Mutex<Option<TorrentSubscription>>);

#[uniffi::export]
impl FfiSubscription {
    pub fn end(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
    }
}

fn ids(list: &[i64]) -> Vec<DownloadId> {
    list.iter().copied().map(DownloadId).collect()
}

#[uniffi::export]
impl Core {
    /// # Errors
    /// Not a torrent, or its file list isn't known yet.
    pub fn torrent_files(&self, id: i64) -> Result<Vec<FfiTorrentFileRow>, FfiTorrentCallError> {
        let rows = self.service.torrent_files(DownloadId(id))?;
        Ok(rows
            .into_iter()
            .map(|r| FfiTorrentFileRow {
                index: r.index,
                path: r.path,
                size: r.size,
                priority: r.priority.as_str().to_owned(),
                done: r.done != FileDone::NotDone,
            })
            .collect())
    }

    /// Bytes present per file, by index; empty while it doesn't run.
    pub fn torrent_file_progress(&self, id: i64) -> Vec<u64> {
        self.service
            .torrent_file_progress(DownloadId(id))
            .map_or_default(|have| have.to_vec())
    }

    /// Blocks, so call it off the main thread.
    /// # Errors
    /// Not a torrent, its file list isn't known yet, or the engine refused.
    pub fn set_torrent_priorities(
        &self,
        id: i64,
        indexes: Vec<u32>,
        priority: String,
    ) -> Result<(), FfiTorrentCallError> {
        let priority = priority.parse().unwrap_or(FilePriority::Normal);
        let changes: Vec<_> = indexes.into_iter().map(|i| (i, priority)).collect();
        self.rt
            .block_on(self.service.set_file_priorities(DownloadId(id), &changes))
            .map_err(Into::into)
    }

    /// Renames a file or folder, `path` being where the file list shows it; without one the torrent itself. Blocks.
    ///
    /// # Errors
    /// The name can't be used or is taken, the files are busy, or the disk refused.
    pub fn rename_in_torrent(&self, id: i64, path: Option<String>, name: String) -> Result<(), FfiTorrentCallError> {
        let renamed = self.service.rename_in_torrent(DownloadId(id), path.as_deref(), &name);
        Ok(self.rt.block_on(renamed)?)
    }

    /// Starts moving a torrent's files to another folder; blocks until that began.
    ///
    /// # Errors
    /// Something is in the way there, there is no room, or the files are busy.
    pub fn move_torrent(&self, id: i64, kind: String, dir: Option<String>) -> Result<(), FfiTorrentCallError> {
        let to = StorageTarget {
            kind: kind.parse().unwrap_or(StorageKind::Default),
            dir_ref: dir,
            ..StorageTarget::default()
        };
        Ok(self.rt.block_on(self.service.move_torrent(DownloadId(id), &to))?)
    }

    pub fn torrent_trackers(&self, id: i64) -> Vec<FfiTracker> {
        self.service
            .torrent_trackers(DownloadId(id))
            .map_or_default(|rows| rows.into_iter().map(Into::into).collect())
    }

    /// One per line, a blank line between tiers.
    pub fn tracker_text(&self, id: i64) -> String {
        self.service.tracker_text(DownloadId(id)).unwrap_or_default()
    }

    /// Blocks, so call it off the main thread.
    /// # Errors
    /// A line isn't a tracker address; nothing changed then.
    pub fn set_trackers(&self, id: i64, text: String) -> Result<(), FfiTorrentCallError> {
        self.rt
            .block_on(self.service.set_trackers(DownloadId(id), &text))
            .map_err(Into::into)
    }

    /// Blocks, so call it off the main thread.
    pub fn torrent_peers(&self, id: i64) -> Vec<FfiPeer> {
        let peers = self.rt.block_on(self.service.torrent_peers(DownloadId(id)));
        peers.into_iter().map(Into::into).collect()
    }

    /// Blocks, so call it off the main thread.
    /// # Errors
    /// Not a torrent.
    pub fn add_torrent_peers(&self, id: i64, peers: Vec<String>) -> Result<FfiAddPeers, FfiTorrentCallError> {
        let r = self.rt.block_on(self.service.add_peers(DownloadId(id), &peers))?;
        Ok(FfiAddPeers {
            added: u32::try_from(r.added).unwrap_or(u32::MAX),
            bad: r.bad,
            refused: r.refused,
        })
    }

    /// Never connects to these addresses again.
    pub fn ban_torrent_peers(&self, addrs: Vec<String>) {
        let ips: Vec<std::net::IpAddr> = addrs
            .iter()
            .filter_map(|a| {
                a.parse::<std::net::SocketAddr>()
                    .map(|s| s.ip())
                    .or_else(|_| a.parse())
                    .ok()
            })
            .collect();
        let _in_runtime = self.rt.enter();
        self.service.ban_peers(&ips);
    }

    pub fn banned_torrent_peers(&self) -> Vec<String> {
        self.service.banned_peers().iter().map(ToString::to_string).collect()
    }

    pub fn unban_torrent_peers(&self, ips: Vec<String>) {
        let ips: Vec<std::net::IpAddr> = ips.iter().filter_map(|a| a.parse().ok()).collect();
        let _in_runtime = self.rt.enter();
        self.service.unban_peers(&ips);
    }

    /// Blocks, so call it off the main thread.
    pub fn torrent_pieces(&self, id: i64) -> Option<FfiPieces> {
        let id = DownloadId(id);
        self.rt.block_on(async {
            let map = self.service.torrent_pieces(id).await?;
            Some(FfiPieces {
                availability: self.service.torrent_availability(id).await,
                ..map.into()
            })
        })
    }

    /// Blocks, so call it off the main thread.
    pub fn torrent_general(&self, id: i64) -> Option<FfiTorrentGeneral> {
        let general = self.rt.block_on(self.service.torrent_general(DownloadId(id)))?;
        Some(general.into())
    }

    /// Reads the torrent file, so call it once and off the main thread; `None` until the file is there.
    pub fn torrent_origin(&self, id: i64) -> Option<FfiTorrentOrigin> {
        let origin = self.service.torrent_origin(DownloadId(id))?;
        Some(FfiTorrentOrigin {
            created_by: origin.created_by,
            created_at: origin.created_at.unwrap_or(0),
        })
    }

    pub fn torrent_sharing(&self, id: i64) -> Option<FfiSharing> {
        let id = DownloadId(id);
        let state = self.service.torrent_sharing(id)?;
        let d = self.service.download(id)?;
        let spec = d.torrent.as_ref()?;
        let (choice, limits) = choice_shown(spec, &self.service.settings().torrent_share_limits);
        Some(FfiSharing {
            uploaded: state.uploaded,
            ratio_percent: state.ratio_percent,
            seeding_ms: state.seeding_ms,
            time_left_ms: state.time_left_ms.map_or(-1, |t| i64::try_from(t).unwrap_or(i64::MAX)),
            stopped: state.stopped.map(|s| stop_name(s).to_owned()),
            choice,
            limits,
            upload_limit: spec.upload_limit,
            peer_limit: u32::from(spec.peer_limit),
            force_start: spec.force_start,
        })
    }

    /// `choice` is `GLOBAL`, `UNLIMITED` or `OWN`, which uses `limits`.
    pub fn set_torrent_share(&self, list: Vec<i64>, choice: String, limits: FfiShareLimits) {
        let _in_runtime = self.rt.enter();
        self.service.set_share(&ids(&list), choice_of(&choice, &limits));
    }

    /// Bytes per second, 0 for no limit; 0 peers follows the settings.
    pub fn set_torrent_limits(&self, id: i64, down: u64, up: u64, peers: u32) {
        let _in_runtime = self.rt.enter();
        let peers = u16::try_from(peers).unwrap_or(u16::MAX);
        self.service.set_torrent_limits(DownloadId(id), down, up, peers);
    }

    /// Past every limit until paused.
    pub fn force_torrents(&self, list: Vec<i64>) {
        let _in_runtime = self.rt.enter();
        self.service.force_torrents(&ids(&list));
    }

    /// Starts torrents that wait because of files already in their place, using those files.
    pub fn use_existing_files(&self, list: Vec<i64>) {
        let _in_runtime = self.rt.enter();
        self.service.use_existing_files(&ids(&list));
    }

    /// Notes that the app these torrents were imported from has let go of their files, which can't be seen here.
    pub fn release_imported(&self, list: Vec<i64>) {
        let _in_runtime = self.rt.enter();
        self.service.release_imported(&ids(&list));
    }

    /// Moves waiting downloads: `to` is `TOP`, `UP`, `DOWN` or `BOTTOM`.
    pub fn move_in_queue(&self, list: Vec<i64>, to: String) {
        use saganak_service::Move;
        let to = match to.as_str() {
            "TOP" => Move::Top,
            "UP" => Move::Up,
            "DOWN" => Move::Down,
            _ => Move::Bottom,
        };
        let _in_runtime = self.rt.enter();
        self.service.move_in_queue(&ids(&list), to);
    }

    pub fn recheck_torrents(&self, list: Vec<i64>) {
        let service = self.service.clone();
        self.rt
            .spawn(async move { service.recheck_torrents(&ids(&list)).await });
    }

    /// From the start on, or in any order.
    pub fn set_torrents_in_order(&self, list: Vec<i64>, on: bool) {
        let service = self.service.clone();
        self.rt
            .spawn(async move { service.set_in_order(&ids(&list), on).await });
    }

    pub fn reannounce_torrents(&self, list: Vec<i64>) {
        let service = self.service.clone();
        self.rt.spawn(async move { service.reannounce(&ids(&list)).await });
    }

    /// With trackers it may carry the user's private key.
    pub fn torrent_magnet(&self, id: i64, with_trackers: bool) -> Option<String> {
        self.service.torrent_magnet(DownloadId(id), with_trackers)
    }

    /// `tab` is `FILES`, `TRACKERS` or `PIECES`.
    pub fn subscribe_torrent(&self, id: i64, tab: String) -> Arc<FfiSubscription> {
        let tab = match tab.as_str() {
            "FILES" => DetailTab::Files,
            "TRACKERS" => DetailTab::Trackers,
            _ => DetailTab::Pieces,
        };
        let _in_runtime = self.rt.enter();
        Arc::new(FfiSubscription(Mutex::new(
            self.service.subscribe_torrent(DownloadId(id), tab),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_and_the_share_choice_survive_the_trip() {
        let own = ShareLimits {
            ratio_percent: Some(150),
            inactive_minutes: Some(30),
            match_all: true,
            ..ShareLimits::default()
        };
        let spec = TorrentSpec {
            share: ShareChoice::Own(own),
            ..TorrentSpec::default()
        };
        let (choice, shown) = choice_shown(&spec, &ShareLimits::default());
        assert_eq!(
            (choice.as_str(), shown.ratio_percent, shown.seeding_minutes),
            ("OWN", 150, -1)
        );
        assert_eq!(choice_of(&choice, &shown), spec.share);
        assert_eq!(choice_of("GLOBAL", &shown), ShareChoice::Global);
        assert_eq!(choice_of("UNLIMITED", &shown), ShareChoice::Unlimited);
    }

    #[test]
    fn a_failed_tracker_says_why() {
        let row = TrackerRow {
            tier: 1,
            url: "https://t.example/announce".into(),
            state: TrackerState::Failed("not registered".into()),
            warning: None,
            seeds: Some(4),
            leechers: None,
            downloaded: None,
            heard_at: None,
        };
        let t = FfiTracker::from(row);
        assert_eq!(
            (t.state.as_str(), t.detail.as_deref()),
            ("FAILED", Some("not registered"))
        );
        assert_eq!((t.seeds, t.leechers, t.heard_at), (4, -1, 0));
    }
}
