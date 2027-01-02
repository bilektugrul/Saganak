//! Which trackers a torrent or a magnet has.

use std::sync::Arc;

use saganak_domain::torrent::magnet::Magnet;
use saganak_domain::torrent::trackers::merge;
use saganak_domain::torrent::{TorrentMeta, TorrentSpec};
use saganak_torrent::meta::{Rewrite, rewrite};

use crate::service::Inner;

/// The torrent's own trackers and those the user added, without the ones they removed.
pub(super) fn tiers_of(meta: &TorrentMeta, spec: &TorrentSpec) -> Vec<Vec<String>> {
    let all: Vec<Vec<String>> = meta.trackers.iter().chain(&spec.extra_trackers).cloned().collect();
    merge(&all, &[], &spec.removed_trackers, spec.private)
}

fn own_tiers(trackers: &[String]) -> Vec<Vec<String>> {
    trackers.iter().map(|t| vec![t.clone()]).collect()
}

impl Inner {
    /// Has the magnet's trackers asked for peers. What is left of it are the trackers and peers that may be asked.
    pub(super) async fn ask_for_magnet(self: &Arc<Self>, mut magnet: Magnet) -> Magnet {
        if !self.settings().torrent_lan_peers {
            magnet.peers.retain(|p| saganak_net::addr::is_public(p.ip()));
        }
        let trackers = match (magnet.hash.v1, self.torrent_announcer().await) {
            (Some(key), Some(announcer)) if !magnet.trackers.is_empty() => {
                announcer.join_lookup(key, &own_tiers(&magnet.trackers));
                announcer.trackers_of(key)
            }
            _ => Vec::new(),
        };
        Magnet { trackers, ..magnet }
    }
}

/// A looked-up torrent file names no trackers, so it is kept with the magnet's.
pub(super) fn with_trackers(bytes: &Arc<Vec<u8>>, trackers: &[String]) -> Arc<Vec<u8>> {
    let own = Rewrite {
        trackers: &own_tiers(trackers),
        web_seeds: &[],
    };
    rewrite(bytes, &own).map_or_else(|_| Arc::clone(bytes), Arc::new)
}
