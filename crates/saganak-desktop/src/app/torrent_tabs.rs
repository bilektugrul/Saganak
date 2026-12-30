//! The tabs of a torrent's details: what is open, and keeping its figures coming only while it is.

use saganak_domain::download::{Download, DownloadId};
use saganak_service::torrent::{DetailTab, TorrentSubscription};
use saganak_torrent::details::PieceMap;
use slint::ComponentHandle;

use super::Presenter;
use super::torrent_figures::Asking;
use super::torrent_files::FilesTab;
use crate::TorrentDetailState;

pub const GENERAL: i32 = 0;
pub const FILES: i32 = 1;
pub const TRACKERS: i32 = 2;
pub const PEERS: i32 = 3;
pub const PIECES: i32 = 4;
pub const SPEED: i32 = 6;
pub const LOG: i32 = 7;

#[derive(Default)]
pub struct Tabs {
    /// The torrent and tab on screen.
    open: Option<(DownloadId, i32)>,
    _watching: Option<TorrentSubscription>,
    pub files: Option<FilesTab>,
    pub asking: Asking,
    /// What the Pieces tab showed last.
    pub pieces: Option<PieceMap>,
}

impl Tabs {
    pub fn torrent(&self) -> Option<DownloadId> {
        self.open.map(|(id, _)| id)
    }

    pub fn is_open(&self, id: DownloadId, tab: i32) -> bool {
        self.open == Some((id, tab))
    }
}

impl Presenter {
    /// Fills the open tab, setting it up first when the torrent or the tab changed.
    pub(super) fn show_torrent_tab(&self, d: &Download) {
        let Some(w) = self.window() else { return };
        let tab = w.global::<TorrentDetailState>().get_tab();
        let now = Some((d.id, tab));
        if self.tabs.borrow().open != now {
            let watched = match tab {
                FILES => Some(DetailTab::Files),
                TRACKERS => Some(DetailTab::Trackers),
                PIECES => Some(DetailTab::Pieces),
                _ => None,
            };
            let _runtime = self.rt.enter();
            let watching = watched.and_then(|t| self.service.subscribe_torrent(d.id, t));
            *self.tabs.borrow_mut() = Tabs {
                open: now,
                _watching: watching,
                ..Tabs::default()
            };
            if tab == FILES {
                self.load_torrent_files(&w, d);
            }
        }
        if tab == FILES {
            self.update_torrent_files(&w, d);
        } else if tab != LOG {
            self.update_torrent_figures(&w, d, tab);
        }
    }

    /// Nothing asks for the figures any more, as when the window is hidden or another download is chosen.
    pub(super) fn leave_torrent_tab(&self) {
        if self.tabs.borrow().open.is_some() {
            self.tabs.take();
        }
    }

    pub(super) fn torrent_tab_picked(&self) {
        self.show_detail();
    }
}
