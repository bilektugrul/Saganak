//! The links that were sent to paired devices, and what says that a device can't connect to this computer.

use std::cell::{Cell, RefCell};

use saganak_domain::requests::{SentRequest, SentState};
use saganak_i18n::texts;
use slint::{ComponentHandle, SharedString};

use super::own_window::own;
use super::requests::{RowTexts, when};
use super::{Presenter, keep_rows};
use crate::calendar::Names;
use crate::{AppWindow, DevicesState, RequestsState, RequestsWindow, SentRow};

const WAITS_FOR_DEVICE: i32 = 1;

thread_local! {
    /// Whether Windows lets other devices in; `None` until it is known.
    static LET_IN: Cell<Option<bool>> = const { Cell::new(None) };
    /// The device the strip about blocked connections was put off for.
    static PUT_OFF: RefCell<String> = RefCell::default();
}

pub fn sent_row(s: &SentRequest, t: &RowTexts<'_>) -> SentRow {
    let state = match s.state {
        SentState::Queued if s.tries == 0 => 0,
        SentState::Queued => WAITS_FOR_DEVICE,
        SentState::Delivered => 2,
        SentState::Accepted | SentState::Done => 3,
        SentState::Rejected => 4,
        SentState::Expired => 5,
        SentState::Failed | SentState::Stopped => 6,
    };
    SentRow {
        id: i32::try_from(s.id).unwrap_or(-1),
        title: s.title.as_str().into(),
        device: s.device_name.as_str().into(),
        when: when(s.created_at, t.now, t.names, t.texts).into(),
        state,
        waits: state == WAITS_FOR_DEVICE,
        error: s.error.as_deref().unwrap_or_default().into(),
    }
}

impl Presenter {
    pub(super) fn paint_sent(&self, main: &AppWindow, names: &Names, now: i64) {
        let all = self.service.sent();
        self.paint_blocked(&main.global(), &all);
        let Some(w) = own::<RequestsWindow>() else { return };
        let t = RowTexts {
            texts: &texts(),
            names,
            now,
        };
        let links = all.iter().filter(|r| r.offer.is_none());
        let rows = links.map(|r| sent_row(r, &t)).collect();
        let st = w.global::<RequestsState>();
        keep_rows(&st.get_sent(), rows, |m| st.set_sent(m));
    }

    /// Says when a device can't connect to this computer.
    fn paint_blocked(&self, st: &DevicesState<'_>, all: &[SentRequest]) {
        let open = |r: &&SentRequest| matches!(r.state, SentState::Delivered | SentState::Accepted);
        let blocked = all
            .iter()
            .filter(open)
            .find(|r| r.offer.is_some() && r.error.as_deref() == Some("blocked"));
        let Some(blocked) = blocked.filter(|r| PUT_OFF.with_borrow(|id| *id != r.device_id)) else {
            st.set_blocked_name(SharedString::new());
            return;
        };
        if cfg!(windows) && LET_IN.get().is_none() {
            self.look_at_firewall();
            return;
        }
        st.set_blocked_firewall(LET_IN.get() == Some(false));
        st.set_blocked_id(blocked.device_id.as_str().into());
        st.set_blocked_name(blocked.device_name.as_str().into());
    }

    #[cfg(windows)]
    fn look_at_firewall(&self) {
        LET_IN.set(Some(true));
        self.rt.spawn_blocking(|| {
            let present = std::env::current_exe().is_ok_and(|exe| crate::os::firewall::rule_present(&exe));
            super::later(move |p| {
                LET_IN.set(Some(present));
                p.devices_changed();
            });
        });
    }

    #[cfg(not(windows))]
    #[allow(clippy::unused_self)]
    fn look_at_firewall(&self) {}

    /// Hides the strip about blocked connections until another device can't connect.
    pub(super) fn put_off_blocked(&self) {
        if let Some(w) = self.window() {
            let st = w.global::<DevicesState>();
            PUT_OFF.set(st.get_blocked_id().into());
            st.set_blocked_name(SharedString::new());
        }
    }

    pub(super) fn allow_blocked(&self) {
        self.put_off_blocked();
        LET_IN.set(None);
        #[cfg(windows)]
        self.answer_device_firewall(true);
    }

    pub(super) fn retry_sent(&self, id: i32) {
        self.service.retry_sent(i64::from(id));
    }

    pub(super) fn cancel_sent(&self, id: i32) {
        self.service.cancel_sent(i64::from(id));
    }
}
