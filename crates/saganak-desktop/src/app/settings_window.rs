//! The window of the settings: made when they are opened, let go when they are closed.

use std::rc::Rc;
use std::time::Duration;

use slint::winit_030::winit::event::WindowEvent;
use slint::{ComponentHandle, Global};

use super::own_window::{Follows, Landing, keep, let_go, own};
use super::settings_page::cat;
use super::{Presenter, later};
use crate::window_state;
use crate::{
    DeviceStage, DevicesState, ExtensionState, ImportState, LanguageState, SettingsJump, SettingsState, SettingsWindow,
};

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

impl Follows for SettingsWindow {
    fn renew(&self, p: &Presenter) {
        if SettingsState::get(self).get_category() == cat::REMOTE {
            p.devices_page(true);
        }
        p.renew_system_facts();
    }

    fn leave_questions(&self) {
        self.invoke_leave_questions();
    }
}

impl Presenter {
    /// The settings window while it is open.
    #[allow(clippy::unused_self)]
    pub(super) fn settings_window(&self) -> Option<SettingsWindow> {
        own()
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
        if let Some(w) = self.show_open::<SettingsWindow>(true) {
            if let Some(category) = category.filter(|_| !w.get_boxed()) {
                SettingsJump::get(&w).invoke_open(category, "".into(), "".into());
            }
            return;
        }
        let Some(main) = self.window() else { return };
        let Ok(w) = SettingsWindow::new() else { return };
        self.connect_settings_window(&w);
        self.dress_settings_window(&w);
        carry(&SettingsState::get(&main), &SettingsState::get(&w));
        keep(&w);
        self.show_settings();
        self.devices_changed();
        self.refresh_extension_rows();
        if let Some(category) = category {
            SettingsJump::get(&w).invoke_open(category, "".into(), "".into());
        } else {
            self.settings_category_opened(SettingsState::get(&w).get_category());
        }
        w.set_ready(true);
        self.put_on_screen(&w, Landing::Front);
        if SettingsState::get(&w).get_category() == cat::REMOTE {
            self.devices_page(true);
        }
    }

    pub(super) fn dress_settings_window(&self, w: &SettingsWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
    }

    /// Closes the window once a field that was being typed in has given what it holds.
    fn leave_settings(&self) {
        let Some(w) = self.settings_window() else { return };
        w.invoke_restore_focus();
        slint::Timer::single_shot(Duration::from_millis(32), || {
            super::with_presenter(|p| p.close_settings());
        });
    }

    /// Ends what goes on only while somebody has the settings open.
    pub(super) fn rest_settings(&self) {
        let Some(w) = self.settings_window().filter(|w| w.window().is_visible()) else {
            return;
        };
        w.invoke_restore_focus();
        if DevicesState::get(&w).get_stage() != DeviceStage::None {
            self.close_device_dialog();
        }
        if SettingsState::get(&w).get_category() == cat::REMOTE {
            self.devices_page(false);
        }
    }

    /// Closes the window at once; what is under way goes on.
    fn close_settings(&self) {
        let Some(w) = self.settings_window() else { return };
        self.rest_settings();
        super::import_page::forget();
        if let Some(main) = self.window() {
            carry(&SettingsState::get(&w), &SettingsState::get(&main));
        }
        let_go(w);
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
        Self::connect_import(&ImportState::get(w), on);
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
