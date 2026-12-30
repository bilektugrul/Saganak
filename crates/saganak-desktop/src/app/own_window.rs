//! The windows beside the main one that are made when they are opened and let go when they are closed.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use saganak_store::Database;
use slint::{ComponentHandle, Global};

use super::desktop::{minimized, rescale, when_ready};
use super::window_places::raise;
use super::{Presenter, later};
use crate::add_window::Rect;
use crate::window_state::{self, Placement, SETTINGS, STATS, put_back};
use crate::{MenuKeys, SettingsWindow, ShareWindow, StatsWindow, UpdateWindow};

pub(super) struct Slot<W> {
    window: Option<W>,
    placement: Option<Placement>,
    /// Something wasn't painted while nobody could see the window.
    missed: bool,
}

impl<W> Default for Slot<W> {
    fn default() -> Self {
        Self {
            window: None,
            placement: None,
            missed: false,
        }
    }
}

#[derive(Default)]
pub(super) struct Windows {
    db: Option<Arc<Database>>,
    settings: Slot<SettingsWindow>,
    stats: Slot<StatsWindow>,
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

/// A page of the main window that went to a window of its own.
pub(super) trait Follows: Kept {
    /// A new window with everything connected; none when the system can't make one.
    fn make(p: &Rc<Presenter>) -> Option<Self>;
    /// Loads what it shows again.
    fn renew(&self, p: &Presenter);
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

kept!(StatsWindow, stats, Some(STATS), {
    fn dress(&self, p: &Presenter) {
        p.dress_stats_window(self);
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
            missed: false,
        };
    });
}

/// Whether nobody sees the window, so painting it can wait; `caught_up` makes up for it when it is open.
pub(super) fn unseen<W: Kept>() -> bool {
    let Some(w) = own::<W>() else { return true };
    let unseen = !w.surface().is_visible() || minimized(w.surface());
    if unseen {
        with_slot::<W, _>(|s| s.missed = true);
    }
    unseen
}

/// Follows the system's events of a window, which paints what it left out once it can be seen again.
pub(super) fn follow<W>(w: &W)
where
    W: Follows,
    for<'a> MenuKeys<'a>: Global<'a, W>,
{
    window_state::watch(w, |event| {
        if window_state::shows_again(event) {
            later(|p| p.caught_up::<W>());
        }
        false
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
    one::<StatsWindow>();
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
    add::<StatsWindow>(&mut list);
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
        forget::<StatsWindow>(all);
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
    one::<StatsWindow>();
}

impl Presenter {
    /// Shows the window; an open one comes to the front.
    pub(super) fn show_own<W: Follows>(self: &Rc<Self>) {
        if let Some(w) = own::<W>() {
            raise(w.surface());
            return;
        }
        let Some(w) = W::make(self) else { return };
        w.dress(self);
        keep(&w);
        self.put_on_screen(&w);
        w.renew(self);
    }

    /// Paints what was left out while nobody could see the window.
    fn caught_up<W: Follows>(&self) {
        let missed = with_slot::<W, _>(|s| s.missed);
        if missed && !unseen::<W>() {
            with_slot::<W, _>(|s| s.missed = false);
            if let Some(w) = own::<W>() {
                w.renew(self);
            }
        }
    }

    /// Shows a window where it was the last time, or over the main one.
    pub(super) fn put_on_screen<W: Kept>(&self, w: &W) {
        let placement = with_slot::<W, _>(|s| s.placement.clone());
        let restored = placement.as_ref().is_some_and(|p| p.restore(w.surface()));
        if !restored {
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
