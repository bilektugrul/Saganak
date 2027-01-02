//! Renaming a torrent's files and moving them to another folder.

use saganak_domain::download::{DownloadId, StorageTarget};
use saganak_domain::format;
use saganak_domain::torrent::names::NameProblemKind;
use saganak_i18n::texts;
use saganak_service::torrent::TorrentCallError;
use slint::ComponentHandle;

use super::pick::{Ask, pick};
use super::undo::SnackAction;
use super::{Presenter, later};
use crate::{TorrentDetailState, TorrentDialogState};

pub(super) fn error_text(e: &TorrentCallError, decimal: char) -> String {
    let t = texts();
    match e {
        TorrentCallError::Busy => t.get("torrent_call_busy", &[]),
        TorrentCallError::BadName => t.get("torrent_bad_name", &[]),
        TorrentCallError::NoFolder => t.get("torrent_call_no_folder", &[]),
        TorrentCallError::NoMetadata => t.get("torrent_call_no_list", &[]),
        TorrentCallError::Borrowed => t.get("torrent_call_borrowed", &[]),
        TorrentCallError::Taken(name) => t.get("torrent_call_taken", &[name]),
        TorrentCallError::Disk(why) => t.get("torrent_call_disk", &[why]),
        TorrentCallError::NoSpace { needed, free } => t.get(
            "torrent_err_no_space",
            &[&format::bytes(*needed, decimal), &format::bytes(*free, decimal)],
        ),
        other => other.to_string(),
    }
}

impl Presenter {
    /// Renames a row of the Files tab.
    pub(super) fn torrent_file_rename(&self, node: i32, name: &str) {
        let (Some(w), Some(id), Ok(node)) = (self.window(), self.selected(), u32::try_from(node)) else {
            return;
        };
        w.global::<TorrentDetailState>().set_renaming(-1);
        let name = name.trim().to_owned();
        let renamed = self.rename_row(node, &name);
        let path = match renamed {
            Some(Ok(path)) => path,
            Some(Err(problem)) => {
                let text = match problem {
                    NameProblemKind::CaseClash { other } => texts().get("torrent_call_taken", &[&other]),
                    _ => texts().get("torrent_bad_name", &[]),
                };
                self.snack(&text, SnackAction::None);
                return;
            }
            None => return,
        };
        let service = self.service.clone();
        self.rt.spawn(async move {
            if let Err(e) = service.rename_in_torrent(id, Some(&path), &name).await {
                later(move |p| p.rename_refused(id, &e));
            }
        });
    }

    fn rename_refused(&self, id: DownloadId, e: &TorrentCallError) {
        self.snack(&error_text(e, self.decimal()), SnackAction::None);
        if let (Some(w), Some(d)) = (self.window(), self.download(id).filter(|_| self.selected() == Some(id))) {
            self.load_torrent_files(&w, &d);
        }
    }

    pub(super) fn ask_rename_torrent(&self, id: DownloadId) {
        if let Some(d) = self.download(id) {
            self.open_rename_dialog(id, &d.file_name);
        }
    }

    pub(super) fn rename_asked(&self, name: String) {
        let Some((id, turn)) = self.asked() else { return };
        let service = self.service.clone();
        self.rt.spawn(async move {
            let renamed = service.rename_in_torrent(id, None, &name).await;
            later(move |p| {
                let Some(w) = p.window() else { return };
                let st = w.global::<TorrentDialogState>();
                let still = p.still_asked(turn);
                match renamed {
                    Ok(()) => {
                        if still {
                            st.set_kind(0);
                        }
                        if let Some(d) = p.download(id).filter(|_| p.selected() == Some(id)) {
                            p.load_torrent_files(&w, &d);
                        }
                    }
                    Err(e) if still => st.set_message(error_text(&e, p.decimal()).into()),
                    Err(_) => {}
                }
            });
        });
    }

    pub(super) fn ask_move_torrents(&self, ids: Vec<DownloadId>) {
        let Some(w) = self.window() else { return };
        pick(w.window(), rfd::AsyncFileDialog::new(), Ask::Folder, move |p, dir| {
            let names: Vec<String> = ids
                .iter()
                .filter_map(|id| p.download(*id))
                .map(|d| d.file_name)
                .collect();
            p.open_move_dialog(ids, &names.join("\n"), &dir.display().to_string());
        });
    }

    pub(super) fn move_asked(&self, dir: &str) {
        let (ids, turn) = {
            let s = self.state.borrow();
            (s.asked.ids.clone(), s.asked.turn())
        };
        let (service, to) = (self.service.clone(), StorageTarget::folder(dir));
        self.rt.spawn(async move {
            let mut refused = Vec::new();
            for id in ids {
                if let Err(e) = service.move_torrent(id, &to).await {
                    refused.push((id, e));
                }
            }
            later(move |p| {
                let Some(w) = p.window().filter(|_| p.still_asked(turn)) else {
                    return;
                };
                let st = w.global::<TorrentDialogState>();
                let Some((_, first)) = refused.first() else {
                    st.set_kind(0);
                    return;
                };
                st.set_message(error_text(first, p.decimal()).into());
                p.state.borrow_mut().asked.ids = refused.iter().map(|(id, _)| *id).collect();
            });
        });
    }
}
