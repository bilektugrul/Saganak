//! What the list's menu does with torrents, and moving waiting downloads in their queue.

use std::rc::Rc;

use saganak_domain::download::{Download, DownloadId, Status, StorageTarget};
use saganak_domain::torrent::PieceOrder;
use saganak_i18n::texts;
use saganak_torrent::bitv::hex_bytes;
use slint::ComponentHandle;

use super::Presenter;
use super::pick::{Ask, pick};
use super::torrent_places::error_text;
use super::undo::SnackAction;
use crate::{TorrentDialogState, TorrentTabsState};

/// The text a "Copy" entry puts on the clipboard, one line per torrent.
fn copied(d: &Download, what: &str) -> Option<String> {
    let spec = d.torrent.as_ref()?;
    let text = match what {
        "hash1" => spec.hash?.v1.map(|h| hex_bytes(&h))?,
        "hash2" => spec.hash?.v2.map(|h| hex_bytes(&h))?,
        "name" => spec.name.clone(),
        "comment" => spec.comment.clone()?,
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// A file name Windows takes too.
fn file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("{}.torrent", clean.trim_end_matches(['.', ' ']))
}

/// Whether all torrents that still download are fetched in order; `None` when none does.
pub(super) fn in_order(downloads: &[&Download]) -> Option<bool> {
    let unfinished = downloads
        .iter()
        .filter(|d| !matches!(d.status, Status::Completed | Status::Seeding));
    let mut orders = unfinished.filter_map(|d| Some(d.torrent.as_ref()?.order)).peekable();
    orders.peek()?;
    Some(orders.all(|order| order != PieceOrder::Default))
}

impl Presenter {
    /// Handles the menu's `t-…` entries; the ones that aren't torrents are left out.
    pub(super) fn torrent_menu(self: &Rc<Self>, ids: &[DownloadId], action: &str) {
        let torrents: Vec<Download> = ids
            .iter()
            .filter_map(|id| self.download(*id))
            .filter(|d| d.torrent.is_some())
            .collect();
        let ids: Vec<DownloadId> = torrents.iter().map(|d| d.id).collect();
        if ids.is_empty() {
            return;
        }
        let service = self.service.clone();
        match action {
            "force" => service.force_torrents(&ids),
            "use-existing" if torrents.iter().any(|d| d.adopt.is_some()) => {
                let names: Vec<String> = torrents.into_iter().map(|d| d.file_name).collect();
                self.open_use_files_dialog(ids, &names.join("\n"));
            }
            "use-existing" => service.use_existing_files(&ids),
            "point" => self.point_torrent(ids[0]),
            "announce" => {
                self.rt.spawn(async move { service.reannounce(&ids).await });
            }
            "in-order" => {
                let on = in_order(&torrents.iter().collect::<Vec<_>>()) == Some(false);
                self.rt.spawn(async move { service.set_in_order(&ids, on).await });
            }
            "recheck" => self.ask_recheck(ids),
            "rename" => self.ask_rename_torrent(ids[0]),
            "move" => self.ask_move_torrents(ids),
            "limits" => self.open_torrent_limits(ids),
            "export" => self.export_torrent(&torrents[0], false),
            "export-private" => self.export_torrent(&torrents[0], true),
            "magnet" | "magnet-private" => {
                let private = action == "magnet-private";
                let links: Vec<String> = ids
                    .iter()
                    .filter_map(|id| service.torrent_magnet(*id, private))
                    .collect();
                crate::clipboard::set_text(&links.join("\n"));
            }
            what => {
                let lines: Vec<String> = torrents.iter().filter_map(|d| copied(d, what)).collect();
                if lines.is_empty() {
                    self.snack(&texts().get("torrent_nothing_to_copy", &[]), SnackAction::None);
                } else {
                    crate::clipboard::set_text(&lines.join("\n"));
                }
            }
        }
    }

    fn export_torrent(&self, d: &Download, with_trackers: bool) {
        let bytes = match self.service.export_torrent(d.id, with_trackers) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.snack(&e.to_string(), SnackAction::None);
                return;
            }
        };
        let name = d.torrent.as_ref().map_or("", |t| t.name.as_str());
        let Some(w) = self.window() else { return };
        let dialog = rfd::AsyncFileDialog::new()
            .set_file_name(file_name(name))
            .add_filter("BitTorrent", &["torrent"]);
        pick(w.window(), dialog, Ask::Save, move |p, path| {
            if let Err(e) = std::fs::write(&path, bytes) {
                p.snack(&e.to_string(), SnackAction::None);
            }
        });
    }

    fn ask_recheck(&self, mut ids: Vec<DownloadId>) {
        ids.retain(|id| self.download(*id).is_some_and(|d| !d.is_untouched()));
        if ids.is_empty() {
            self.snack(&texts().get("torrent_call_borrowed", &[]), SnackAction::None);
            return;
        }
        let names: Vec<String> = ids
            .iter()
            .filter_map(|id| self.download(*id))
            .map(|d| d.file_name)
            .collect();
        self.open_recheck_dialog(ids, &names.join("\n"));
    }

    /// The sharing and speed limits of several torrents at once, starting from the first one's.
    fn open_torrent_limits(&self, ids: Vec<DownloadId>) {
        let (Some(w), Some(d)) = (self.window(), ids.first().and_then(|id| self.download(*id))) else {
            return;
        };
        super::torrent_figures::fill_choices(&w, &d, self.decimal());
        let st = w.global::<TorrentTabsState>();
        st.set_dialog_title(if ids.len() == 1 {
            d.file_name.into()
        } else {
            texts().get("torrent_limits_many", &[&ids.len()]).into()
        });
        self.ask_about(ids);
        st.set_dialog(true);
    }

    /// The Sharing tab reads its torrent's own choices again.
    pub(super) fn close_torrent_limits(&self) {
        self.tabs.borrow_mut().asking.refill();
        self.show_detail();
    }

    /// The torrents the choices on screen are for.
    pub(super) fn limited_torrents(&self) -> Vec<DownloadId> {
        let open = self
            .window()
            .is_some_and(|w| w.global::<TorrentTabsState>().get_dialog());
        if open {
            return self.state.borrow().asked.ids.clone();
        }
        self.selected().into_iter().collect()
    }

    /// Tells in the delete dialog which files stay because they were there before.
    pub(super) fn show_spared_files(&self, ids: &[DownloadId]) {
        const SHOWN: usize = 5;
        let Some(w) = self.window() else { return };
        w.set_delete_spared(slint::SharedString::new());
        let (service, ids) = (self.service.clone(), ids.to_vec());
        self.rt.spawn_blocking(move || {
            let mut files = service.torrent_files_spared(&ids);
            let more = files.len().saturating_sub(SHOWN);
            files.truncate(SHOWN);
            if more > 0 {
                files.push(format!("… +{more}"));
            }
            super::later(move |p| {
                if let Some(w) = p.window().filter(|_| p.state.borrow().pending == ids) {
                    w.set_delete_spared(files.join("\n").into());
                }
            });
        });
    }

    pub(super) fn use_files_asked(&self) {
        let ids = std::mem::take(&mut self.state.borrow_mut().asked.ids);
        if let Some(w) = self.window() {
            w.global::<TorrentDialogState>().set_kind(0);
        }
        self.service.use_existing_files(&ids);
    }

    /// Asks where an imported torrent's files are, as the ones that were found aren't its own.
    fn point_torrent(&self, id: DownloadId) {
        let Some(w) = self.window() else { return };
        pick(w.window(), rfd::AsyncFileDialog::new(), Ask::Folder, move |p, dir| {
            let to = StorageTarget::folder(&dir.to_string_lossy());
            if let Err(e) = p.service.point_import(id, &to) {
                p.snack(&error_text(&e, p.decimal()), SnackAction::None);
            }
        });
    }

    pub(super) fn recheck_asked(&self) {
        let ids = std::mem::take(&mut self.state.borrow_mut().asked.ids);
        if let Some(w) = self.window() {
            w.global::<TorrentDialogState>().set_kind(0);
        }
        let service = self.service.clone();
        self.rt.spawn(async move { service.recheck_torrents(&ids).await });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_names_are_safe() {
        assert_eq!(file_name("A/B: C?"), "A_B_ C_.torrent");
        assert_eq!(file_name("Film ..."), "Film.torrent");
    }

    #[test]
    fn the_order_is_that_of_the_torrents_still_to_come() {
        use saganak_domain::torrent::TorrentSpec;
        let torrent = |order, status| {
            let mut d = Download::new("magnet:?", "Film", 0);
            d.status = status;
            d.torrent = Some(TorrentSpec {
                order,
                ..TorrentSpec::default()
            });
            d
        };
        let first = torrent(PieceOrder::Sequential { first_last: true }, Status::Queued);
        let other = torrent(PieceOrder::Default, Status::Downloading);
        let whole = torrent(PieceOrder::Default, Status::Completed);
        assert_eq!(in_order(&[&first]), Some(true));
        assert_eq!(in_order(&[&first, &other]), Some(false));
        assert_eq!(in_order(&[&first, &whole]), Some(true));
        assert_eq!(in_order(&[&whole]), None);
        assert_eq!(in_order(&[]), None);
    }

    #[test]
    fn copies_only_what_a_torrent_has() {
        use saganak_domain::torrent::{InfoHash, TorrentSpec};
        let mut d = Download::new("magnet:?", "Film", 0);
        assert_eq!(copied(&d, "name"), None);
        d.torrent = Some(TorrentSpec {
            hash: Some(InfoHash::v1([0xab; 20])),
            name: "Film".into(),
            ..TorrentSpec::default()
        });
        assert_eq!(copied(&d, "hash1"), Some("ab".repeat(20)));
        assert_eq!(copied(&d, "hash2"), None);
        assert_eq!(copied(&d, "name").as_deref(), Some("Film"));
        assert_eq!(copied(&d, "comment"), None);
    }
}
