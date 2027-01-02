//! The size, place and maximized state of the windows, kept in the database between runs. Only this machine's; it isn't
//! part of the settings or a backup.

use std::rc::Rc;

use saganak_domain::settings::{ListColumn, ListDensity, Settings};
use saganak_store::Database;
use serde::{Deserialize, Serialize};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Global};

use crate::MenuKeys;

/// The keys of the windows whose places are kept.
pub const MAIN: &str = "desktop.window";
pub const SETTINGS: &str = "desktop.settings";
pub const STATS: &str = "desktop.stats";
pub const LOGS: &str = "desktop.logs";
pub const IMPORT: &str = "desktop.import";
pub const REQUESTS: &str = "desktop.requests";
pub const MINI: &str = "desktop.mini";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl WindowState {
    /// The small window is as large as what it shows, so only its place counts.
    fn usable(&self, key: &str) -> bool {
        key == MINI || (self.width >= 400 && self.height >= 300)
    }

    /// Whether its middle is on a screen.
    fn on_a_screen(&self) -> bool {
        crate::os::on_a_screen(
            self.x.saturating_add(i32::try_from(self.width / 2).unwrap_or(0)),
            self.y.saturating_add(i32::try_from(self.height / 2).unwrap_or(0)),
        )
    }
}

pub fn load(db: &Database, key: &str) -> Option<WindowState> {
    let text = db.values().get(key).ok()??;
    serde_json::from_str::<WindowState>(&text)
        .ok()
        .filter(|state| state.usable(key))
}

/// Puts the window where it was, before it's first shown; false for a place on no screen any more, which isn't set.
pub fn restore(window: &slint::Window, state: WindowState) -> bool {
    window.set_size(slint::PhysicalSize::new(state.width, state.height));
    let there = state.on_a_screen();
    if there {
        window.set_position(slint::PhysicalPosition::new(state.x, state.y));
    }
    there
}

/// Gives an open window this size and place, also when it is minimized or maximized.
pub fn put_back(window: &slint::Window, size: slint::PhysicalSize, place: Option<slint::PhysicalPosition>) {
    if window.is_minimized() {
        window.set_minimized(false);
    }
    if window.is_maximized() {
        window.set_maximized(false);
    }
    if let Some(place) = place {
        window.set_position(place);
    }
    window.set_size(size);
}

/// Reads the window's place now; while maximized, the size and place it goes back to stay the last ones seen.
pub fn read(window: &slint::Window, last: Option<WindowState>) -> WindowState {
    let maximized = window.is_maximized();
    if maximized && let Some(last) = last {
        return WindowState { maximized, ..last };
    }
    let size = window.size();
    let place = window.position();
    WindowState {
        x: place.x,
        y: place.y,
        width: size.width,
        height: size.height,
        maximized,
    }
}

/// Keeps a window's place for the next run: put back by `restore`, saved by `remember` when it's closed or the app quits.
#[derive(Clone)]
pub struct Placement {
    db: std::sync::Arc<Database>,
    key: &'static str,
    last: std::rc::Rc<std::cell::Cell<Option<WindowState>>>,
}

impl Placement {
    pub fn load(db: std::sync::Arc<Database>, key: &'static str) -> Self {
        let last = load(&db, key);
        Self {
            db,
            key,
            last: Rc::new(std::cell::Cell::new(last)),
        }
    }

    /// Puts the window where it was; false when that isn't known or no longer on a screen.
    pub fn restore(&self, window: &slint::Window) -> bool {
        self.last.get().is_some_and(|state| restore(window, state))
    }

    /// Puts the window where it was without changing its size.
    pub fn restore_place(&self, window: &slint::Window) {
        if let Some(state) = self.last.get().filter(WindowState::on_a_screen) {
            window.set_position(slint::PhysicalPosition::new(state.x, state.y));
        }
    }

    /// Notes the size and place of the first run, for a window that is closed maximized without ever being kept.
    pub fn note_first(&self, window: &slint::Window) {
        if self.last.get().is_none() && window.is_visible() && !window.is_minimized() && !window.is_maximized() {
            self.last
                .set(Some(read(window, None)).filter(|state| state.usable(self.key)));
        }
    }

    /// Maximizes the window again if it was; only works once it's shown.
    pub fn maximize(&self, window: &slint::Window) {
        if self.last.get().is_some_and(|s| s.maximized) {
            window.set_maximized(true);
        }
    }

    /// Forgets where the window was, so it opens as on the first run.
    pub fn forget(&self) {
        self.last.set(None);
        let _ = self.db.values().remove(self.key);
    }

    pub fn remember(&self, window: &slint::Window) {
        if window.is_visible() && !window.is_minimized() {
            let state = read(window, self.last.get());
            self.last.set(Some(state));
            save(&self.db, self.key, state);
        }
    }
}

pub fn save(db: &Database, key: &str, state: WindowState) {
    if state.usable(key)
        && let Ok(text) = serde_json::to_string(&state)
    {
        let _ = db.values().set(key, &text);
    }
}

const NORMAL_KEY: &str = "desktop.normal_density";

/// The list a new desktop install starts with; the shared defaults are the phone's.
pub fn desktop_defaults(s: &mut Settings) {
    s.density = ListDensity::Normal;
    s.list_columns = vec![
        ListColumn::Size,
        ListColumn::Speed,
        ListColumn::TimeLeft,
        ListColumn::Upload,
    ];
}

/// Switches the list to the Normal density once; a density picked later stays.
pub fn normal_density_once(db: &Database) -> saganak_store::Result<()> {
    let values = db.values();
    if values.get(NORMAL_KEY)?.is_some() {
        return Ok(());
    }
    let mut s = values.settings()?;
    let columns = s.list_columns.clone();
    desktop_defaults(&mut s);
    if columns != Settings::default().list_columns {
        s.list_columns = columns;
    }
    values.save_settings(&s)?;
    values.set(NORMAL_KEY, "1")
}

const LAYOUT_KEY: &str = "desktop.layout";

/// Whether the details show and where, how large they are, and where the window was left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub details_open: bool,
    pub details_height: f32,
    pub details_width: f32,
    pub details_right: bool,
    /// The status filter and category filter shown when the app was closed.
    pub status_filter: i32,
    pub category_filter: i32,
    /// The folded groups of the sidebar, one bit each from the top.
    pub closed_groups: u32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            details_open: true,
            details_height: 236.0,
            details_width: 420.0,
            details_right: false,
            status_filter: 0,
            category_filter: -1,
            closed_groups: 0,
        }
    }
}

const TABLE_KEY: &str = "desktop.table";

/// Puts back the widths of the list's columns and keeps them whenever they change.
pub fn install_table(window: &crate::AppWindow, presenter: &Rc<crate::app::Presenter>, db: std::sync::Arc<Database>) {
    let kept = db.values().get(TABLE_KEY).ok().flatten();
    let layout = kept.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    presenter.set_table_layout(layout);
    let presenter = Rc::downgrade(presenter);
    window.on_columns_changed(move || {
        let Some(p) = presenter.upgrade() else { return };
        if let Ok(text) = serde_json::to_string(&p.table_layout()) {
            let _ = db.values().set(TABLE_KEY, &text);
        }
    });
}

const WIDTHS_KEY: &str = "desktop.widths";

/// Puts back the widths somebody gave the columns of the small tables and keeps new ones.
pub fn install_widths(db: std::sync::Arc<Database>) {
    let kept = db.values().get(WIDTHS_KEY).ok().flatten();
    let widths = kept.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    crate::app::widths::keep(widths, move |widths| {
        if let Ok(text) = serde_json::to_string(widths) {
            let _ = db.values().set(WIDTHS_KEY, &text);
        }
    });
}

const PEERS_KEY: &str = "desktop.peers";

/// Puts back the columns somebody chose for the peers and keeps changes.
pub fn install_peer_columns(db: std::sync::Arc<Database>) {
    let kept = db.values().get(PEERS_KEY).ok().flatten();
    let columns = kept.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    crate::app::peer_columns::keep(columns, move |columns| {
        if let Ok(text) = serde_json::to_string(columns) {
            let _ = db.values().set(PEERS_KEY, &text);
        }
    });
}

const ADD_KEY: &str = "desktop.add";

/// Puts back the sizes somebody gave the add window and keeps new ones.
pub fn install_add_sizes(db: std::sync::Arc<Database>) {
    let kept = db.values().get(ADD_KEY).ok().flatten();
    let sizes = kept.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    crate::app::add_window::keep_sizes(sizes, move |sizes| {
        if let Ok(text) = serde_json::to_string(&sizes) {
            let _ = db.values().set(ADD_KEY, &text);
        }
    });
}

fn closed_groups(w: &crate::AppWindow) -> u32 {
    let g = w.global::<crate::SideFolds>();
    [
        g.get_status(),
        g.get_categories(),
        g.get_queues(),
        g.get_torrents(),
        g.get_trackers(),
        g.get_between(),
    ]
    .iter()
    .zip(0..)
    .fold(0, |mask, (folded, bit)| mask | u32::from(*folded) << bit)
}

/// Puts back the split and keeps it whenever the splitter or Alt+Shift+P changes it.
pub fn install_layout(window: &crate::AppWindow, db: std::sync::Arc<Database>) {
    let layout = db
        .values()
        .get(LAYOUT_KEY)
        .ok()
        .flatten()
        .and_then(|t| serde_json::from_str::<Layout>(&t).ok())
        .unwrap_or_default();
    window.set_details_open(layout.details_open);
    window.set_details_height(layout.details_height.max(160.0));
    window.set_details_width(layout.details_width.max(320.0));
    window.set_details_right(layout.details_right);
    if layout.status_filter != 0 {
        window.invoke_set_status(layout.status_filter);
    }
    if layout.category_filter >= 0 {
        window.invoke_set_category(layout.category_filter);
    }
    let folds = window.global::<crate::SideFolds>();
    let folded = |bit: u32| layout.closed_groups & (1 << bit) != 0;
    folds.set_status(folded(0));
    folds.set_categories(folded(1));
    folds.set_queues(folded(2));
    folds.set_torrents(folded(3));
    folds.set_trackers(folded(4));
    folds.set_between(folded(5));
    let weak = window.as_weak();
    folds.on_changed_one(move || {
        if let Some(w) = weak.upgrade() {
            w.invoke_layout_changed();
        }
    });
    let weak = window.as_weak();
    window.on_layout_changed(move || {
        let Some(w) = weak.upgrade() else { return };
        let layout = Layout {
            details_open: w.get_details_open(),
            details_height: w.get_details_height(),
            details_width: w.get_details_width(),
            details_right: w.get_details_right(),
            status_filter: w.get_status_filter(),
            category_filter: w.get_category_filter(),
            closed_groups: closed_groups(&w),
        };
        if let Ok(text) = serde_json::to_string(&layout) {
            let _ = db.values().set(LAYOUT_KEY, &text);
        }
    });
}

/// Follows the system's events of a window, which has room for one listener only: a new screen's scale is taken over
/// here, open menus close when another window gets the focus, and `takes` tells whether it keeps an event from Slint.
pub fn watch<W>(w: &W, takes: impl Fn(&WindowEvent) -> bool + 'static)
where
    W: ComponentHandle + 'static,
    for<'a> MenuKeys<'a>: Global<'a, W>,
{
    let weak = w.as_weak();
    w.window().on_winit_window_event(move |_, event| {
        match event {
            WindowEvent::ScaleFactorChanged { .. } => crate::app::later(|p| p.follow_screens()),
            WindowEvent::Focused(false) => {
                if let Some(w) = weak.upgrade() {
                    let keys = w.global::<MenuKeys<'_>>();
                    keys.set_left(keys.get_left().wrapping_add(1));
                }
            }
            _ => {}
        }
        if takes(event) {
            EventResult::PreventDefault
        } else {
            EventResult::Propagate
        }
    });
}

/// Whether a window may be seen again after this event.
pub const fn shows_again(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::Resized(_) | WindowEvent::Focused(true) | WindowEvent::Occluded(false)
    )
}

/// Follows the main window.
pub fn watch_main(window: &crate::AppWindow) {
    watch(window, |event| {
        if shows_again(event) {
            crate::app::later(|p| p.come_back());
        }
        false
    });
}

#[cfg(test)]
mod tests {
    use saganak_domain::settings::{ListColumn, ListDensity, Settings};
    use saganak_store::Database;

    use slint::winit_030::winit::dpi::PhysicalSize;
    use slint::winit_030::winit::event::WindowEvent;

    use super::{
        LOGS, Layout, MAIN, MINI, NORMAL_KEY, REQUESTS, SETTINGS, STATS, WindowState, load, normal_density_once, save,
        shows_again,
    };

    #[test]
    fn a_new_install_starts_with_the_normal_density() {
        let db = Database::open_in_memory().unwrap();
        normal_density_once(&db).unwrap();
        let s = db.values().settings().unwrap();
        assert_eq!(s.density, ListDensity::Normal);
        assert!(s.list_columns.contains(&ListColumn::Upload));
        assert_eq!(db.values().get(NORMAL_KEY).unwrap().as_deref(), Some("1"));
        assert_eq!(Settings::default().density, ListDensity::Comfortable);
    }

    #[test]
    fn the_density_switches_once_and_nothing_else_changes() {
        for density in [ListDensity::Comfortable, ListDensity::Compact] {
            let db = Database::open_in_memory().unwrap();
            let before = Settings {
                density,
                list_columns: vec![ListColumn::Site],
                accent: 5,
                ..Settings::default()
            };
            db.values().save_settings(&before).unwrap();
            normal_density_once(&db).unwrap();
            let after = db.values().settings().unwrap();
            let expected = Settings {
                density: ListDensity::Normal,
                ..before
            };
            assert_eq!(after, expected);
            let picked = Settings { density, ..after };
            db.values().save_settings(&picked).unwrap();
            normal_density_once(&db).unwrap();
            assert_eq!(db.values().settings().unwrap(), picked);
        }
    }

    #[test]
    fn an_old_or_empty_layout_shows_the_details() {
        let l: Layout = serde_json::from_str("{}").unwrap();
        assert_eq!(l, Layout::default());
        assert!(l.details_open);
        let old: Layout = serde_json::from_str(r#"{"list_width":512.0,"details_open":false,"section":3}"#).unwrap();
        assert_eq!((old.details_open, old.closed_groups), (false, 0));
        assert_eq!(old.details_height.to_bits(), 236_f32.to_bits());
    }

    #[test]
    fn each_window_keeps_its_own_place() {
        let db = Database::open_in_memory().unwrap();
        let place = |width| WindowState {
            width,
            height: 720,
            ..WindowState::default()
        };
        save(&db, MAIN, place(1180));
        assert_eq!(load(&db, SETTINGS), None);
        save(&db, SETTINGS, place(1000));
        assert_eq!(
            (load(&db, MAIN), load(&db, SETTINGS)),
            (Some(place(1180)), Some(place(1000)))
        );
        let widths = [(STATS, 980), (LOGS, 990), (REQUESTS, 900)];
        for (key, width) in widths {
            save(&db, key, place(width));
        }
        for (key, width) in widths.into_iter().chain([(MAIN, 1180), (SETTINGS, 1000)]) {
            assert_eq!(load(&db, key), Some(place(width)), "{key}");
        }
    }

    #[test]
    fn an_event_that_may_show_a_window_is_noticed() {
        assert!(shows_again(&WindowEvent::Resized(PhysicalSize::new(900, 560))));
        assert!(shows_again(&WindowEvent::Focused(true)));
        assert!(shows_again(&WindowEvent::Occluded(false)));
        assert!(!shows_again(&WindowEvent::Focused(false)));
        assert!(!shows_again(&WindowEvent::Occluded(true)));
    }

    #[test]
    fn reads_back_what_it_wrote_and_fills_missing_fields() {
        let state = WindowState {
            x: -1200,
            y: 40,
            width: 1400,
            height: 900,
            maximized: true,
        };
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<WindowState>(&text).unwrap(), state);
        let old: WindowState = serde_json::from_str(r#"{"width":1000,"height":700}"#).unwrap();
        assert_eq!((old.x, old.maximized), (0, false));
        assert!(old.usable(MAIN));
        assert!(
            !WindowState {
                width: 10,
                height: 10,
                ..old
            }
            .usable(MAIN)
        );
    }

    #[test]
    fn the_small_window_is_kept_for_its_place() {
        let db = Database::open_in_memory().unwrap();
        let small = WindowState {
            x: 40,
            y: 900,
            width: 280,
            height: 72,
            maximized: false,
        };
        save(&db, MINI, small);
        save(&db, MAIN, small);
        assert_eq!((load(&db, MINI), load(&db, MAIN)), (Some(small), None));
    }
}
