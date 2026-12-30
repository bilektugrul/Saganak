//! The snackbar at the bottom and what its Undo brings back. Deleting records from the list waits a few seconds behind
//! it: the downloads are only hidden until then, and quitting carries the delete out at once.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId};
use saganak_domain::requests::RequestId;
use saganak_domain::settings::DeleteMode;
use saganak_i18n::texts;
use saganak_service::LiveStats;

use super::Presenter;
use crate::list::loses_progress_on_pause;
use crate::list::sends::split;

const WAIT: Duration = Duration::from_secs(6);

/// What the snackbar's Undo brings back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SnackAction {
    #[default]
    None,
    Delete,
    /// These rejected requests wait again.
    Requests(Vec<RequestId>),
}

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
                .filter(|id| {
                    s.items
                        .iter()
                        .any(|d| d.id == *id && pauses_for_the_wait(d, s.live.get(id)))
                })
                .collect()
        };
        self.pause(&resume);
        let count = ids.len();
        self.choose_after(&ids);
        let earlier = self.state.borrow_mut().undo.start(ids, resume);
        self.delete_now(&earlier);
        self.refresh();
        let text = texts().get("snack_deleted", &[&count]);
        self.snack(&text, SnackAction::Delete);
    }

    pub(super) fn delete_failed(&self, count: usize) {
        self.snack(&texts().get("snack_delete_failed", &[&count]), SnackAction::None);
    }

    /// Chooses the download below the ones that are about to go.
    pub(super) fn choose_after(&self, gone: &[DownloadId]) {
        let next = next_after(&self.state.borrow().order, gone);
        if let Some(next) = next {
            self.select(|s, order| s.pick(order, next, super::Pick::Only));
        }
    }

    /// Carries out a waiting delete now: when its time is up, on quit, or before the computer shuts down.
    pub fn finish_deletes(&self) {
        let ids = self.state.borrow_mut().undo.take();
        self.delete_now(&ids);
        if self.state.borrow().snack == SnackAction::Delete {
            self.hide_snack();
        }
    }

    /// Waits for a waiting delete before the app exits, since the runtime stops right after.
    pub fn finish_deletes_before_exit(&self) {
        let (sent, ids) = split(&self.state.borrow_mut().undo.take());
        if !sent.is_empty() {
            self.service.remove_sent(&sent);
        }
        if !ids.is_empty() {
            self.rt.block_on(self.service.delete(&ids, DeleteMode::Record));
        }
    }

    pub(super) fn undo_snack(&self) {
        let action = self.state.borrow().snack.clone();
        match action {
            SnackAction::None => {}
            SnackAction::Delete => self.undo_delete(),
            SnackAction::Requests(ids) => {
                for id in ids {
                    self.service.restore_request(id);
                }
                self.hide_snack();
            }
        }
    }

    fn undo_delete(&self) {
        let resume = self.state.borrow_mut().undo.undo();
        self.resume(&resume);
        self.hide_snack();
        self.refresh();
    }

    fn delete_now(&self, ids: &[DownloadId]) {
        let (sent, ids) = split(ids);
        self.remove_sends(&sent);
        if ids.is_empty() {
            return;
        }
        let service = self.service.clone();
        self.rt
            .spawn(async move { service.delete(&ids, DeleteMode::Record).await });
    }

    /// Shows a short message at the bottom for a few seconds, with Undo when `action` can be undone.
    pub(super) fn snack(&self, text: &str, action: SnackAction) {
        if action != SnackAction::Delete {
            self.finish_deletes();
        }
        if let Some(w) = self.window() {
            w.set_snack_text(text.into());
            w.set_snack_action(if action == SnackAction::None {
                slint::SharedString::new()
            } else {
                texts().get("snack_undo", &[]).into()
            });
            w.set_snack_shown(true);
        }
        self.state.borrow_mut().snack = action;
        TIMER.with_borrow_mut(|t| {
            let timer = slint::Timer::default();
            timer.start(slint::TimerMode::SingleShot, WAIT, || super::later(|p| p.snack_over()));
            *t = Some(timer);
        });
    }

    fn snack_over(&self) {
        self.finish_deletes();
        self.hide_snack();
    }

    fn hide_snack(&self) {
        TIMER.with_borrow_mut(|t| *t = None);
        self.state.borrow_mut().snack = SnackAction::None;
        if let Some(w) = self.window() {
            w.set_snack_shown(false);
        }
    }
}

/// Whether a download stops while its delete waits; one that would lose what it has goes on, so Undo loses nothing.
fn pauses_for_the_wait(d: &Download, live: Option<&LiveStats>) -> bool {
    d.status.can_pause() && !loses_progress_on_pause(d, live)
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
    use super::{Undo, next_after, pauses_for_the_wait};
    use saganak_domain::download::{Download, DownloadId, ResumeSupport, Status};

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

    #[test]
    fn a_download_that_would_start_over_runs_on_until_it_is_deleted() {
        let mut d = Download::new("https://example.com/a.zip", "a.zip", 1);
        d.status = Status::Downloading;
        d.downloaded_bytes = 10;
        d.resume_support = ResumeSupport::NotSupported;
        assert!(!pauses_for_the_wait(&d, None));
        d.downloaded_bytes = 0;
        assert!(pauses_for_the_wait(&d, None), "nothing would be lost yet");
        d.downloaded_bytes = 10;
        d.resume_support = ResumeSupport::Supported;
        assert!(pauses_for_the_wait(&d, None));
        d.status = Status::Paused;
        assert!(!pauses_for_the_wait(&d, None));
    }
}
