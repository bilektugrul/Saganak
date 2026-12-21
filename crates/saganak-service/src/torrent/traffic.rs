//! Torrent traffic counted in the statistics under one name.

use std::collections::HashMap;

use saganak_torrent::snapshot::Snapshots;
use saganak_torrent::status::HashKey;

pub const DOMAIN_URL: &str = "magnet:?";

/// Bytes downloaded since the last snapshot, per torrent; a smaller number means the engine restarted.
pub fn deltas(last: &mut HashMap<HashKey, u64>, snaps: &Snapshots) -> Vec<(HashKey, u64, u64)> {
    let mut out = Vec::new();
    for (key, snap) in snaps {
        let before = last.insert(*key, snap.downloaded_session).unwrap_or(0);
        let delta = snap
            .downloaded_session
            .checked_sub(before)
            .unwrap_or(snap.downloaded_session);
        if delta > 0 || snap.down_bps > 0 {
            out.push((*key, delta, snap.down_bps));
        }
    }
    last.retain(|key, _| snaps.contains_key(key));
    out
}
