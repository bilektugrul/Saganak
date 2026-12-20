//! Deleting records from the list waits a few seconds behind a snackbar, so a slip can be undone. The downloads are
//! only hidden until then; quitting carries the delete out at once.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::time::Duration;

use saganak_domain::download::DownloadId;
use saganak_domain::settings::DeleteMode;

use super::Presenter;

const WAIT: Duration = Duration::from_secs(6);

#[derive(Default)]
pub struct Undo {
    ids: Vec<DownloadId>,
    /// The ones that were downloading and were paused for the wait.
    resume: Vec<DownloadId>,
    /// Shown as gone while waiting, and until the service says they are.
    pub hidden: BTreeSet<DownloadId>,
}

impl Undo {
    /// Starts waiting on `ids`; gives back the earlier wait's downloads to delete now.
    pub fn start(&mut self, ids: Vec<DownloadId>, resume: Vec<DownloadId>) -> Vec<DownloadId> {
        let earlier = self.take();
        self.hidden.extend(&ids);
        self.ids = ids;
        self.resume = resume;
        earlier
    }

    /// The downloads to delete now; they stay hidden until they are gone.
    pub fn take(&mut self) -> Vec<DownloadId> {
        self.resume.clear();
        std::mem::take(&mut self.ids)
    }

    /// Shows the waiting downloads again; gives back the ones to resume.
    pub fn undo(&mut self) -> Vec<DownloadId> {
        for id in std::mem::take(&mut self.ids) {
            self.hidden.remove(&id);
        }
        std::mem::take(&mut self.resume)
    }

    pub fn forget(&mut self, ids: &[DownloadId]) {
        for id in ids {
            self.hidden.remove(id);
        }
    }
}

thread_local! {
    static TIMER: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

impl Presenter {
    /// Hides the downloads and deletes their records after the wait unless Undo is pressed.
    pub(super) fn delete_later(&self, ids: Vec<DownloadId>) {
        if ids.is_empty() {
            return;
        }
        let resume: Vec<DownloadId> = {
            let s = self.state.borrow();
            ids.iter()
                .copied()
                .filter(|id| s.items.iter().any(|d| d.id == *id && d.status.can_pause()))
                .collect()
        };
        self.pause(&resume);
        let count = ids.len();
        let next = next_after(&self.state.borrow().order, &ids);
        let earlier = self.state.borrow_mut().undo.start(ids, resume);
        self.delete_now(earlier);
        self.refresh();
        if let Some(next) = next {
            self.select(|s, order| s.pick(order, next, super::Pick::Only));
        }
        let text = self.texts.get("snack_deleted", &[&count]);
        self.snack(&text, &self.texts.get("snack_undo", &[]));
        TIMER.with_borrow_mut(|t| {
            let timer = slint::Timer::default();
            timer.start(slint::TimerMode::SingleShot, WAIT, || {
                super::later(|p| p.finish_deletes());
            });
            *t = Some(timer);
        });
    }

    /// Carries out a waiting delete now: when its time is up, on quit, or before the computer shuts down.
    pub fn finish_deletes(&self) {
        TIMER.with_borrow_mut(|t| *t = None);
        let ids = self.state.borrow_mut().undo.take();
        self.delete_now(ids);
        self.hide_snack();
    }

    /// Waits for a waiting delete before the app exits, since the runtime stops right after.
    pub fn finish_deletes_before_exit(&self) {
        let ids = self.state.borrow_mut().undo.take();
        if !ids.is_empty() {
            self.rt.block_on(self.service.delete(&ids, DeleteMode::Record));
        }
    }

    pub(super) fn undo_delete(&self) {
        TIMER.with_borrow_mut(|t| *t = None);
        let resume = self.state.borrow_mut().undo.undo();
        self.resume(&resume);
        self.hide_snack();
        self.refresh();
    }

    fn delete_now(&self, ids: Vec<DownloadId>) {
        if ids.is_empty() {
            return;
        }
        let service = self.service.clone();
        self.rt
            .spawn(async move { service.delete(&ids, DeleteMode::Record).await });
    }

    /// Shows a short message at the bottom, with an action when `action` isn't empty.
    pub(super) fn snack(&self, text: &str, action: &str) {
        if let Some(w) = self.window() {
            w.set_snack_text(text.into());
            w.set_snack_action(action.into());
            w.set_snack_shown(true);
        }
    }

    fn hide_snack(&self) {
        if let Some(w) = self.window() {
            w.set_snack_shown(false);
        }
    }
}

/// The download shown after the last of `gone` that isn't going too, or the one before them; chosen after a delete.
fn next_after(order: &[DownloadId], gone: &[DownloadId]) -> Option<DownloadId> {
    let last = order.iter().rposition(|id| gone.contains(id))?;
    let keep = |id: &&DownloadId| !gone.contains(id);
    order[last..]
        .iter()
        .find(keep)
        .or_else(|| order[..last].iter().rev().find(keep))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::{Undo, next_after};
    use saganak_domain::download::DownloadId;

    fn ids(v: &[i64]) -> Vec<DownloadId> {
        v.iter().copied().map(DownloadId).collect()
    }

    #[test]
    fn a_second_delete_carries_out_the_first_and_undo_brings_back_only_the_last() {
        let mut u = Undo::default();
        assert_eq!(u.start(ids(&[1, 2]), ids(&[2])), vec![]);
        assert_eq!(u.hidden.len(), 2);
        assert_eq!(u.start(ids(&[3]), vec![]), ids(&[1, 2]));
        assert_eq!(u.undo(), vec![]);
        assert_eq!(
            u.hidden.iter().map(|d| d.0).collect::<Vec<_>>(),
            [1, 2],
            "the first stay hidden until gone"
        );
        u.forget(&ids(&[1, 2]));
        assert!(u.hidden.is_empty());
    }

    #[test]
    fn the_next_download_is_chosen_after_a_delete() {
        let order = ids(&[1, 2, 3, 4]);
        assert_eq!(next_after(&order, &ids(&[2, 3])), Some(DownloadId(4)));
        assert_eq!(next_after(&order, &ids(&[3, 4])), Some(DownloadId(2)));
        assert_eq!(next_after(&order, &order), None);
        assert_eq!(next_after(&order, &ids(&[9])), None);
    }

    #[test]
    fn undo_resumes_what_was_paused_and_take_empties_the_wait() {
        let mut u = Undo::default();
        u.start(ids(&[4, 5]), ids(&[5]));
        assert_eq!(u.undo(), ids(&[5]));
        assert!(u.hidden.is_empty());
        u.start(ids(&[6]), ids(&[6]));
        assert_eq!(u.take(), ids(&[6]));
        assert_eq!(u.take(), vec![]);
        assert!(u.undo().is_empty(), "nothing to resume once carried out");
    }
}
