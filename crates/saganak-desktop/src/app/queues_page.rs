//! Named download queues in the settings screen: the list with how many downloads each has, the edit dialog,
//! stopping and deleting.

use saganak_domain::download::{Download, Status};
use saganak_domain::queues::{self, NameProblem, Queue};
use saganak_domain::settings::Settings;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::Presenter;
use crate::{QueueItem, SettingsState};

/// How many of a queue's downloads are running and how many wait their turn.
fn counts(name: &str, downloads: &[Download]) -> (i32, i32) {
    let mut active = 0;
    let mut waiting = 0;
    for d in downloads.iter().filter(|d| d.queue.as_deref() == Some(name)) {
        match d.status {
            Status::Connecting | Status::Downloading | Status::WaitingNetwork | Status::Verifying | Status::Merging => {
                active += 1;
            }
            Status::Queued | Status::Scheduled => waiting += 1,
            _ => {}
        }
    }
    (active, waiting)
}

pub fn fill(st: &SettingsState<'_>, s: &Settings, downloads: &[Download], main: slint::SharedString) {
    let mut options = vec![main];
    options.extend(s.queues.iter().map(|q| slint::SharedString::from(q.name.as_str())));
    st.set_queue_options(ModelRc::new(VecModel::from(options)));
    st.set_default_queue(default_index(s));
    st.set_queues(ModelRc::new(VecModel::from(
        s.queues
            .iter()
            .map(|q| {
                let (active, waiting) = counts(&q.name, downloads);
                QueueItem {
                    name: q.name.as_str().into(),
                    max: i32::from(q.max_concurrent),
                    running: !q.paused,
                    active,
                    waiting,
                }
            })
            .collect::<Vec<_>>(),
    )));
}

/// 0 for the main queue, otherwise the default queue's place plus one.
pub fn default_index(s: &Settings) -> i32 {
    s.default_queue
        .as_deref()
        .and_then(|name| s.queues.iter().position(|q| q.name == name))
        .map_or(0, |i| i32::try_from(i + 1).unwrap_or(0))
}

/// Points new downloads at the queue at `i` in the default queue choice.
pub fn set_default(s: &mut Settings, i: i32) {
    s.default_queue = usize::try_from(i - 1)
        .ok()
        .and_then(|i| s.queues.get(i))
        .map(|q| q.name.clone());
}

fn problem_code(problem: Option<NameProblem>) -> i32 {
    match problem {
        None => 0,
        Some(NameProblem::Taken) => 1,
        Some(NameProblem::Reserved) => 2,
        Some(NameProblem::TooLong) => 3,
    }
}

impl Presenter {
    pub(super) fn queue_edit(&self, i: i32) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let queue = usize::try_from(i)
            .ok()
            .and_then(|i| self.settings.borrow().queues.get(i).cloned());
        st.set_queue_index(if queue.is_some() { i } else { -1 });
        let q = queue.unwrap_or_default();
        st.set_queue_name(q.name.as_str().into());
        st.set_queue_limit(i32::from(q.max_concurrent));
        st.set_queue_name_problem(0);
        st.set_editing_queue(true);
    }

    pub(super) fn queue_name_edited(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let index = usize::try_from(st.get_queue_index()).ok();
        let problem = queues::name_problem(&st.get_queue_name(), &self.settings.borrow().queues, index);
        st.set_queue_name_problem(problem_code(problem));
    }

    pub(super) fn queue_save(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let name = st.get_queue_name().trim().to_owned();
        let index = usize::try_from(st.get_queue_index()).ok();
        let problem = queues::name_problem(&name, &self.settings.borrow().queues, index);
        if name.is_empty() || problem.is_some() {
            st.set_queue_name_problem(problem_code(problem));
            return;
        }
        let limit = u8::try_from(st.get_queue_limit().clamp(1, 10)).unwrap_or(1);
        st.set_editing_queue(false);
        let old = index.and_then(|i| self.settings.borrow().queues.get(i).map(|q| q.name.clone()));
        match old {
            None => self.service.update_settings(|s| {
                s.queues.push(Queue {
                    max_concurrent: limit,
                    ..Queue::new(&name)
                });
            }),
            Some(old) => {
                if old != name {
                    self.service.rename_queue(&old, &name);
                }
                self.service.update_settings(|s| {
                    if let Some(q) = s.queues.iter_mut().find(|q| q.name == name) {
                        q.max_concurrent = limit;
                    }
                })
            }
        };
    }

    pub(super) fn queue_toggle(&self, i: i32, running: bool) {
        let Ok(i) = usize::try_from(i) else { return };
        self.service.update_settings(|s| {
            if let Some(q) = s.queues.get_mut(i) {
                q.paused = !running;
            }
        });
    }

    /// Deletes a queue at once when it holds no unfinished download, and asks first when it does.
    pub(super) fn queue_delete(&self, i: i32) {
        let Some(w) = self.settings_window() else { return };
        let Ok(i) = usize::try_from(i) else { return };
        let Some(name) = self.settings.borrow().queues.get(i).map(|q| q.name.clone()) else {
            return;
        };
        let unfinished = self
            .service
            .downloads()
            .iter()
            .filter(|d| d.queue.as_deref() == Some(name.as_str()) && d.status != Status::Completed)
            .count();
        if unfinished == 0 {
            self.service.delete_queue(&name);
            return;
        }
        let st = w.global::<SettingsState>();
        st.set_deleting_queue_name(name.as_str().into());
        st.set_deleting_queue_count(i32::try_from(unfinished).unwrap_or(i32::MAX));
        st.set_deleting_queue(true);
    }

    pub(super) fn queue_delete_confirmed(&self) {
        let Some(w) = self.settings_window() else { return };
        let name = w.global::<SettingsState>().get_deleting_queue_name();
        self.service.delete_queue(&name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_running_and_waiting_downloads() {
        let item = |queue: Option<&str>, status| {
            let mut d = Download::new(String::from("https://example.com/a"), "a", 0);
            d.queue = queue.map(str::to_owned);
            d.status = status;
            d
        };
        let all = [
            item(Some("Night"), Status::Downloading),
            item(Some("Night"), Status::Merging),
            item(Some("Night"), Status::Queued),
            item(Some("Night"), Status::Scheduled),
            item(Some("Night"), Status::Paused),
            item(Some("Night"), Status::Completed),
            item(None, Status::Queued),
            item(Some("Other"), Status::Downloading),
        ];
        assert_eq!(counts("Night", &all), (2, 2));
        assert_eq!(counts("Empty", &all), (0, 0));
    }
}
