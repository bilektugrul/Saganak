//! Named download queues in the settings screen: the list, how many each runs at once, stopping and deleting.

use saganak_domain::queues::Queue;
use saganak_domain::settings::Settings;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::Presenter;
use crate::{QueueItem, SettingsState};

pub fn fill(st: &SettingsState<'_>, s: &Settings) {
    st.set_queues(ModelRc::new(VecModel::from(
        s.queues
            .iter()
            .map(|q| QueueItem {
                name: q.name.as_str().into(),
                max: i32::from(q.max_concurrent),
                running: !q.paused,
            })
            .collect::<Vec<_>>(),
    )));
}

impl Presenter {
    pub(super) fn queue_add(&self) {
        let Some(w) = self.window() else { return };
        let st = w.global::<SettingsState>();
        let name = st.get_new_queue().trim().to_owned();
        if name.is_empty() || self.settings.borrow().queues.iter().any(|q| q.name == name) {
            return;
        }
        st.set_new_queue(SharedString::new());
        self.service.update_settings(|s| s.queues.push(Queue::new(&name)));
    }

    pub(super) fn queue_max(&self, i: i32, delta: i32) {
        let Ok(i) = usize::try_from(i) else { return };
        self.service.update_settings(|s| {
            if let Some(q) = s.queues.get_mut(i) {
                q.max_concurrent = u8::try_from((i32::from(q.max_concurrent) + delta).clamp(1, 10)).unwrap_or(1);
            }
        });
    }

    pub(super) fn queue_toggle(&self, i: i32, running: bool) {
        let Ok(i) = usize::try_from(i) else { return };
        self.service.update_settings(|s| {
            if let Some(q) = s.queues.get_mut(i) {
                q.paused = !running;
            }
        });
    }

    pub(super) fn queue_delete(&self, i: i32) {
        let Ok(i) = usize::try_from(i) else { return };
        let Some(name) = self.settings.borrow().queues.get(i).map(|q| q.name.clone()) else {
            return;
        };
        self.service.delete_queue(&name);
    }
}
