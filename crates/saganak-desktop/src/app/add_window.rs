//! The window the add form and the link collector open in: made when there is something to add, let go with it.

use std::cell::RefCell;

use slint::{ComponentHandle, Global, LogicalSize, Model, ModelRc, PhysicalPosition, PhysicalSize, VecModel};

use super::{Presenter, later, paint_theme};
use crate::add_window::{Rect, Shape, Sizes, fit, grown};
use crate::{AddWindow, CollectorState, DevicesState, Locale, Theme};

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
}

/// Takes the sizes of the last run, and what keeps new ones for the next.
pub fn keep_sizes(sizes: Sizes, save: impl Fn(Sizes) + 'static) {
    let save: Option<Box<dyn Fn(Sizes)>> = Some(Box::new(save));
    KEPT.set(Kept { sizes, save });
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
    crate::os::work_area(over.map(|r| (r.x + r.width / 2, r.y + r.height / 2)))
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
        let main = self.window()?;
        let window = main.window();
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

    /// Opens the window over the main one, or brings it to the front when it is open.
    pub(crate) fn show_add_window(&self, w: &AddWindow, shape: Shape) {
        if w.window().is_visible() {
            FRAME.with_borrow_mut(|f| f.grown = false);
            self.fit_add_window(shape);
        } else {
            self.place_add_window(w, shape);
            let _ = w.show();
            self.apply_ui_scale();
            self.paint_title_bars();
            #[cfg(windows)]
            if let Some(hwnd) = crate::os::hwnd(w.window()) {
                super::desktop::install_add_drop(w, hwnd);
            }
        }
        self.own_add_window();
        if let Some(hwnd) = crate::os::hwnd(w.window()) {
            crate::os::raise(hwnd);
        }
    }

    /// The size and place, in the screen's own pixels, of a window that opens for the first time.
    pub(super) fn first_place(
        &self,
        wanted: (f32, f32),
        least: (f32, f32),
        over: Option<Rect>,
    ) -> (PhysicalSize, Option<PhysicalPosition>) {
        let screen = work_area_of(over);
        let scale = self.ui_factor();
        let size = fit(wanted, least, screen.map(|r| room(r, scale)));
        let place = screen.map(|s| {
            let (x, y) = s.place(over.unwrap_or(s), physical(size, scale));
            PhysicalPosition::new(x, y)
        });
        (LogicalSize::new(size.0, size.1).to_physical(scale), place)
    }

    fn place_add_window(&self, w: &AddWindow, shape: Shape) {
        let over = self.main_rect();
        let screen = work_area_of(over);
        let scale = self
            .window()
            .filter(|_| over.is_some())
            .map_or_else(|| self.ui_factor(), |m| m.window().scale_factor());
        let room = screen.map(|r| room(r, scale));
        let size = KEPT.with_borrow(|k| k.sizes).of(shape, room);
        w.window().set_size(LogicalSize::new(size.0, size.1));
        if let Some(screen) = screen {
            let (x, y) = screen.place(over.unwrap_or(screen), physical(size, scale));
            w.window().set_position(PhysicalPosition::new(x, y));
        }
        FRAME.with_borrow_mut(|f| {
            *f = Frame {
                shape: Some(shape),
                given: size,
                grown: false,
            };
        });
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

    /// The add window stays above the main one while that shows; without it, it stands on its own.
    pub(super) fn own_add_window(&self) {
        let shown = self.window().filter(|m| m.window().is_visible());
        let main = shown.and_then(|m| crate::os::hwnd(m.window()));
        self.set_add_owner(main);
    }

    pub(super) fn set_add_owner(&self, main: Option<isize>) {
        if let Some(add) = self.adding.window().and_then(|w| crate::os::hwnd(w.window())) {
            crate::os::set_owner(add, main);
        }
    }
}
