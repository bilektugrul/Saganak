//! Torrent live updates: only the rows whose torrent changed are rebuilt.

use std::sync::Arc;

use saganak_domain::download::DownloadId;
use saganak_service::torrent::LiveMap;
use slint::Model;

use super::{Presenter, list_row_with};

impl Presenter {
    pub(super) fn torrent_live(&self, map: LiveMap) {
        self.keep_torrent_speeds(&map);
        let mut updates = Vec::new();
        let moved: Vec<DownloadId>;
        {
            let mut s = self.state.borrow_mut();
            let changed: Vec<_> = map
                .iter()
                .filter(|(id, now)| s.torrents.get(id).is_none_or(|old| !Arc::ptr_eq(old, now)))
                .map(|(id, _)| *id)
                .chain(s.torrents.keys().filter(|id| !map.contains_key(id)).copied())
                .collect();
            s.torrents = map;
            if changed.is_empty() {
                return;
            }
            moved = changed;
        }
        if super::desktop::unseen() {
            self.leave_torrent_tab();
            self.update_taskbar();
            self.paint_status_line();
            return;
        }
        self.renew_sharing(&moved);
        {
            let s = self.state.borrow();
            self.with_formats(|f| {
                for &id in &moved {
                    if let (Some(&index), Some(d)) = (s.shown.get(&id), s.items.iter().find(|d| d.id == id)) {
                        updates.push((index, list_row_with(d, &s, s.live.get(&id), f)));
                    }
                }
            });
        }
        if self.torrent_filter_moved(&moved) {
            self.refresh();
            return;
        }
        for (index, row) in updates {
            if index < self.rows.row_count() {
                self.rows.set_row_data(index, row);
            }
        }
        self.paint_torrent_filters();
        self.keep_sorted();
        self.show_detail();
        self.update_taskbar();
        self.paint_status_line();
    }
}
