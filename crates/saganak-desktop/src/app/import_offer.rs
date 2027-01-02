//! The offer to import from another app on this computer, over the list while it is empty.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use saganak_service::import::Found;
use slint::ComponentHandle;

use super::settings_page::cat;
use super::{Presenter, later};
use crate::{ExtensionState, ImportState};

thread_local! {
    static LOOKED: Cell<bool> = const { Cell::new(false) };
    static FOUND: RefCell<Vec<Found>> = const { RefCell::new(Vec::new()) };
}

impl Presenter {
    fn nothing_listed(&self) -> bool {
        let s = self.state.borrow();
        s.items.is_empty() && s.deleted.is_empty()
    }

    /// Looks for other apps once, when the window is first shown with an empty list.
    pub(super) fn maybe_offer_import(&self) {
        if LOOKED.replace(true) || !self.settings.borrow().import_offer || !self.nothing_listed() {
            return;
        }
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let found = service.import_sources();
            later(move |p| p.offer_import(found));
        });
    }

    /// One offer at a time: the extension's goes first, and this one waits for the next start.
    fn offer_import(&self, found: Vec<Found>) {
        let Some(w) = self.window() else { return };
        let (Some(first), false) = (found.first(), w.global::<ExtensionState>().get_open()) else {
            return;
        };
        if self.nothing_listed() {
            w.global::<ImportState>().set_offer(first.app.label().into());
            FOUND.set(found);
        }
    }

    pub(super) fn import_offer_accepted(self: &Rc<Self>) {
        let mut found = FOUND.take();
        if let (1, Some(only)) = (found.len(), found.pop()) {
            self.open_import(only, None);
        } else {
            self.open_settings(Some(cat::IMPORT));
        }
    }

    /// Takes the offer away for good: it was answered, or something is imported already.
    pub(super) fn import_offered(&self) {
        if let Some(w) = self.window() {
            w.global::<ImportState>().set_offer("".into());
        }
        if self.settings.borrow().import_offer {
            self.service.update_settings(|s| s.import_offer = false);
        }
    }
}
