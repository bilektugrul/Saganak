//! How a torrent is shared, its own limits, and handing it to others.

use saganak_domain::download::{DownloadId, Status};
use saganak_domain::torrent::share::{ratio_percent, seed_eta_ms};
use saganak_domain::torrent::{SeedStop, ShareChoice, StopCondition, magnet};
use saganak_torrent::meta::{Rewrite, rewrite};

use super::api::{TorrentCallError, engine_error};
use super::trackers::tiers_of;
use crate::service::DownloadService;

/// How much a torrent gave back so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SharingState {
    pub uploaded: u64,
    pub ratio_percent: u32,
    pub seeding_ms: u64,
    /// Until a limit ends it, at the speed it has now.
    pub time_left_ms: Option<u64>,
    /// Why a finished one isn't shared.
    pub stopped: Option<SeedStop>,
    /// When a peer with every piece was last connected; Unix milliseconds.
    pub complete_at: Option<i64>,
}

impl DownloadService {
    pub fn torrent_sharing(&self, id: DownloadId) -> Option<SharingState> {
        let inner = &self.inner;
        let d = inner.repo.get(id)?;
        let spec = d.torrent.as_ref()?;
        let counters = inner.seed_counters_of(id);
        let facts = inner.share_facts(&d, spec, &counters);
        let limits = match spec.share {
            ShareChoice::Global => Some(inner.settings().torrent_share_limits),
            ShareChoice::Unlimited => None,
            ShareChoice::Own(limits) => Some(limits),
        };
        let up = inner.torrent.live.borrow().get(&id).map_or(0, |l| l.up);
        Some(SharingState {
            uploaded: facts.uploaded,
            ratio_percent: ratio_percent(facts.uploaded, facts.downloaded, facts.size),
            seeding_ms: facts.seeding_ms,
            time_left_ms: limits
                .filter(|_| d.status == Status::Seeding && !spec.force_start)
                .and_then(|l| seed_eta_ms(&facts, &l, up)),
            stopped: spec.seed_stop.filter(|_| d.status == Status::Completed),
            complete_at: Some(counters.complete_at).filter(|at| *at > 0),
        })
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
}
