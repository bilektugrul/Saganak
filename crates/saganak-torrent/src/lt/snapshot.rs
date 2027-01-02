//! What the app sees of a torrent.

use std::time::Duration;

use super::convert::{by_file, count, small};
use super::known::{Known, Stage, Turn};
use crate::snapshot::{Detail, EngineTorrentState, PeerCounts, TorrentSnapshot};

/// What no torrent looks complete without.
const BLOCK: u64 = 16 * 1024;
/// How long the list keeps showing a torrent as before while it comes back.
const SETTLES: Duration = Duration::from_secs(3);
/// libtorrent's `torrent_status::checking_files`.
pub(super) const CHECKING_FILES: u8 = 1;

fn state(known: &Known) -> EngineTorrentState {
    if let Some(trouble) = &known.trouble {
        EngineTorrentState::Error(trouble.clone())
    } else if !known.state.error.is_empty() {
        EngineTorrentState::Error(known.state.error.clone())
    } else if known.turn != Turn::None {
        EngineTorrentState::Initializing
    } else if known.stage == Stage::Paused {
        EngineTorrentState::Paused
    } else if known.checked {
        EngineTorrentState::Live
    } else {
        EngineTorrentState::Initializing
    }
}

/// A short check after coming back isn't shown.
fn settles(known: &Known, now: &EngineTorrentState, before: &TorrentSnapshot) -> bool {
    *now == EngineTorrentState::Initializing
        && !known.reads_all
        && known.added_at.elapsed() < SETTLES
        && matches!(before.state, EngineTorrentState::Live | EngineTorrentState::Paused)
}

pub(super) fn of(known: &mut Known, before: Option<&TorrentSnapshot>) -> TorrentSnapshot {
    let state = state(known);
    if let Some(before) = before.filter(|b| settles(known, &state, b)) {
        return before.clone();
    }
    let (fetched, downloaded) = known.counts.look(&known.state);
    let now = &known.state;
    let wanted: u64 = known
        .shape
        .sizes
        .iter()
        .zip(&known.levels)
        .filter(|(_, l)| **l > 0)
        .map(|(s, _)| s)
        .sum();
    let selected = if now.wanted > 0 { count(now.wanted) } else { wanted };
    let have = count(now.wanted_done).min(selected);
    let unfinished: u64 = known.parts.iter().map(|p| u64::from(p.bytes)).sum();
    let connecting = small(now.connections - now.peers);
    TorrentSnapshot {
        have,
        done: count(now.done),
        arriving: unfinished.min((selected - have).saturating_sub(BLOCK)),
        total: known.shape.total,
        selected,
        down_bps: count(now.down_rate.into()),
        up_bps: count(now.up_rate.into()),
        uploaded_session: count(now.uploaded),
        downloaded_session: downloaded,
        fetched_session: fetched,
        unfinished,
        peers: PeerCounts {
            connected: small(now.peers),
            connecting,
            seeders: small(now.seeds),
            seen: small(now.known),
        },
        finished: known.checked && now.finished && known.reconciled == Some(now.pieces),
        open_done: false,
        checked: if state == EngineTorrentState::Initializing && now.state == CHECKING_FILES {
            u64::try_from(u128::from(known.shape.total) * u128::from(small(now.progress_ppm)) / 1_000_000).unwrap_or(0)
        } else {
            0
        },
        pieces_done: count(now.pieces.into()),
        buckets: (known.detail == Detail::Pieces)
            .then(|| known.buckets.as_ref().map(|(_, b)| b.clone()))
            .flatten(),
        file_progress: (known.detail == Detail::Files && !known.files.is_empty()).then(|| files(known).into()),
        state,
    }
}

/// What is arriving counts for the files it belongs to, but none looks complete before it is.
fn files(known: &Known) -> Vec<u64> {
    let mut files = known.files.to_vec();
    let coming = by_file(&known.shape, &known.parts);
    for (i, have) in files.iter_mut().enumerate() {
        let (size, more) = (known.shape.sizes[i], coming[i]);
        if *have < size && known.levels.get(i).is_some_and(|l| *l > 0) {
            *have = (*have + more).min(size - 1);
        }
    }
    files
}
