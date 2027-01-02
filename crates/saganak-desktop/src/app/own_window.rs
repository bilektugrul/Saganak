//! The windows beside the main one that are made when they are opened and let go when they are closed.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use saganak_store::Database;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Global};

use super::desktop::{minimized, rescale, when_ready};
use super::window_places::raise;
use super::{Presenter, later};
use crate::add_window::Rect;
use crate::window_state::{self, IMPORT, LOGS, Placement, REQUESTS, SETTINGS, STATS, WindowState, put_back};
use crate::{
    ImportWindow, LogsWindow, MenuKeys, RequestsWindow, SettingsWindow, ShareWindow, StatsWindow, UpdateWindow,
};

/// Whether a window goes with the main one to the tray and back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stay {
    #[default]
    Open,
    /// It waits in the tray for the main window.
    Away { small: bool },
    /// It is shown alone for a while and goes back to the tray then.
    Visiting,
}

impl Stay {
    /// Somebody opened the window, or it is shown because something came for it.
    const fn shown(self, asked: bool) -> Self {
        match self {
            Self::Away { .. } | Self::Visiting if !asked => Self::Visiting,
            _ => Self::Open,
        }
    }
}

/// Where a window comes up among the others.
#[derive(Clone, Copy)]
pub(super) enum Landing {
    Front,
    /// Behind the main window, which is shown with it.
    Behind,
    Minimized,
}

pub(super) struct Slot<W> {
    window: Option<W>,
    placement: Option<Placement>,
    /// Where a window without a kept place was when it went to the tray.
    left: Option<WindowState>,
    /// Something wasn't painted while nobody could see the window.
    missed: bool,
    stay: Stay,
}

impl<W> Default for Slot<W> {
    fn default() -> Self {
        Self {
            window: None,
            placement: None,
            left: None,
            missed: false,
            stay: Stay::Open,
        }
    }
}

#[derive(Default)]
pub(super) struct Windows {
    db: Option<Arc<Database>>,
    settings: Slot<SettingsWindow>,
    stats: Slot<StatsWindow>,
    logs: Slot<LogsWindow>,
    requests: Slot<RequestsWindow>,
    import: Slot<ImportWindow>,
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

/// A window that goes to the tray with the main one and comes back with it.
pub(super) trait Follows: Kept {
    /// Loads what it shows again.
    fn renew(&self, _p: &Presenter) {}
    /// Answers every open question with no and closes the menus.
    fn leave_questions(&self) {}
}

/// A page of the main window that went to a window of its own.
pub(super) trait Made: Follows {
    /// A new window with everything connected; none when the system can't make one.
    fn make(p: &Rc<Presenter>) -> Option<Self>;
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

kept!(LogsWindow, logs, Some(LOGS), {
    fn dress(&self, p: &Presenter) {
        p.dress_logs_window(self);
    }
});

kept!(RequestsWindow, requests, Some(REQUESTS), {
    fn dress(&self, p: &Presenter) {
        p.dress_requests_window(self);
    }
});

kept!(ImportWindow, import, Some(IMPORT), {
    fn dress(&self, p: &Presenter) {
        p.dress_import_window(self);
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
            ..Slot::default()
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
    let (placement, left) = with_slot::<W, _>(|s| (s.placement.clone(), s.left));
    if let Some(p) = placement {
        p.remember(w.surface());
    } else if w.surface().is_visible() && !minimized(w.surface()) {
        let state = window_state::read(w.surface(), left);
        with_slot::<W, _>(|s| s.left = Some(state));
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
    one::<LogsWindow>();
    one::<RequestsWindow>();
    one::<ImportWindow>();
}

pub(super) fn stay<W: Kept>() -> Stay {
    with_slot::<W, _>(|s| s.stay)
}

/// Takes the window to the tray, where it waits for the main one.
pub(super) fn take_away<W: Follows>() {
    let Some(w) = own::<W>().filter(|w| w.surface().is_visible()) else {
        return;
    };
    w.leave_questions();
    remember(&w);
    let small = minimized(w.surface());
    with_slot::<W, _>(|s| s.stay = Stay::Away { small });
    if !super::pick::is_over(w.surface()) {
        let _ = w.hide();
    }
}

fn finish_leaving<W: Follows>() {
    let leaves = matches!(stay::<W>(), Stay::Away { .. });
    if let Some(w) = own::<W>().filter(|w| leaves && w.surface().is_visible())
        && !super::pick::is_over(w.surface())
    {
        let _ = w.hide();
    }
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
    add::<LogsWindow>(&mut list);
    add::<RequestsWindow>(&mut list);
    add::<ImportWindow>(&mut list);
    add::<ShareWindow>(&mut list);
    add::<UpdateWindow>(&mut list);
    list
}

/// Forgets where the windows were, open or not.
pub(super) fn forget_places() {
    fn forget<W: Kept>(all: &mut Windows) {
        W::slot(all).left = None;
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
        forget::<LogsWindow>(all);
        forget::<RequestsWindow>(all);
        forget::<ImportWindow>(all);
        forget::<ShareWindow>(all);
        forget::<UpdateWindow>(all);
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
    one::<LogsWindow>();
    one::<RequestsWindow>();
    one::<ImportWindow>();
}

impl Presenter {
    /// Brings the window to the front if it is open, also from the tray. `asked` tells whether somebody opened it.
    pub(super) fn show_open<W: Follows>(&self, asked: bool) -> Option<W> {
        let w = own::<W>()?;
        with_slot::<W, _>(|s| s.stay = s.stay.shown(asked));
        if w.surface().is_visible() {
            raise(w.surface());
        } else {
            self.come_up(&w, Landing::Front);
        }
        Some(w)
    }

    /// Shows the window, a new one if it isn't open.
    pub(super) fn show_own<W: Made>(self: &Rc<Self>, asked: bool) -> Option<W> {
        if let Some(w) = self.show_open::<W>(asked) {
            return Some(w);
        }
        let w = W::make(self)?;
        w.dress(self);
        keep(&w);
        self.come_up(&w, Landing::Front);
        Some(w)
    }

    fn come_up<W: Follows>(&self, w: &W, landing: Landing) {
        self.put_on_screen(w, landing);
        with_slot::<W, _>(|s| s.missed = false);
        w.renew(self);
    }

    /// Takes the windows that belong to the main one to the tray with it.
    pub(super) fn take_windows_away(&self) {
        self.rest_settings();
        take_away::<SettingsWindow>();
        take_away::<StatsWindow>();
        take_away::<LogsWindow>();
        take_away::<RequestsWindow>();
        take_away::<ImportWindow>();
        take_away::<ShareWindow>();
        take_away::<UpdateWindow>();
    }

    /// Takes the windows to the tray that waited for a file to be picked.
    pub(super) fn picker_closed(&self) {
        finish_leaving::<SettingsWindow>();
        finish_leaving::<StatsWindow>();
        finish_leaving::<LogsWindow>();
        finish_leaving::<RequestsWindow>();
        finish_leaving::<ImportWindow>();
        finish_leaving::<ShareWindow>();
        finish_leaving::<UpdateWindow>();
        self.leave_answered();
    }

    /// Shows those that went to the tray again, behind the main one.
    pub(super) fn bring_windows_back(&self) {
        self.bring_back::<SettingsWindow>();
        self.bring_back::<StatsWindow>();
        self.bring_back::<LogsWindow>();
        self.bring_back::<RequestsWindow>();
        self.bring_back::<ImportWindow>();
        self.bring_back::<ShareWindow>();
        self.bring_back::<UpdateWindow>();
    }

    fn bring_back<W: Follows>(&self) {
        let Stay::Away { small } = with_slot::<W, _>(|s| std::mem::take(&mut s.stay)) else {
            return;
        };
        if let Some(w) = own::<W>().filter(|w| !w.surface().is_visible()) {
            self.come_up(&w, if small { Landing::Minimized } else { Landing::Behind });
        }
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
    pub(super) fn put_on_screen<W: Kept>(&self, w: &W, landing: Landing) {
        let (placement, left) = with_slot::<W, _>(|s| (s.placement.clone(), s.left));
        // Where the system's window outlives hiding it is still in its place.
        if !w.surface().has_winit_window() {
            w.surface().set_minimized(false);
            w.surface().set_maximized(false);
            let restored = placement.as_ref().is_some_and(|p| p.restore(w.surface()))
                || left.is_some_and(|state| window_state::restore(w.surface(), state));
            if !restored {
                let (size, place) = self.first_place(w.first(), w.least(), self.main_rect());
                w.surface().set_size(size);
                if let Some(place) = place {
                    w.surface().set_position(place);
                }
            }
        }
        let _ = w.show();
        if let Some(p) = &placement {
            p.maximize(w.surface());
        } else if left.is_some_and(|state| state.maximized) {
            w.surface().set_maximized(true);
        }
        when_ready(w, move |p, w| p.own_ready(w, landing));
    }

    /// Does what needs the system's own window, which `show` only asks for.
    fn own_ready<W: Kept>(&self, w: &W, landing: Landing) {
        rescale(w.surface(), self.factor_of(w.surface()), false);
        note_first(w);
        w.ready();
        self.paint_title_bars();
        match landing {
            Landing::Front => raise(w.surface()),
            Landing::Behind => {}
            Landing::Minimized => {
                w.surface().set_minimized(true);
                if let Some(main) = self.window() {
                    raise(main.window());
                }
            }
        }
    }

    /// The open ones follow the settings and the language.
    pub(super) fn dress_windows(&self) {
        for w in open_ones() {
            w.dress(self);
        }
    }

    /// Gives the open ones their first size and place, in front of the others.
    pub(super) fn put_own_windows_back(&self, over: Option<Rect>) {
        for w in open_ones().into_iter().filter(|w| w.surface().is_visible()) {
            let (size, place) = self.first_place(w.first(), w.least(), over);
            put_back(w.surface(), size, place);
            raise(w.surface());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Stay;

    #[test]
    fn a_window_that_nobody_asked_for_only_visits() {
        let away = Stay::Away { small: true };
        assert_eq!(away.shown(false), Stay::Visiting);
        assert_eq!(Stay::Visiting.shown(false), Stay::Visiting, "a second request");
        assert_eq!(Stay::Open.shown(false), Stay::Open, "it was open before the request");
        for before in [away, Stay::Visiting, Stay::Open] {
            assert_eq!(before.shown(true), Stay::Open, "{before:?}");
        }
    }
}
