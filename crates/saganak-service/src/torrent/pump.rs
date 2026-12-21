//! Torrents start from their own queue, with their own limit beside the one for other downloads.

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::settings::Settings;

use crate::service::Inner;

/// Queued torrents in the order they may start, as many as the limit leaves room for.
pub fn pick(queued: &[Download], running: usize, settings: &Settings) -> Vec<DownloadId> {
    let limit = usize::from(settings.torrent_max_downloads.max(1));
    let paused = |d: &Download| {
        settings
            .queues
            .iter()
            .any(|q| q.paused && d.queue.as_ref() == Some(&q.name))
    };
    let mut order: Vec<&Download> = queued.iter().filter(|d| !paused(d)).collect();
    order.sort_unstable_by_key(|d| (d.queue_pos.unwrap_or(0), d.created_at, d.id));
    order
        .into_iter()
        .take(limit.saturating_sub(running))
        .map(|d| d.id)
        .collect()
}

impl Inner {
    pub(crate) fn next_torrents(&self, settings: &Settings, running: &[DownloadId]) -> Vec<DownloadId> {
        let busy = running
            .iter()
            .filter(|id| self.repo.with(**id, |d| d.torrent.is_some()) == Some(true))
            .count();
        let queued: Vec<Download> = self
            .repo
            .all()
            .into_iter()
            .filter(|d| d.torrent.is_some() && d.status == Status::Queued && !running.contains(&d.id))
            .collect();
        pick(&queued, busy, settings)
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
        assert_eq!(
            pick(&queued, 0, &settings),
            vec![DownloadId(3), DownloadId(4), DownloadId(2)]
        );
        assert_eq!(pick(&queued, 2, &settings), vec![DownloadId(3)]);
        assert_eq!(pick(&queued, 3, &settings).len(), 0);
    }
}
