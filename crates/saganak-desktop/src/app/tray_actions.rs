//! The tray menu's entries and what they do, the live tooltip and quitting.

use saganak_domain::download::ResumeSupport;
use saganak_domain::format;
use saganak_i18n::texts;

use super::Presenter;
use crate::notifier::Subject;
use crate::os::tray;
use crate::tray_menu::{self, Command, DONE_KEYS, Item, LIMITS_KB, Labels, State};

impl Presenter {
    fn tray_labels(&self) -> Labels {
        let t = saganak_i18n::texts();
        let (decimal, bits, _) = self.formats();
        let requests = super::requests::waiting_count();
        Labels {
            requests: (requests > 0).then(|| t.get("tray_requests", &[&requests])),
            show: t.get("tray_show", &[]),
            add_from_clipboard: t.get("tray_add_from_clipboard", &[]),
            resume_all: t.get("tray_resume_all", &[]),
            pause_all: t.get("tray_pause_all", &[]),
            limit: t.get("tray_limit", &[]),
            limits: LIMITS_KB
                .iter()
                .map(|kb| {
                    if *kb == 0 {
                        t.get("tray_no_limit", &[])
                    } else {
                        format::speed(kb * 1024, bits, decimal)
                    }
                })
                .collect(),
            when_done: t.get("tray_when_done", &[]),
            when_done_actions: DONE_KEYS
                .iter()
                .map(|k| t.get(&format!("tray_done_{k}"), &[]))
                .collect(),
            mini: t.get("tray_mini", &[]),
            quit: t.get("tray_quit", &[]),
        }
    }

    pub(super) fn tray_items(&self) -> Vec<Item> {
        let state = {
            let s = self.settings.borrow();
            State {
                limit_kb: s.global_speed_limit / 1024,
                when_done: self.service.when_done(),
                mini: s.mini_window,
            }
        };
        tray_menu::items(&self.tray_labels(), &state)
    }

    pub(super) fn tray_command(&self, cmd: Command) {
        match cmd {
            Command::Show => self.show_window(),
            Command::Requests => {
                self.show_window();
                self.open_requests(None);
            }
            Command::AddFromClipboard => {
                self.show_window();
                if let Some(w) = self.window() {
                    w.invoke_paste_shortcut();
                }
            }
            Command::ResumeAll => self.service.resume_all(),
            Command::PauseAll => self.service.pause_all(false),
            Command::Limit(kb) => {
                self.service.update_settings(|s| s.global_speed_limit = kb * 1024);
            }
            Command::WhenDone(action) => {
                self.service.set_when_done(action);
                if let Some(w) = self.window() {
                    self.paint_when_done(&w);
                }
            }
            Command::Mini => {
                self.service.update_settings(|s| s.mini_window = !s.mini_window);
            }
            Command::Quit => self.quit_requested(),
        }
    }

    /// Running downloads that would start over if the app quit now.
    fn unresumable_running(&self) -> usize {
        self.state
            .borrow()
            .items
            .iter()
            .filter(|d| d.status.can_pause() && d.resume_support == ResumeSupport::NotSupported)
            .count()
    }

    /// Finished torrents being shared, which stop when the app quits.
    fn sharing_count(&self) -> usize {
        let s = self.state.borrow();
        s.items.iter().filter(|d| d.status.is_seeding()).count()
    }

    /// Quits, first asking when running downloads can't resume, torrents are being shared or files are being sent.
    pub(super) fn quit_requested(&self) {
        let count = self.unresumable_running();
        let sharing = self.sharing_count();
        let sending = self.state.borrow().sending.len();
        if count == 0 && sharing == 0 && sending == 0 {
            quit_now();
            return;
        }
        self.show_window();
        if let Some(w) = self.window() {
            w.set_quit_confirm(i32::try_from(count).unwrap_or(i32::MAX));
            w.set_quit_sending(i32::try_from(sending).unwrap_or(i32::MAX));
            w.set_quit_sharing(i32::try_from(sharing).unwrap_or(i32::MAX));
        }
    }

    /// A click on a notification: shows the window with the download it was about chosen and in view, or the
    /// requests.
    pub(super) fn open_notified(&self) {
        self.show_window();
        let id = match crate::notifier::last_notified() {
            Some(Subject::Download(id)) => id,
            Some(Subject::Requests) => {
                self.open_requests(None);
                return;
            }
            None => return,
        };
        let row = self.state.borrow().shown.get(&id).copied();
        let Some(row) = row else { return };
        self.select(|s, order| s.pick(order, id, super::Pick::Only));
        if let Some(w) = self.window() {
            w.invoke_ensure_row_visible(i32::try_from(row).unwrap_or(0));
        }
    }

    /// The close button with "close to tray" off or without a tray: quits, asking first like the tray's Quit.
    pub fn quit_from_close(&self) {
        self.quit_requested();
    }

    /// Without a tray a window that started hidden could never be reached.
    pub fn show_without_tray(&self) {
        if !super::desktop::shown() {
            self.show_window();
        }
    }

    /// The first time the window goes to the tray, says once that Sağanak keeps running there.
    pub(super) fn tray_hint_once() {
        if !tray::installed() {
            return;
        }
        let marker = crate::platform::data_dir().join("tray-hint-shown");
        if marker.exists() {
            return;
        }
        let _ = std::fs::write(&marker, b"");
        tray::notify("Sağanak", &texts().get("tray_hint", &[]));
    }
}

pub fn quit_now() {
    tray::remove();
    let _ = slint::quit_event_loop();
}

/// Whether the close button hides the window to the tray.
pub fn close_to_tray() -> bool {
    if !tray::installed() {
        return false;
    }
    let mut on = true;
    super::with_presenter(|p| on = p.settings.borrow().close_to_tray);
    on
}

/// The tray icon's tooltip, the same summary as the status bar.
pub fn paint_tray_tooltip(summary: &str) {
    tray::set_tooltip(&format!("Sağanak\n{summary}"));
}
