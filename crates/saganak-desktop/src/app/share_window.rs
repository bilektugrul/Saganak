//! The window that sends files to paired devices, with the settings that matter for it: made when it is opened, let go
//! when it is closed.

use std::rc::Rc;

use saganak_domain::settings::Settings;
use slint::ComponentHandle;

use super::desktop::when_ready;
use super::own_window::{keep, let_go, own};
use super::settings_page::{cat, kb_text};
use super::window_places::raise;
use super::{Presenter, later};
use crate::window_state;
use crate::{SendFilesState, ShareWindow};

pub fn fill(st: &SendFilesState<'_>, s: &Settings) {
    st.set_receive_links(s.receive_links);
    st.set_accept_files(s.accept_files);
    st.set_local_send_limit(kb_text(s.local_send_limit).into());
    st.set_local_receive_limit(kb_text(s.local_receive_limit).into());
}

impl Presenter {
    /// The window while it is open.
    #[allow(clippy::unused_self)]
    pub(super) fn share_window(&self) -> Option<ShareWindow> {
        own()
    }

    /// Opens the window over the main one, or brings it to the front when it is open.
    pub(super) fn show_share(self: &Rc<Self>) {
        if let Some(w) = self.share_window() {
            raise(w.window());
            return;
        }
        let Ok(w) = ShareWindow::new() else { return };
        self.connect_share_window(&w);
        self.dress_share_window(&w);
        keep(&w);
        self.start_sending_anew();
        self.put_on_screen(&w);
        when_ready(&w, |p, w| {
            p.paint_title_bars();
            raise(w.window());
        });
    }

    /// Opens the window and asks which files to send.
    pub(super) fn choose_files_to_send(self: &Rc<Self>) {
        self.show_share();
        if let Some(w) = self.share_window() {
            when_ready(&w, |p, _| p.add_files_to_send());
        }
    }

    fn connect_share_window(self: &Rc<Self>, w: &ShareWindow) {
        crate::menu_keys::install(&w.global());
        window_state::watch(w, |_| false);
        let st = w.global::<SendFilesState>();
        st.set_drops(cfg!(windows));
        Self::connect_send_files(&st, &self.on());
        w.on_window_key(|action| super::with_presenter(|p| p.window_key(&action)));
        w.on_cancelled(|| super::with_presenter(|p| p.close_share()));
        w.window().on_close_requested(|| {
            later(|p| p.close_share());
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// Pairs another device, which the settings do.
    pub(super) fn add_device_to_share(self: &Rc<Self>) {
        self.open_settings(Some(cat::REMOTE));
        if self.settings_window().is_some_and(|w| !w.get_boxed()) {
            self.find_devices();
        }
    }

    pub(super) fn show_shared(&self) {
        self.show_window();
        self.open_sending();
    }

    /// Closes the window; files on their way go on.
    pub(super) fn close_share(&self) {
        let Some(w) = self.share_window() else { return };
        Self::forget_files_to_send();
        let_go(w);
    }

    pub(super) fn dress_share_window(&self, w: &ShareWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
        fill(&w.global(), &self.settings.borrow());
    }
}
