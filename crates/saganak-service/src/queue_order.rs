//! Moving waiting downloads up and down the queue.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

use saganak_domain::download::{Download, DownloadId, Status};

use crate::service::{DownloadService, Inner};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Top,
    Up,
    Down,
    Bottom,
}

/// The order downloads start in: placed ones first, then the rest as they were added.
pub(crate) fn start_order(d: &Download) -> (bool, Option<i64>, i64, DownloadId) {
    (d.queue_pos.is_none(), d.queue_pos, d.created_at, d.id)
}

/// The new positions of the downloads whose position changes; `current` is in the order they start.
pub fn reorder(current: &[(DownloadId, Option<i64>)], ids: &[DownloadId], to: Move) -> Vec<(DownloadId, i64)> {
    let chosen: HashSet<DownloadId> = ids.iter().copied().collect();
    let mut order = current.to_vec();
    match to {
        Move::Top => order.sort_by_key(|(id, _)| Reverse(chosen.contains(id))),
        Move::Bottom => order.sort_by_key(|(id, _)| chosen.contains(id)),
        Move::Up => {
            for i in 1..order.len() {
                if chosen.contains(&order[i].0) && !chosen.contains(&order[i - 1].0) {
                    order.swap(i, i - 1);
                }
            }
        }
        Move::Down => {
            for i in (1..order.len()).rev() {
                if chosen.contains(&order[i - 1].0) && !chosen.contains(&order[i].0) {
                    order.swap(i, i - 1);
                }
            }
        }
    }
    (0..)
        .zip(order)
        .filter(|(at, (_, was))| *was != Some(*at))
        .map(|(at, (id, _))| (id, at))
        .collect()
}

/// Downloads that wait for each other: torrents share one line, files have one for each queue.
fn line(d: &Download) -> (bool, Option<String>) {
    if d.torrent.is_some() {
        (true, None)
    } else {
        (false, d.queue.clone())
    }
}

impl Inner {
    fn move_in_queue(&self, ids: &[DownloadId], to: Move) {
        let mut lines: BTreeMap<(bool, Option<String>), Vec<Download>> = BTreeMap::new();
        for id in self.repo.ids_where(|d| d.status == Status::Queued) {
            if let Some(d) = self.repo.get(id) {
                lines.entry(line(&d)).or_default().push(d);
            }
        }
        let mut changed = Vec::new();
        for mut waiting in lines.into_values() {
            if !waiting.iter().any(|d| ids.contains(&d.id)) {
                continue;
            }
            waiting.sort_unstable_by_key(start_order);
            let current: Vec<_> = waiting.iter().map(|d| (d.id, d.queue_pos)).collect();
            changed.extend(reorder(&current, ids, to));
        }
        self.repo.set_queue_pos(&changed);
    }
}

impl DownloadService {
    /// Changes when waiting downloads start; ones that aren't waiting stay as they are.
    pub fn move_in_queue(&self, ids: &[DownloadId], to: Move) {
        self.inner.move_in_queue(ids, to);
        self.inner.pump();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_keep_the_rest_in_order() {
        let ids = |list: &[i64]| list.iter().map(|i| DownloadId(*i)).collect::<Vec<_>>();
        let current: Vec<_> = (0..)
            .zip(ids(&[1, 2, 3, 4, 5]))
            .map(|(at, id)| (id, Some(at)))
            .collect();
        let after = |chosen: &[i64], to| {
            let mut now: BTreeMap<DownloadId, i64> = current.iter().map(|(id, at)| (*id, at.unwrap())).collect();
            now.extend(reorder(&current, &ids(chosen), to));
            let mut order: Vec<_> = now.into_iter().map(|(id, at)| (at, id.0)).collect();
            order.sort_unstable();
            order.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
        };
        let table: [(&[i64], Move, [i64; 5]); 9] = [
            (&[4], Move::Top, [4, 1, 2, 3, 5]),
            (&[5, 3], Move::Top, [3, 5, 1, 2, 4]),
            (&[2, 1], Move::Bottom, [3, 4, 5, 1, 2]),
            (&[3], Move::Up, [1, 3, 2, 4, 5]),
            (&[2, 3], Move::Up, [2, 3, 1, 4, 5]),
            (&[1, 2], Move::Up, [1, 2, 3, 4, 5]),
            (&[1, 3], Move::Down, [2, 1, 4, 3, 5]),
            (&[4, 5], Move::Down, [1, 2, 3, 4, 5]),
            (&[9], Move::Top, [1, 2, 3, 4, 5]),
        ];
        for (chosen, to, expected) in table {
            assert_eq!(after(chosen, to), expected, "{chosen:?} {to:?}");
        }
        assert_eq!(reorder(&current, &ids(&[2]), Move::Up).len(), 2, "only what changes");
    }

    #[test]
    fn unplaced_downloads_get_places() {
        let current = [(DownloadId(7), Some(0)), (DownloadId(8), None), (DownloadId(9), None)];
        assert_eq!(
            reorder(&current, &[DownloadId(9)], Move::Up),
            vec![(DownloadId(9), 1), (DownloadId(8), 2)]
        );
    }
}
