//! Everything the General tab of a torrent's details shows, gathered in one look.

use saganak_domain::download::{DownloadId, Status};
use saganak_engine::now_ms;
use saganak_torrent::announce::Heard;
use saganak_torrent::details::PieceMap;
use saganak_torrent::snapshot::{EngineTorrentState, PeerCounts};
use saganak_torrent::status::HashKey;

use super::session::SessionTotals;
use super::share_api::SharingState;
use crate::service::{DownloadService, Inner};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorrentGeneral {
    pub sharing: SharingState,
    pub session: SessionTotals,
    /// `None` while it isn't running.
    pub peers: Option<PeerCounts>,
    pub peer_limit: u32,
    /// The most any of its trackers told.
    pub swarm_seeds: Option<u32>,
    pub swarm_leechers: Option<u32>,
    /// Until the first tracker is asked again, as far as that is known.
    pub next_announce_ms: Option<u64>,
    pub pieces: Option<PieceMap>,
}

/// Who made the torrent file, and when.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TorrentOriginFacts {
    pub created_by: Option<String>,
    /// Unix milliseconds.
    pub created_at: Option<i64>,
}

fn swarm(heard: &[Heard]) -> (Option<u32>, Option<u32>) {
    let seeds = heard.iter().filter_map(|h| h.seeds).max();
    let leechers = heard.iter().filter_map(|h| h.leechers).max();
    (seeds, leechers)
}

fn next_announce(heard: &[Heard], now: i64) -> Option<u64> {
    let next = heard.iter().filter_map(|h| h.next_ms).filter(|at| *at > now).min()?;
    u64::try_from(next - now).ok()
}

impl Inner {
    fn connected_peers(&self, key: HashKey, status: Status) -> Option<PeerCounts> {
        if !matches!(status, Status::Downloading | Status::Seeding) {
            return None;
        }
        let snapshots = self.torrent.engine()?.snapshots();
        let snapshots = snapshots.borrow();
        let snap = snapshots.get(&key)?;
        (snap.state == EngineTorrentState::Live).then_some(snap.peers)
    }
}

impl DownloadService {
    pub async fn torrent_general(&self, id: DownloadId) -> Option<TorrentGeneral> {
        let inner = &self.inner;
        let sharing = self.torrent_sharing(id)?;
        let d = inner.repo.get(id)?;
        let own_limit = d.torrent.as_ref()?.peer_limit;
        let settings = inner.settings();
        let key = inner.torrent_key(id);
        let peers = key.and_then(|key| inner.connected_peers(key, d.status));
        let heard: Vec<Heard> = key
            .and_then(|key| Some(inner.torrent.announcer.get()?.heard(key)))
            .map_or_default(|heard| heard.into_values().collect());
        let (swarm_seeds, swarm_leechers) = swarm(&heard);
        Some(TorrentGeneral {
            sharing,
            session: self.torrent_session(id),
            peers,
            peer_limit: u32::from(if own_limit > 0 {
                own_limit
            } else {
                settings.torrent_max_peers_per_torrent
            }),
            swarm_seeds,
            swarm_leechers,
            next_announce_ms: peers.and_then(|_| next_announce(&heard, now_ms())),
            pieces: self.torrent_pieces(id).await,
        })
    }

    pub fn torrent_session(&self, id: DownloadId) -> SessionTotals {
        let from = self.inner.settings().torrent_session_from;
        self.inner.torrent.session_totals(id, from)
    }

    /// Reads the torrent file, so it is asked for once.
    pub fn torrent_origin(&self, id: DownloadId) -> Option<TorrentOriginFacts> {
        let meta = self.inner.torrent_parts(id).ok()?.meta;
        Some(TorrentOriginFacts {
            created_by: meta.created_by.filter(|by| !by.trim().is_empty()),
            created_at: meta
                .creation_date
                .filter(|at| *at > 0)
                .and_then(|at| at.checked_mul(1000)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trackers_are_gathered_into_one_answer() {
        let heard = |seeds, leechers, next_ms| Heard {
            seeds,
            leechers,
            next_ms,
            ..Heard::default()
        };
        let all = [
            heard(Some(5), None, Some(900)),
            heard(Some(12), None, Some(3_000)),
            heard(None, None, Some(1_500)),
        ];
        assert_eq!(swarm(&all), (Some(12), None));
        assert_eq!(next_announce(&all, 1_000), Some(500), "the first still to come");
        assert_eq!(next_announce(&all, 3_000), None);
        assert_eq!(swarm(&[]), (None, None));
    }
}
