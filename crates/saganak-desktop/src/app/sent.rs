//! What was sent to paired devices, and the files on their way to them.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use saganak_domain::format;
use saganak_domain::requests::{SentOffer, SentRequest, SentState};
use saganak_i18n::texts;
use saganak_service::SendingStats;
use slint::{ComponentHandle, SharedString};

use super::requests::{RowTexts, when};
use super::undo::SnackAction;
use super::{Presenter, keep_rows, later};
use crate::adding::now_ms;
use crate::calendar::Names;
use crate::list::Formats;
use crate::{AppWindow, RequestsState, SentRow};

const STARTING: i32 = 0;
const WAITS_FOR_DEVICE: i32 = 1;
const WAITS_FOR_ANSWER: i32 = 2;
const RUNNING: i32 = 7;
const AWAY: i32 = 8;
const PAUSED: i32 = 9;
const HELD: i32 = 10;
const NOT_SAVED: i32 = 13;

thread_local! {
    /// Whether Windows lets other devices in; `None` until it is known.
    static LET_IN: Cell<Option<bool>> = const { Cell::new(None) };
    /// The device the strip about blocked connections was put off for.
    static PUT_OFF: RefCell<String> = RefCell::default();
}

/// How the files of an offer go now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Going {
    pub stats: Option<SendingStats>,
    /// The network's rule doesn't let them go.
    pub held: bool,
}

fn accepted(offer: &SentOffer, done: u64, going: Going) -> i32 {
    if offer.failed {
        NOT_SAVED
    } else if offer.paused {
        PAUSED
    } else if going.stats.is_some_and(|s| s.connected) {
        RUNNING
    } else if going.held {
        HELD
    } else if done == 0 {
        STARTING
    } else {
        AWAY
    }
}

pub fn sent_row(s: &SentRequest, going: Going, t: &RowTexts<'_>, f: &Formats<'_>) -> SentRow {
    let offer = s.offer.unwrap_or_default();
    let files = s.offer.is_some();
    let done = going
        .stats
        .map_or(offer.done, |g| g.done.max(offer.done))
        .min(offer.size);
    let state = match s.state {
        SentState::Queued if s.tries == 0 => STARTING,
        SentState::Queued => WAITS_FOR_DEVICE,
        SentState::Delivered => WAITS_FOR_ANSWER,
        SentState::Accepted if files => accepted(&offer, done, going),
        SentState::Accepted => 3,
        SentState::Rejected => 4,
        SentState::Expired => 5,
        SentState::Failed => 6,
        SentState::Done => 11,
        SentState::Stopped => 12,
    };
    let on_its_way = files && s.state == SentState::Accepted && state != NOT_SAVED;
    let bytes = |n| format::bytes(n, f.decimal);
    let speed = going.stats.map_or(0, |g| g.speed);
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let progress = (done as f64 / offer.size.max(1) as f64) as f32;
    SentRow {
        id: i32::try_from(s.id).unwrap_or(-1),
        title: s.title.as_str().into(),
        more: if files {
            i32::try_from(offer.files.saturating_sub(1)).unwrap_or(i32::MAX)
        } else {
            0
        },
        device: s.device_name.as_str().into(),
        when: if on_its_way {
            SharedString::new()
        } else {
            when(s.created_at, t.now, t.names, t.texts).into()
        },
        state,
        amount: if on_its_way && state != STARTING {
            format!("{} / {}", bytes(done), bytes(offer.size)).into()
        } else if files {
            bytes(offer.size).into()
        } else {
            SharedString::new()
        },
        speed: if state == RUNNING {
            format::speed(speed, f.bits, f.decimal).into()
        } else {
            SharedString::new()
        },
        left: if state == RUNNING && speed > 0 {
            format::duration((offer.size - done) / speed, f.units).into()
        } else {
            SharedString::new()
        },
        progress: if on_its_way { progress } else { -1.0 },
        can_cancel: state == WAITS_FOR_DEVICE || files && state == WAITS_FOR_ANSWER,
        can_stop: on_its_way,
        can_repeat: files && (s.state == SentState::Failed || state == NOT_SAVED),
        error: s.error.as_deref().unwrap_or_default().into(),
    }
}

impl Presenter {
    pub(super) fn paint_sent(&self, w: &AppWindow, names: &Names, now: i64) {
        let t = RowTexts {
            texts: &texts(),
            names,
            now,
        };
        let all = self.service.sent();
        let rows = self.with_formats(|f| {
            let s = self.state.borrow();
            all.iter()
                .map(|r| {
                    let going = Going {
                        stats: s.sending.get(&r.id).copied(),
                        held: r.offer.is_some()
                            && r.state == SentState::Accepted
                            && self.service.sending_held(&r.device_id),
                    };
                    sent_row(r, going, &t, f)
                })
                .collect()
        });
        let st = w.global::<RequestsState>();
        keep_rows(&st.get_sent(), rows, |m| st.set_sent(m));
        self.paint_blocked(&st, &all);
    }

    /// Says when a device can't connect to this computer.
    fn paint_blocked(&self, st: &RequestsState<'_>, all: &[SentRequest]) {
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
            later(move |p| {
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
            let st = w.global::<RequestsState>();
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

    pub(super) fn sending_changed(&self, sending: BTreeMap<i64, SendingStats>) {
        self.state.borrow_mut().sending = sending;
        self.update_taskbar();
        self.paint_status_line();
        self.repaint_sent();
    }

    /// Paints the files being sent again while they are on screen.
    pub(super) fn repaint_sent(&self) {
        if super::desktop::unseen() {
            return;
        }
        if let Some(w) = self.window().filter(|w| w.get_section() == 4) {
            self.paint_sent(&w, &Names::new(&texts()), now_ms());
        }
    }

    pub(super) fn retry_sent(&self, id: i32) {
        self.service.retry_sent(i64::from(id));
    }

    pub(super) fn cancel_sent(&self, id: i32) {
        self.service.cancel_sent(i64::from(id));
    }

    pub(super) fn stop_sent(&self, id: i32) {
        self.service.stop_sent(i64::from(id));
    }

    pub(super) fn send_again(&self, id: i32) {
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let id = i64::from(id);
            let device = service.sent().into_iter().find(|s| s.id == id).map(|s| s.device_id);
            if let Err(e) = service.send_again(id) {
                later(move |p| p.snack(&p.refused_text(&device.unwrap_or_default(), &e), SnackAction::None));
            }
        });
    }

    /// Shows what is being sent.
    pub(super) fn open_sending(&self) {
        if self.open_requests(None)
            && let Some(w) = self.window()
        {
            w.global::<RequestsState>().set_history(true);
            self.devices_changed();
        }
    }
}
