//! The queue filter in the list's sidebar and moving downloads to another queue.

use saganak_domain::download::DownloadId;
use saganak_i18n::texts;
use slint::{ModelRc, SharedString, VecModel};

use super::Presenter;
use crate::{AppWindow, MenuEntry, list};

impl Presenter {
    fn queue_names(&self) -> Vec<String> {
        self.settings.borrow().queues.iter().map(|q| q.name.clone()).collect()
    }

    /// The queues as the entries of a menu, the main one first.
    pub(super) fn queue_entries(&self) -> ModelRc<MenuEntry> {
        let icon = slint::Image::load_from_svg_data(include_bytes!("../../ui/icons/list.svg")).unwrap_or_default();
        let entries: Vec<MenuEntry> = std::iter::once(texts().get("queue_main", &[]))
            .chain(self.queue_names())
            .enumerate()
            .map(|(i, text)| MenuEntry {
                id: format!("queue:{i}").into(),
                text: text.into(),
                icon: icon.clone(),
                ..MenuEntry::default()
            })
            .collect();
        ModelRc::new(VecModel::from(entries))
    }

    /// The named queues for the sidebar and the "Move to queue" menu; a filter on a removed queue is dropped.
    pub(super) fn paint_queues(&self, w: &AppWindow) {
        let names = self.queue_names();
        w.set_queue_entries(self.queue_entries());
        w.set_queue_names(ModelRc::new(VecModel::from(
            names.iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
        let index = w.get_queue_filter();
        let gone = index > 0 && list::queue_at(index, &names).is_none();
        if gone || (names.is_empty() && index >= 0) {
            self.set_queue_filter(-1);
        }
    }

    pub(super) fn set_queue_filter(&self, index: i32) {
        let names = self.queue_names();
        let queue = list::queue_at(index, &names);
        let index = if queue.is_some() { index } else { -1 };
        if queue.is_some() {
            self.leave_sent();
        }
        self.state.borrow_mut().filter.queue = queue;
        if let Some(w) = self.window() {
            w.set_queue_filter(index);
        }
        self.refresh();
    }

    pub(super) fn move_to_queue(&self, ids: &[DownloadId], index: i32) {
        let Some(queue) = list::queue_at(index, &self.queue_names()) else {
            return;
        };
        self.service.set_queue(ids, queue.name());
        self.refresh();
    }
}
