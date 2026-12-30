//! Takes every window back to the size and place of the first run.

use std::cell::RefCell;
use std::time::Duration;

use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;
#[cfg(not(windows))]
use slint::winit_030::winit::window::Window;

use super::{Presenter, add_window, own_window};
use crate::add_window::Rect;
use crate::window_state::{Placement, put_back};

thread_local! {
    static MAIN: RefCell<Option<Placement>> = const { RefCell::new(None) };
}

/// Takes what keeps the main window's place.
pub fn use_placement(placement: Placement) {
    MAIN.set(Some(placement));
}

pub(super) fn placement() -> Option<Placement> {
    MAIN.with_borrow(Clone::clone)
}

/// Notes the main window's size and place while none are kept.
pub(super) fn note_first(w: &crate::AppWindow) {
    if let Some(p) = placement() {
        p.note_first(w.window());
    }
}

/// Brings an open window to the front.
pub(super) fn raise(window: &slint::Window) {
    if window.is_minimized() {
        window.set_minimized(false);
    }
    #[cfg(windows)]
    if let Some(hwnd) = crate::os::hwnd(window) {
        crate::os::raise(hwnd);
    }
    #[cfg(not(windows))]
    let _ = window.with_winit_window(Window::focus_window);
}

impl Presenter {
    /// Where the system's window is gone after hiding, tells the next one where to open: a maximized or minimized one
    /// would otherwise leave its size or place behind.
    pub(super) fn place_next_window(&self, w: &crate::AppWindow) {
        if w.window().has_winit_window() {
            return;
        }
        w.window().set_minimized(false);
        w.window().set_maximized(false);
        if !placement().is_some_and(|p| p.restore(w.window())) {
            self.put_back_main_window();
        }
    }

    /// Forgets the kept sizes and places and moves the open windows back at once.
    pub(super) fn reset_window_places(&self) {
        if let Some(p) = placement() {
            p.forget();
        }
        own_window::forget_places();
        add_window::forget_sizes();
        self.reopen_mini();
        self.put_back_windows();
        // A window that came from a screen with another scale is resized by the system after its move.
        slint::Timer::single_shot(Duration::from_millis(100), || {
            super::with_presenter(|p| {
                p.put_back_windows();
                if let Some(w) = p.window() {
                    note_first(&w);
                }
                own_window::note_first_places();
            });
        });
    }

    fn put_back_windows(&self) {
        self.apply_ui_scale();
        let over = self.put_back_main_window();
        if let Some(w) = self.adding.window().filter(|w| w.window().is_visible()) {
            add_window::put_back_add_window(&w, over, self.factor_over(over));
        }
        self.put_own_windows_back(over);
    }

    /// Returns where the main window is now, unless it is hidden; the window itself still tells its old place.
    fn put_back_main_window(&self) -> Option<Rect> {
        let w = self.window()?;
        let first = (w.get_first_width(), w.get_first_height());
        let least = (w.get_least_width(), w.get_least_height());
        let (size, place) = self.first_place(first, least, None);
        put_back(w.window(), size, place);
        let place = place.filter(|_| w.window().is_visible())?;
        Some(Rect {
            x: place.x,
            y: place.y,
            width: i32::try_from(size.width).ok()?,
            height: i32::try_from(size.height).ok()?,
        })
    }
}
