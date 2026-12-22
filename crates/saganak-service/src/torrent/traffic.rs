//! Torrent traffic counted in the statistics under one name.

use std::collections::HashMap;

use saganak_torrent::snapshot::Snapshots;
use saganak_torrent::status::HashKey;

pub const DOMAIN_URL: &str = "magnet:?";

/// What one torrent moved since the last snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
    pub key: HashKey,
    pub down: u64,
    pub up: u64,
    pub speed: u64,
}

/// `last` keeps each torrent's session totals, downloaded and uploaded; a smaller number means it was added anew.
pub fn deltas(last: &mut HashMap<HashKey, (u64, u64)>, snaps: &Snapshots) -> Vec<Moved> {
    let since = |now: u64, before: u64| now.checked_sub(before).unwrap_or(now);
    let mut out = Vec::new();
    for (key, snap) in snaps {
        let totals = (snap.downloaded_session, snap.uploaded_session);
        let before = last.insert(*key, totals).unwrap_or_default();
        let moved = Moved {
            key: *key,
            down: since(totals.0, before.0),
            up: since(totals.1, before.1),
            speed: snap.down_bps,
        };
        if moved.down > 0 || moved.up > 0 || moved.speed > 0 {
            out.push(moved);
        }
    }
    last.retain(|key, _| snaps.contains_key(key));
    out
}
