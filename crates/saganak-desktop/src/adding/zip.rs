//! The add window's archive card: lists a ZIP's files on the server and keeps which ones to download.

use saganak_domain::format;
use saganak_net::ProbeResult;
use saganak_net::zip::ZipEntry;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::AddView;
use crate::app::later;
use crate::{AddState, Pick};

/// Whether the probed file is a ZIP the server serves in parts.
pub(super) fn is_zip(p: &ProbeResult) -> bool {
    let name = p.file_name.to_ascii_lowercase();
    (std::path::Path::new(&name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        || p.mime_type.as_deref().is_some_and(|m| m.contains("zip")))
        && p.supports_segmentation()
}

impl AddView {
    pub(super) fn reset_zip(&self, a: &AddState<'_>, available: bool) {
        a.set_zip_available(available);
        a.set_zip_state(0);
        a.set_zip_entries(ModelRc::new(VecModel::from(Vec::<Pick>::new())));
        a.set_zip_note(SharedString::new());
        let mut s = self.state.borrow_mut();
        s.zip_entries.clear();
        s.zip_on.clear();
    }

    pub fn list_zip(&self, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        let Some(url) = super::add::links(&a.get_text()).into_iter().next() else {
            return;
        };
        a.set_zip_state(1);
        let options = self.form(&w).options(&self.settings().user_agents);
        let service = self.service.clone();
        self.rt.spawn(async move {
            let listed = service.list_zip(&url, &options).await;
            later(move |app| app.adding().zip_listed(listed, decimal));
        });
    }

    fn zip_listed(&self, listed: Result<Vec<ZipEntry>, saganak_net::DownloadError>, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        match listed {
            Ok(entries) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.zip_on = vec![true; entries.len()];
                    s.zip_entries = entries;
                }
                a.set_zip_state(2);
                self.show_zip(&a, decimal);
            }
            Err(e) => {
                a.set_zip_state(3);
                a.set_zip_note(saganak_service::mask(&e.to_string()).into());
            }
        }
    }

    fn show_zip(&self, a: &AddState<'_>, decimal: char) {
        let s = self.state.borrow();
        let picks: Vec<Pick> = s
            .zip_entries
            .iter()
            .zip(&s.zip_on)
            .map(|(e, on)| Pick {
                text: format!("{} · {}", e.name, format::bytes(e.size, decimal)).into(),
                checked: *on,
            })
            .collect();
        a.set_zip_entries(ModelRc::new(VecModel::from(picks)));
        let picked: Vec<&ZipEntry> = s
            .zip_entries
            .iter()
            .zip(&s.zip_on)
            .filter(|(_, on)| **on)
            .map(|(e, _)| e)
            .collect();
        let (count, total) = (s.zip_entries.len(), picked.len());
        let size = format::bytes(picked.iter().map(|e| e.size).sum(), decimal);
        let t = saganak_i18n::texts();
        let note = match total {
            0 => t.get("zip_none", &[]),
            n if n == count => t.get("zip_all", &[&count]),
            n => t.get("zip_some", &[&n, &count, &size]),
        };
        a.set_zip_note(note.into());
    }

    pub fn toggle_zip(&self, index: usize, on: bool, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        if let Some(x) = self.state.borrow_mut().zip_on.get_mut(index) {
            *x = on;
        }
        self.show_zip(&w.global::<AddState>(), decimal);
    }

    pub fn zip_all(&self, on: bool, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        self.state.borrow_mut().zip_on.iter_mut().for_each(|x| *x = on);
        self.show_zip(&w.global::<AddState>(), decimal);
    }

    /// The entries to fetch on their own; empty when the whole archive is to be downloaded.
    pub(super) fn zip_pick(&self) -> Vec<String> {
        let s = self.state.borrow();
        let picked: Vec<String> = s
            .zip_entries
            .iter()
            .zip(&s.zip_on)
            .filter(|(_, on)| **on)
            .map(|(e, _)| e.name.clone())
            .collect();
        if picked.len() == s.zip_entries.len() {
            Vec::new()
        } else {
            picked
        }
    }
}
