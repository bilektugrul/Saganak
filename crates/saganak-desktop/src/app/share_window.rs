//! The window that sends files to paired devices, with the settings that matter for it: made when it is opened, let go
//! when it is closed.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use saganak_domain::settings::Settings;
use slint::ComponentHandle;

use super::desktop::{rescale, when_ready};
use super::settings_page::{cat, kb_text};
use super::window_places::raise;
use super::{Presenter, later};
use crate::add_window::Rect;
use crate::window_state::{self, put_back};
use crate::{SendFilesState, ShareWindow};

thread_local! {
    static OPEN: RefCell<Option<ShareWindow>> = const { RefCell::new(None) };
}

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
        OPEN.with_borrow(|w| w.as_ref().map(ComponentHandle::clone_strong))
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
        OPEN.set(Some(w.clone_strong()));
        self.start_sending_anew();
        let (size, place) = self.first_place(first(&w), least(&w), self.main_rect());
        w.window().set_size(size);
        if let Some(place) = place {
            w.window().set_position(place);
        }
        let _ = w.show();
        when_ready(&w, |p, w| {
            rescale(w.window(), p.factor_of(w.window()), false);
            #[cfg(windows)]
            if let Some(hwnd) = crate::os::hwnd(w.window()) {
                super::desktop::install_share_drop(w, hwnd);
            }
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
        OPEN.set(None);
        Self::forget_files_to_send();
        let _ = w.hide();
        // This may run in one of its own callbacks.
        slint::Timer::single_shot(Duration::ZERO, move || drop(w));
    }

    fn dress_share_window(&self, w: &ShareWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
        fill(&w.global(), &self.settings.borrow());
    }

    /// Follows the settings and the language while it is open.
    pub(super) fn repaint_share_window(&self) {
        if let Some(w) = self.share_window() {
            self.dress_share_window(&w);
        }
    }

    /// Gives the open window its first size and place, in front of the others.
    pub(super) fn put_back_share_window(&self, over: Option<Rect>) {
        let Some(w) = self.share_window() else { return };
        let (size, place) = self.first_place(first(&w), least(&w), over);
        put_back(w.window(), size, place);
        raise(w.window());
    }
}

fn first(w: &ShareWindow) -> (f32, f32) {
    (w.get_first_width(), w.get_first_height())
}

fn least(w: &ShareWindow) -> (f32, f32) {
    (w.get_least_width(), w.get_least_height())
}
