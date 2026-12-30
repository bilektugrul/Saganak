//! The window the add form and the link collector open in: made when there is something to add, let go with it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{ComponentHandle, Global, LogicalSize, Model, ModelRc, PhysicalPosition, PhysicalSize, VecModel};

use super::desktop::{rescale, when_ready};
use super::own_window::own;
use super::window_places::raise;
use super::{Presenter, later, paint_theme};
use crate::add_window::{Rect, Shape, Sizes, fit, grown};
use crate::window_state::{self, put_back};
use crate::{AddWindow, CollectorState, DevicesState, Locale, RequestsWindow, Theme};

#[derive(Default)]
struct Frame {
    shape: Option<Shape>,
    /// The size it was given last; another one now means somebody changed it.
    given: (f32, f32),
    /// It has grown to what it shows; that happens once.
    grown: bool,
}

#[derive(Default)]
struct Kept {
    sizes: Sizes,
    save: Option<Box<dyn Fn(Sizes)>>,
}

thread_local! {
    static FRAME: RefCell<Frame> = RefCell::default();
    static KEPT: RefCell<Kept> = RefCell::default();
    /// The form of a request belongs to the requests window, not to the main one.
    static OVER_REQUESTS: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn set_over_requests(over: bool) {
    OVER_REQUESTS.set(over);
}

/// Where the window is while it can be seen.
fn rect_of(window: &slint::Window) -> Option<Rect> {
    if !window.is_visible() || window.is_minimized() {
        return None;
    }
    let (at, size) = (window.position(), window.size());
    Some(Rect {
        x: at.x,
        y: at.y,
        width: i32::try_from(size.width).ok()?,
        height: i32::try_from(size.height).ok()?,
    })
}

/// Takes the sizes of the last run, and what keeps new ones for the next.
pub fn keep_sizes(sizes: Sizes, save: impl Fn(Sizes) + 'static) {
    let save: Option<Box<dyn Fn(Sizes)>> = Some(Box::new(save));
    KEPT.set(Kept { sizes, save });
}

/// Forgets the sizes somebody gave the window, also for the next run.
pub fn forget_sizes() {
    KEPT.with_borrow_mut(|k| {
        k.sizes = Sizes::default();
        if let Some(save) = &k.save {
            save(k.sizes);
        }
    });
}

/// The size of the window for `shape`, and its place over the middle of `over`.
fn kept_place(shape: Shape, over: Option<Rect>, scale: f32) -> ((f32, f32), Option<PhysicalPosition>) {
    let screen = work_area_of(over);
    let size = KEPT.with_borrow(|k| k.sizes).of(shape, screen.map(|r| room(r, scale)));
    let place = screen.map(|s| {
        let (x, y) = s.place(over.unwrap_or(s), physical(size, scale));
        PhysicalPosition::new(x, y)
    });
    (size, place)
}

pub fn note_given(shape: Shape, size: (f32, f32)) {
    FRAME.with_borrow_mut(|f| {
        *f = Frame {
            shape: Some(shape),
            given: size,
            grown: false,
        };
    });
}

/// Puts the open window where its form opens it.
pub fn put_back_add_window(w: &AddWindow, over: Option<Rect>, scale: f32) {
    let Some(shape) = FRAME.with_borrow(|f| f.shape) else {
        return;
    };
    let (size, place) = kept_place(shape, over, scale);
    put_back(w.window(), LogicalSize::new(size.0, size.1).to_physical(scale), place);
    note_given(shape, size);
}

fn size_now(w: &AddWindow) -> (f32, f32) {
    let size = w.window().size().to_logical(w.window().scale_factor());
    (size.width, size.height)
}

fn changed(now: (f32, f32), given: (f32, f32)) -> bool {
    (now.0 - given.0).abs() > 2.0 || (now.1 - given.1).abs() > 2.0
}

#[allow(clippy::cast_possible_truncation)]
fn physical(size: (f32, f32), scale: f32) -> (i32, i32) {
    ((size.0 * scale).round() as i32, (size.1 * scale).round() as i32)
}

/// The screen under the middle of `over`, or the main one.
fn work_area_of(over: Option<Rect>) -> Option<Rect> {
    crate::os::work_area(over.map(Rect::middle))
}

/// How much of a screen there is in a window's own measure.
#[allow(clippy::cast_precision_loss)]
fn room(screen: Rect, scale: f32) -> (f32, f32) {
    (screen.width as f32 / scale, screen.height as f32 / scale)
}

impl Presenter {
    /// A new window with the look, the language and the callbacks of the main one, not shown yet.
    pub(crate) fn make_add_window(&self) -> Option<AddWindow> {
        let w = AddWindow::new().ok()?;
        crate::menu_keys::install(&w.global());
        window_state::watch(&w, |_| false);
        super::with_presenter(|p| p.connect_add_window(&w));
        w.window().on_close_requested(|| {
            later(|p| p.leave_add_window());
            slint::CloseRequestResponse::KeepWindowShown
        });
        w.on_cancelled(|| super::with_presenter(|p| p.adding.close()));
        w.on_collector_closed(|| super::with_presenter(|p| p.adding.let_go_if_empty()));
        w.on_shape_changed(|shape| super::with_presenter(|p| p.fit_add_window(Shape::of(shape))));
        self.dress_add_window(&w);
        FRAME.with_borrow_mut(|f| *f = Frame::default());
        Some(w)
    }

    /// The close button does what Escape does: the collector first, then the form.
    fn leave_add_window(&self) {
        let Some(w) = self.adding.window() else { return };
        let c = CollectorState::get(&w);
        if c.get_open() {
            c.set_open(false);
        } else {
            self.adding.close();
        }
    }

    /// Gives another window the look and the language of the main one; returns what its widgets are painted like.
    pub(super) fn dress_window(&self, locale: &Locale<'_>, t: &Theme<'_>) -> i32 {
        let system_dark = self.window().is_some_and(|m| m.get_system_dark());
        let s = self.settings.borrow();
        let scheme = crate::theme::scheme(s.theme_mode, s.accent, system_dark);
        crate::locale::dress(locale);
        paint_theme(t, &scheme, &s);
        t.set_reduce_motion(crate::os::motion::reduced());
        super::widget_scheme(s.theme_mode)
    }

    fn dress_add_window(&self, w: &AddWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
        if let Some(main) = self.window() {
            let targets: Vec<_> = DevicesState::get(&main).get_targets().iter().collect();
            DevicesState::get(w).set_targets(ModelRc::new(VecModel::from(targets)));
        }
    }

    /// Follows the settings, the language and the devices while it is open.
    pub(super) fn repaint_add_window(&self) {
        if let Some(w) = self.adding.window() {
            self.dress_add_window(&w);
        }
    }

    /// Where the main window is while it can be seen.
    pub(super) fn main_rect(&self) -> Option<Rect> {
        rect_of(self.window()?.window())
    }

    /// The requests while the form shows one that was opened from them.
    fn requests_below(&self) -> Option<RequestsWindow> {
        own::<RequestsWindow>().filter(|w| OVER_REQUESTS.get() && self.adding.for_request() && w.window().is_visible())
    }

    /// Opens the window over the one it belongs to, or brings it to the front when it is open.
    pub(crate) fn show_add_window(&self, w: &AddWindow, shape: Shape) {
        if w.window().is_visible() {
            FRAME.with_borrow_mut(|f| f.grown = false);
            self.fit_add_window(shape);
            self.raise_add_window(w);
        } else {
            self.place_add_window(w, shape);
            let _ = w.show();
            when_ready(w, Self::add_window_ready);
        }
    }

    fn raise_add_window(&self, w: &AddWindow) {
        self.own_add_window();
        raise(w.window());
    }

    /// The size and place, in the screen's own pixels, of a window that opens for the first time.
    pub(super) fn first_place(
        &self,
        wanted: (f32, f32),
        least: (f32, f32),
        over: Option<Rect>,
    ) -> (PhysicalSize, Option<PhysicalPosition>) {
        let screen = work_area_of(over);
        let scale = self.factor_over(over);
        let size = fit(wanted, least, screen.map(|r| room(r, scale)));
        let place = screen.map(|s| {
            let (x, y) = s.place(over.unwrap_or(s), physical(size, scale));
            PhysicalPosition::new(x, y)
        });
        (LogicalSize::new(size.0, size.1).to_physical(scale), place)
    }

    fn place_add_window(&self, w: &AddWindow, shape: Shape) {
        let below = self.requests_below();
        let over = below.map_or_else(|| self.main_rect(), |w| rect_of(w.window()));
        let scale = self.factor_over(over);
        let (size, place) = kept_place(shape, over, scale);
        w.window().set_size(LogicalSize::new(size.0, size.1));
        rescale(w.window(), scale, true);
        if let Some(place) = place {
            w.window().set_position(place);
        }
        note_given(shape, size);
    }

    /// Does what needs the system's own window: gives it its scale, and its size again when it was opened before the
    /// scale of its screen was known.
    fn add_window_ready(self: &Rc<Self>, w: &AddWindow) {
        let factor = self.factor_of(w.window());
        rescale(w.window(), factor, false);
        let given = FRAME.with_borrow(|f| f.given);
        if changed(size_now(w), given) && !w.window().is_maximized() {
            w.window()
                .set_size(LogicalSize::new(given.0, given.1).to_physical(factor));
        }
        self.paint_title_bars();
        #[cfg(windows)]
        if let Some(hwnd) = crate::os::hwnd(w.window()) {
            super::desktop::install_add_drop(w, hwnd);
        }
        self.raise_add_window(w);
    }

    /// The form knows now what it shows: the window grows to it once, unless somebody gave it a size.
    fn fit_add_window(&self, shape: Shape) {
        let Some(w) = self.adding.window().filter(|w| w.window().is_visible()) else {
            return;
        };
        let now = size_now(&w);
        let (given, had_grown) = FRAME.with_borrow_mut(|f| {
            f.shape = Some(shape);
            (f.given, f.grown)
        });
        if had_grown || changed(now, given) || w.window().is_maximized() {
            return;
        }
        let scale = w.window().scale_factor();
        let (at, size) = (w.window().position(), physical(now, scale));
        let screen = crate::os::work_area(Some((at.x + size.0 / 2, at.y + size.1 / 2)));
        let room = screen.map(|r| room(r, scale));
        let wanted = grown(now, KEPT.with_borrow(|k| k.sizes).of(shape, room));
        if !changed(now, wanted) {
            return;
        }
        FRAME.with_borrow_mut(|f| {
            f.given = wanted;
            f.grown = true;
        });
        w.window()
            .set_size(LogicalSize::new(wanted.0, wanted.1).to_physical(scale));
        if let Some(screen) = screen {
            let (x, y) = screen.hold((at.x, at.y), physical(wanted, scale));
            if (x, y) != (at.x, at.y) {
                w.window().set_position(PhysicalPosition::new(x, y));
            }
        }
    }

    /// Keeps the size somebody gave the window, for the next form of its kind.
    pub(crate) fn remember_add_window(w: &AddWindow) {
        let now = size_now(w);
        let (shape, given) = FRAME.with_borrow(|f| (f.shape, f.given));
        let Some(shape) = shape.filter(|_| changed(now, given)) else {
            return;
        };
        if !w.window().is_visible() || w.window().is_maximized() || w.window().is_minimized() {
            return;
        }
        KEPT.with_borrow_mut(|k| {
            k.sizes.keep(shape, now);
            if let Some(save) = &k.save {
                save(k.sizes);
            }
        });
    }

    /// The add window stays above the requests it was opened from, or the main window, while that shows; without them,
    /// it stands on its own.
    pub(super) fn own_add_window(&self) {
        let owner = if let Some(requests) = self.requests_below() {
            crate::os::hwnd(requests.window())
        } else {
            let shown = self.window().filter(|m| m.window().is_visible());
            shown.and_then(|m| crate::os::hwnd(m.window()))
        };
        self.set_add_owner(owner);
    }

    pub(super) fn set_add_owner(&self, owner: Option<isize>) {
        if let Some(add) = self.adding.window().and_then(|w| crate::os::hwnd(w.window())) {
            crate::os::set_owner(add, owner);
        }
    }

    /// Takes the form from the requests before their window goes, which would take it along.
    pub(super) fn leave_requests(&self) {
        if OVER_REQUESTS.replace(false) {
            self.own_add_window();
        }
    }
}
