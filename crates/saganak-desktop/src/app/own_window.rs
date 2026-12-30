//! The windows beside the main one that are made when they are opened and let go when they are closed.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use saganak_store::Database;
use slint::ComponentHandle;

use super::Presenter;
use super::desktop::{rescale, when_ready};
use super::window_places::raise;
use crate::add_window::Rect;
use crate::window_state::{Placement, SETTINGS, put_back};
use crate::{SettingsWindow, ShareWindow, UpdateWindow};

pub(super) struct Slot<W> {
    window: Option<W>,
    placement: Option<Placement>,
}

impl<W> Default for Slot<W> {
    fn default() -> Self {
        Self {
            window: None,
            placement: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Windows {
    db: Option<Arc<Database>>,
    settings: Slot<SettingsWindow>,
    share: Slot<ShareWindow>,
    update: Slot<UpdateWindow>,
}

thread_local! {
    /// Never borrowed while Slint is called, which may come back here.
    static WINDOWS: RefCell<Windows> = RefCell::default();
}

/// What every such window can do, whichever it is.
pub(super) trait Frame {
    fn surface(&self) -> &slint::Window;
    fn first(&self) -> (f32, f32);
    fn least(&self) -> (f32, f32);
    /// Gives it the look, the language and the settings of now.
    fn dress(&self, p: &Presenter);
    /// Does what needs the system's own window.
    fn ready(&self) {}
}

pub(super) trait Kept: Frame + ComponentHandle + Sized + 'static {
    /// Where its place is kept between runs; none for a window that always opens over the main one.
    const KEY: Option<&'static str>;
    fn slot(all: &mut Windows) -> &mut Slot<Self>;
}

macro_rules! kept {
    ($window:ident, $slot:ident, $key:expr, { $($more:tt)* }) => {
        impl Frame for $window {
            fn surface(&self) -> &slint::Window {
                self.window()
            }

            fn first(&self) -> (f32, f32) {
                (self.get_first_width(), self.get_first_height())
            }

            fn least(&self) -> (f32, f32) {
                (self.get_least_width(), self.get_least_height())
            }

            $($more)*
        }

        impl Kept for $window {
            const KEY: Option<&'static str> = $key;

            fn slot(all: &mut Windows) -> &mut Slot<Self> {
                &mut all.$slot
            }
        }
    };
}

kept!(SettingsWindow, settings, Some(SETTINGS), {
    fn dress(&self, p: &Presenter) {
        p.dress_settings_window(self);
    }
});

kept!(ShareWindow, share, None, {
    fn dress(&self, p: &Presenter) {
        p.dress_share_window(self);
    }

    #[cfg(windows)]
    fn ready(&self) {
        if let Some(hwnd) = crate::os::hwnd(self.window()) {
            super::desktop::install_share_drop(self, hwnd);
        }
    }
});

kept!(UpdateWindow, update, None, {
    fn dress(&self, p: &Presenter) {
        p.dress_update_window(self);
    }
});

/// Where the places of the windows are kept between runs.
pub fn use_database(db: Arc<Database>) {
    WINDOWS.with_borrow_mut(|all| all.db = Some(db));
}

fn with_slot<W: Kept, R>(f: impl FnOnce(&mut Slot<W>) -> R) -> R {
    WINDOWS.with_borrow_mut(|all| f(W::slot(all)))
}

/// The window while it is open.
pub(super) fn own<W: Kept>() -> Option<W> {
    with_slot::<W, _>(|s| s.window.as_ref().map(ComponentHandle::clone_strong))
}

/// Takes a new window, and what is known of its place.
pub(super) fn keep<W: Kept>(w: &W) {
    WINDOWS.with_borrow_mut(|all| {
        let placement = W::KEY.zip(all.db.clone()).map(|(key, db)| Placement::load(db, key));
        *W::slot(all) = Slot {
            window: Some(w.clone_strong()),
            placement,
        };
    });
}

/// Keeps the window's place for the next time.
fn remember<W: Kept>(w: &W) {
    if let Some(p) = with_slot::<W, _>(|s| s.placement.clone()) {
        p.remember(w.surface());
    }
}

/// Keeps the places of the open windows, when the app quits.
pub fn remember_all() {
    fn one<W: Kept>() {
        if let Some(w) = own::<W>() {
            remember(&w);
        }
    }
    one::<SettingsWindow>();
}

/// Closes the window at once.
pub(super) fn let_go<W: Kept>(w: W) {
    remember(&w);
    with_slot::<W, _>(|s| *s = Slot::default());
    let _ = w.hide();
    // This may run in one of its own callbacks.
    slint::Timer::single_shot(Duration::ZERO, move || drop(w));
}

/// Every one of them that is open.
pub(super) fn open_ones() -> Vec<Box<dyn Frame>> {
    fn add<W: Kept>(list: &mut Vec<Box<dyn Frame>>) {
        if let Some(w) = own::<W>() {
            list.push(Box::new(w));
        }
    }
    let mut list = Vec::new();
    add::<SettingsWindow>(&mut list);
    add::<ShareWindow>(&mut list);
    add::<UpdateWindow>(&mut list);
    list
}

/// Forgets where the windows were, open or not.
pub(super) fn forget_places() {
    fn forget<W: Kept>(all: &mut Windows) {
        let Some(key) = W::KEY else { return };
        if let Some(p) = &W::slot(all).placement {
            p.forget();
        } else if let Some(db) = &all.db {
            Placement::load(Arc::clone(db), key).forget();
        }
    }
    WINDOWS.with_borrow_mut(|all| {
        forget::<SettingsWindow>(all);
    });
}

/// Notes the window's size and place while none are kept.
fn note_first<W: Kept>(w: &W) {
    if let Some(p) = with_slot::<W, _>(|s| s.placement.clone()) {
        p.note_first(w.surface());
    }
}

/// Notes the first size and place of the open windows again, once they are forgotten.
pub(super) fn note_first_places() {
    fn one<W: Kept>() {
        if let Some(w) = own::<W>() {
            note_first(&w);
        }
    }
    one::<SettingsWindow>();
}

impl Presenter {
    /// Shows a window where it was the last time, or over the main one.
    pub(super) fn put_on_screen<W: Kept>(&self, w: &W) {
        let placement = with_slot::<W, _>(|s| s.placement.clone());
        if !placement.as_ref().is_some_and(|p| p.restore(w.surface())) {
            let (size, place) = self.first_place(w.first(), w.least(), self.main_rect());
            w.surface().set_size(size);
            if let Some(place) = place {
                w.surface().set_position(place);
            }
        }
        let _ = w.show();
        if let Some(p) = &placement {
            p.maximize(w.surface());
        }
        when_ready(w, |p, w| p.own_ready(w));
    }

    /// Does what needs the system's own window, which `show` only asks for.
    fn own_ready<W: Kept>(&self, w: &W) {
        rescale(w.surface(), self.factor_of(w.surface()), false);
        note_first(w);
        w.ready();
        self.paint_title_bars();
        raise(w.surface());
    }

    /// The open ones follow the settings and the language.
    pub(super) fn dress_windows(&self) {
        for w in open_ones() {
            w.dress(self);
        }
    }

    /// Gives the open ones their first size and place, in front of the others.
    pub(super) fn put_own_windows_back(&self, over: Option<Rect>) {
        for w in open_ones() {
            let (size, place) = self.first_place(w.first(), w.least(), over);
            put_back(w.surface(), size, place);
            raise(w.surface());
        }
    }
}
