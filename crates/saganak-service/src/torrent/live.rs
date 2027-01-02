//! A torrent's live figures for the list and details, built from engine snapshots.

use std::sync::Arc;

use saganak_domain::torrent::share::ratio_percent;
use saganak_domain::torrent::{SeedCounters, WaitReason};
use saganak_torrent::snapshot::{EngineTorrentState, TorrentSnapshot};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TorrentLive {
    pub down: u64,
    pub up: u64,
    pub uploaded: u64,
    pub ratio_percent: u32,
    pub peers: u32,
    pub seeds: u32,
    pub buckets: Option<Arc<[u8]>>,
    pub stalled: bool,
    pub waiting: Option<WaitReason>,
    /// How far checking or moving the files is, in thousandths.
    pub checking: Option<u16>,
    pub pause_after_check: bool,
    pub seed_eta: Option<u64>,
}

pub fn from_snapshot(snap: &TorrentSnapshot, counters: &SeedCounters) -> TorrentLive {
    let uploaded = counters.uploaded + snap.uploaded_session;
    let checking = (snap.state == EngineTorrentState::Initializing && snap.total > 0)
        .then(|| u16::try_from(snap.checked.min(snap.total) * 1000 / snap.total).unwrap_or(1000));
    TorrentLive {
        down: snap.down_bps,
        up: snap.up_bps,
        uploaded,
        ratio_percent: ratio_percent(uploaded, snap.have, snap.selected),
        peers: snap.peers.connected,
        seeds: snap.peers.seeders,
        buckets: snap.buckets.clone(),
        stalled: snap.state == EngineTorrentState::Live && !snap.finished && snap.down_bps == 0,
        waiting: None,
        checking,
        pause_after_check: false,
        seed_eta: None,
    }
}

#[cfg(test)]
mod tests {
    use saganak_torrent::snapshot::PeerCounts;

    use super::*;

    fn snap() -> TorrentSnapshot {
        TorrentSnapshot {
            state: EngineTorrentState::Live,
            have: 1000,
            done: 1000,
            arriving: 0,
            total: 2000,
            selected: 2000,
            down_bps: 50,
            up_bps: 5,
            uploaded_session: 500,
            downloaded_session: 1000,
            fetched_session: 1000,
            unfinished: 0,
            peers: PeerCounts {
                connected: 3,
                connecting: 0,
                seeders: 1,
                seen: 9,
            },
            finished: false,
            open_done: false,
            checked: 0,
            pieces_done: 4,
            buckets: None,
            file_progress: None,
        }
    }

    #[test]
    fn figures_come_from_the_snapshot() {
        let live = from_snapshot(
            &snap(),
            &SeedCounters {
                uploaded: 500,
                ..SeedCounters::default()
            },
        );
        assert_eq!(live.uploaded, 1000);
        assert_eq!(live.ratio_percent, 50);
        assert_eq!((live.peers, live.seeds), (3, 1));
        assert!(!live.stalled);
        let checking = TorrentSnapshot {
            state: EngineTorrentState::Initializing,
            checked: 500,
            ..snap()
        };
        assert_eq!(from_snapshot(&checking, &SeedCounters::default()).checking, Some(250));
    }
}
