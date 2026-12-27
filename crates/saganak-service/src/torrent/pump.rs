//! Torrents start from their own queue, with their own limit beside the one for other downloads.

use std::sync::Arc;

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::queue::{TorrentCounts, may_start_download};

use super::queue::caps;
use crate::queue_order::start_order;
use crate::service::Inner;

/// Slow torrents don't count toward the limits, so this keeps a queue of dead ones from starting altogether.
const MOST_AT_ONCE: usize = 60;

fn forced(d: &Download) -> bool {
    d.torrent.as_ref().is_some_and(|t| t.force_start)
}

/// Queued torrents in the order they may start, as many as the limits leave room for; `active` is how many the engine
/// has already.
pub fn pick(queued: &[Download], mut counts: TorrentCounts, active: usize, settings: &Settings) -> Vec<DownloadId> {
    let caps = caps(settings);
    let paused = |d: &Download| {
        settings
            .queues
            .iter()
            .any(|q| q.paused && d.queue.as_ref() == Some(&q.name))
    };
    let mut order: Vec<&Download> = queued.iter().filter(|d| forced(d) || !paused(d)).collect();
    order.sort_unstable_by_key(|d| start_order(d));
    let mut picked = Vec::new();
    for d in order {
        let force = forced(d);
        if !force && active + picked.len() >= MOST_AT_ONCE {
            continue;
        }
        if may_start_download(&counts, &caps, force) {
            counts.downloading += usize::from(!force);
            picked.push(d.id);
        }
    }
    picked
}

impl Inner {
    pub(crate) fn next_torrents(self: &Arc<Self>, settings: &Settings, running: &[DownloadId]) -> Vec<DownloadId> {
        let queued: Vec<Download> = self
            .repo
            .all()
            .into_iter()
            .filter(|d| d.torrent.is_some() && d.status == Status::Queued && !running.contains(&d.id))
            .filter(|d| !self.is_held(d.id))
            .collect();
        if queued.is_empty() {
            return Vec::new();
        }
        self.watch_torrents();
        pick(&queued, self.torrent_counts(), self.active_torrents().len(), settings)
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::torrent::TorrentSpec;

    use super::*;

    fn torrent(id: i64, created: i64, pos: Option<i64>) -> Download {
        let mut d = Download::new("magnet:?", "x", created);
        d.id = DownloadId(id);
        d.queue_pos = pos;
        d.status = Status::Queued;
        d.torrent = Some(TorrentSpec::default());
        d
    }

    #[test]
    fn torrents_start_in_order_up_to_their_limit() {
        let settings = Settings {
            torrent_max_downloads: 3,
            ..Settings::default()
        };
        let queued = [
            torrent(1, 10, None),
            torrent(2, 5, None),
            torrent(3, 20, Some(-1)),
            torrent(4, 1, None),
        ];
        let busy = |downloading, seeding| TorrentCounts {
            downloading,
            seeding,
            checking: 0,
        };
        let ids = |list: &[i64]| list.iter().map(|i| DownloadId(*i)).collect::<Vec<_>>();
        assert_eq!(pick(&queued, busy(0, 0), 0, &settings), ids(&[3, 4, 2]));
        assert_eq!(pick(&queued, busy(2, 0), 2, &settings), ids(&[3]));
        assert_eq!(pick(&queued, busy(3, 0), 3, &settings), ids(&[]));
        assert_eq!(pick(&queued, busy(0, 7), 7, &settings), ids(&[3]), "active in all");
        assert_eq!(pick(&queued, busy(0, 0), MOST_AT_ONCE - 1, &settings), ids(&[3]));
        let mut one_forced = queued.clone();
        one_forced[0].torrent.as_mut().unwrap().force_start = true;
        assert_eq!(pick(&one_forced, busy(3, 0), MOST_AT_ONCE, &settings), ids(&[1]));
    }
}
