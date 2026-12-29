//! The window of the settings: made when they are opened, let go when they are closed.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use saganak_store::Database;
use slint::winit_030::winit::event::WindowEvent;
use slint::{ComponentHandle, Global};

use super::desktop::{rescale, when_ready};
use super::settings_page::cat;
use super::window_places::raise;
use super::{Presenter, later};
use crate::add_window::Rect;
use crate::window_state::{self, Placement, SETTINGS, put_back};
use crate::{DeviceStage, DevicesState, ExtensionState, LanguageState, SettingsJump, SettingsState, SettingsWindow};

#[derive(Default)]
struct Open {
    window: Option<SettingsWindow>,
    placement: Option<Placement>,
    db: Option<Arc<Database>>,
}

thread_local! {
    static OPEN: RefCell<Open> = RefCell::default();
}

/// Where the window's place is kept between runs.
pub fn use_database(db: Arc<Database>) {
    OPEN.with_borrow_mut(|o| o.db = Some(db));
}

macro_rules! copy_all {
    ($from:ident, $to:ident, $($get:ident $set:ident),* $(,)?) => {
        $($to.$set($from.$get());)*
    };
}

/// Copies what has to outlive the window: where the settings were left and what is still under way.
pub fn carry(from: &SettingsState<'_>, to: &SettingsState<'_>) {
    copy_all!(
        from,
        to,
        get_category set_category,
        get_page_scroll set_page_scroll,
        get_page_scroll_of set_page_scroll_of,
        get_list_scroll set_list_scroll,
        get_search_text set_search_text,
        get_search_results set_search_results,
        get_search_fuzzy set_search_fuzzy,
        get_search_opened set_search_opened,
        get_search_current set_search_current,
        get_ytdlp_advanced set_ytdlp_advanced,
        get_update_status set_update_status,
        get_backup_message set_backup_message,
        get_connection_testing set_connection_testing,
        get_connection_test_ok set_connection_test_ok,
        get_connection_test set_connection_test,
        get_firewall_rule set_firewall_rule,
        get_firewall_working set_firewall_working,
        get_remote_address set_remote_address,
        get_ytdlp_source set_ytdlp_source,
        get_ytdlp_version set_ytdlp_version,
        get_ytdlp_path set_ytdlp_path,
        get_ytdlp_checked set_ytdlp_checked,
        get_ytdlp_latest set_ytdlp_latest,
        get_ytdlp_previous set_ytdlp_previous,
        get_ytdlp_warning set_ytdlp_warning,
        get_ytdlp_busy set_ytdlp_busy,
        get_ytdlp_progress set_ytdlp_progress,
        get_ytdlp_message set_ytdlp_message,
        get_ytdlp_versions set_ytdlp_versions,
        get_ytdlp_downgrade set_ytdlp_downgrade,
        get_ytdlp_disk set_ytdlp_disk,
        get_node_source set_node_source,
        get_node_version set_node_version,
        get_node_busy set_node_busy,
        get_node_message set_node_message,
    );
}

impl Presenter {
    /// The settings window while it is open.
    #[allow(clippy::unused_self)]
    pub(super) fn settings_window(&self) -> Option<SettingsWindow> {
        OPEN.with_borrow(|o| o.window.as_ref().map(ComponentHandle::clone_strong))
    }

    /// Changes the state of the open settings, or the copy they start from the next time.
    pub(super) fn with_settings(&self, change: impl FnOnce(&SettingsState<'_>)) {
        if let Some(w) = self.settings_window() {
            change(&SettingsState::get(&w));
        } else if let Some(main) = self.window() {
            change(&SettingsState::get(&main));
        }
    }

    /// Opens the settings where they were left, or at `category`; an open window comes to the front.
    pub(super) fn open_settings(self: &Rc<Self>, category: Option<i32>) {
        if let Some(w) = self.settings_window() {
            if let Some(category) = category.filter(|_| !w.get_boxed()) {
                SettingsJump::get(&w).invoke_open(category, "".into(), "".into());
            }
            raise(w.window());
            return;
        }
        let Some(main) = self.window() else { return };
        let Ok(w) = SettingsWindow::new() else { return };
        self.connect_settings_window(&w);
        self.dress_settings_window(&w);
        carry(&SettingsState::get(&main), &SettingsState::get(&w));
        OPEN.with_borrow_mut(|o| o.window = Some(w.clone_strong()));
        self.show_settings();
        self.devices_changed();
        self.refresh_extension_rows();
        if let Some(category) = category {
            SettingsJump::get(&w).invoke_open(category, "".into(), "".into());
        } else {
            self.settings_category_opened(SettingsState::get(&w).get_category());
        }
        w.set_ready(true);
        self.show_settings_window(&w);
        if SettingsState::get(&w).get_category() == cat::REMOTE {
            self.devices_page(true);
        }
    }

    fn show_settings_window(&self, w: &SettingsWindow) {
        let placement = OPEN
            .with_borrow(|o| o.db.clone())
            .map(|db| Placement::load(db, SETTINGS));
        let restored = placement.as_ref().is_some_and(|p| p.restore(w.window()));
        if !restored {
            let (size, place) = self.first_place(Self::settings_first(w), Self::settings_least(w), self.main_rect());
            w.window().set_size(size);
            if let Some(place) = place {
                w.window().set_position(place);
            }
        }
        let _ = w.show();
        if let Some(p) = &placement {
            p.maximize(w.window());
        }
        OPEN.with_borrow_mut(|o| o.placement = placement);
        when_ready(w, |p, w| rescale(w.window(), p.factor_of(w.window()), false));
        self.paint_title_bars();
        raise(w.window());
    }

    /// Forgets where the window was, open or not.
    pub(super) fn forget_settings_place() {
        OPEN.with_borrow(|o| {
            if let Some(p) = &o.placement {
                p.forget();
            } else if let Some(db) = &o.db {
                Placement::load(Arc::clone(db), SETTINGS).forget();
            }
        });
    }

    /// Gives the open window its first size and place, in front of the others.
    pub(super) fn put_back_settings_window(&self, over: Option<Rect>) {
        let Some(w) = self.settings_window() else { return };
        let (size, place) = self.first_place(Self::settings_first(&w), Self::settings_least(&w), over);
        put_back(w.window(), size, place);
        raise(w.window());
    }

    pub(super) fn settings_first(w: &SettingsWindow) -> (f32, f32) {
        (w.get_first_width(), w.get_first_height())
    }

    pub(super) fn settings_least(w: &SettingsWindow) -> (f32, f32) {
        (w.get_least_width(), w.get_least_height())
    }

    fn dress_settings_window(&self, w: &SettingsWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
    }

    /// Follows the settings and the language while it is open.
    pub(super) fn repaint_settings_window(&self) {
        if let Some(w) = self.settings_window() {
            self.dress_settings_window(&w);
        }
    }

    /// Closes the window once a field that was being typed in has given what it holds.
    fn leave_settings(&self) {
        let Some(w) = self.settings_window() else { return };
        w.invoke_restore_focus();
        slint::Timer::single_shot(Duration::from_millis(32), || {
            super::with_presenter(|p| p.close_settings());
        });
    }

    /// Closes the window at once; what is under way goes on.
    pub(super) fn close_settings(&self) {
        let Some(w) = self.settings_window() else { return };
        self.remember_settings_window();
        if DevicesState::get(&w).get_stage() != DeviceStage::None {
            self.close_device_dialog();
        }
        if SettingsState::get(&w).get_category() == cat::REMOTE {
            self.devices_page(false);
        }
        if let Some(main) = self.window() {
            carry(&SettingsState::get(&w), &SettingsState::get(&main));
        }
        OPEN.with_borrow_mut(|o| {
            o.window = None;
            o.placement = None;
        });
        let _ = w.hide();
        // This may run in one of its own callbacks.
        slint::Timer::single_shot(Duration::ZERO, move || drop(w));
    }

    /// Keeps the window's place for the next time.
    pub fn remember_settings_window(&self) {
        let Some(w) = self.settings_window() else { return };
        OPEN.with_borrow(|o| {
            if let Some(p) = &o.placement {
                p.remember(w.window());
            }
        });
    }

    /// Whether somebody is answering a question of the settings now.
    pub(super) fn settings_asking(&self) -> bool {
        self.settings_window()
            .is_some_and(|w| w.get_boxed() && crate::os::is_active(w.window()))
    }

    fn connect_settings_window(self: &Rc<Self>, w: &SettingsWindow) {
        let on = &self.on();
        crate::menu_keys::install(&w.global());
        window_state::watch(w, |event| {
            if matches!(event, WindowEvent::Focused(true)) {
                later(|p| p.renew_system_facts());
            }
            false
        });
        Self::connect_settings(&SettingsState::get(w), on);
        Self::connect_settings_tools(&SettingsState::get(w), on);
        Self::connect_devices(&DevicesState::get(w), on);
        Self::connect_languages(&LanguageState::get(w), on);
        Self::connect_extension(&ExtensionState::get(w), on);
        w.on_devices_shown_changed(|shown| super::with_presenter(|p| p.devices_page(shown)));
        w.on_window_key(|action| super::with_presenter(|p| p.window_key(&action)));
        #[cfg(windows)]
        w.on_firewall_answer(|allow| super::with_presenter(|p| p.answer_device_firewall(allow)));
        w.on_cancelled(|| super::with_presenter(|p| p.leave_settings()));
        w.window().on_close_requested(|| {
            later(|p| p.leave_settings());
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
}
