//! The table's columns, their widths and what the list is sorted by.

use std::time::{Duration, Instant};

use saganak_domain::download::DownloadId;
use saganak_domain::settings::{ListColumn, Settings, SortOrder};
use saganak_i18n::texts;
use saganak_service::LiveStats;
use slint::ComponentHandle;

#[cfg(feature = "torrent")]
use super::torrent_list::figures as download_figures;
use super::{ListState, Presenter, keep_rows};
use crate::list::table::{self, Column, TableLayout};
use crate::list::{self, Figures, SORTS};
use crate::{AppWindow, MenuEntry, Table, TableColumn};

/// How often a list sorted by speed or another live figure is put in order again.
pub(super) const RESORT_EVERY: Duration = Duration::from_secs(2);
/// The columns the menu offers at once; the others are one step further.
const OFFERED: &[(ListColumn, &str)] = &[
    (ListColumn::Size, "column_size"),
    (ListColumn::Speed, "column_speed"),
    #[cfg(feature = "torrent")]
    (ListColumn::Upload, "column_upload"),
    (ListColumn::TimeLeft, "column_left"),
    (ListColumn::Added, "column_added"),
    (ListColumn::Site, "column_site"),
];
const SORT_NAMES: [&str; 5] = ["sort_newest", "sort_oldest", "sort_name", "sort_size", "sort_progress"];

/// The table's titles and the menus that belong to them.
pub fn paint_columns(w: &AppWindow, s: &Settings, layout: &TableLayout) {
    let columns = table::columns(&s.list_columns, layout);
    let mut x = 0.0;
    let titles = columns
        .iter()
        .map(|c| {
            let at = x;
            if c.kind != 0 {
                x += c.width;
            }
            TableColumn {
                kind: c.kind,
                title: texts().get(c.title, &[]).into(),
                x: at,
                width: c.width,
                at_end: c.at_end,
                sortable: c.sort.is_some(),
                sorted: list::sorted_by(c.sort, s.sort_order, s.sort_reversed),
            }
        })
        .collect();
    let t = w.global::<Table>();
    keep_rows(&t.get_columns(), titles, |m| t.set_columns(m));
    let mut entries = move_entries(w, &columns);
    entries.extend(column_entries(s));
    keep_rows(&w.get_column_entries(), entries, |m| w.set_column_entries(m));
    keep_rows(&w.get_sort_entries(), sort_entries(&columns, s.sort_order), |m| {
        w.set_sort_entries(m);
    });
    #[cfg(feature = "torrent")]
    keep_rows(&w.get_more_column_entries(), more_column_entries(s), |m| {
        w.set_more_column_entries(m);
    });
}

fn column_entry(s: &Settings, column: ListColumn, title: &str) -> MenuEntry {
    MenuEntry {
        id: column.as_str().into(),
        text: texts().get(title, &[]).into(),
        check: if s.list_columns.contains(&column) { 2 } else { 1 },
        ..MenuEntry::default()
    }
}

/// Moves the column the menu was opened on, by the sides as they are seen.
fn move_entries(w: &AppWindow, columns: &[Column]) -> Vec<MenuEntry> {
    let Some(at) = columns
        .iter()
        .position(|c| c.kind != 0 && c.kind == w.get_column_asked())
    else {
        return Vec::new();
    };
    let earlier = ("earlier", at > 1);
    let later = ("later", at + 1 < columns.len());
    let (left, right) = if w.global::<crate::Locale>().get_rtl() {
        (later, earlier)
    } else {
        (earlier, later)
    };
    let entry = |(id, can): (&str, bool), text: &str| MenuEntry {
        id: id.into(),
        text: texts().get(text, &[]).into(),
        off: !can,
        ..MenuEntry::default()
    };
    vec![
        entry(left, "column_move_left"),
        entry(right, "column_move_right"),
        MenuEntry {
            separator: true,
            ..MenuEntry::default()
        },
    ]
}

fn column_entries(s: &Settings) -> Vec<MenuEntry> {
    let mut list: Vec<MenuEntry> = OFFERED.iter().map(|(c, title)| column_entry(s, *c, title)).collect();
    list.push(MenuEntry {
        separator: true,
        ..MenuEntry::default()
    });
    #[cfg(feature = "torrent")]
    list.push(MenuEntry {
        id: "more".into(),
        text: texts().get("columns_more", &[]).into(),
        sub: true,
        ..MenuEntry::default()
    });
    list.push(MenuEntry {
        id: "reset".into(),
        text: texts().get("columns_reset", &[]).into(),
        ..MenuEntry::default()
    });
    list
}

#[cfg(feature = "torrent")]
fn more_column_entries(s: &Settings) -> Vec<MenuEntry> {
    list::columns::EXTRAS
        .iter()
        .filter(|(c, ..)| OFFERED.iter().all(|(offered, _)| offered != c))
        .map(|(c, title, _)| column_entry(s, *c, title))
        .collect()
}

/// The first five orders are always offered, the others with their column.
fn sort_entries(columns: &[Column], now: SortOrder) -> Vec<MenuEntry> {
    let entry = |order: SortOrder, name: &str| MenuEntry {
        id: list::sort_index(order).to_string().into(),
        text: texts().get(name, &[]).into(),
        check: if order == now { 4 } else { 3 },
        ..MenuEntry::default()
    };
    let always = SORTS.iter().zip(SORT_NAMES).map(|(order, name)| entry(*order, name));
    let shown = columns
        .iter()
        .filter_map(|c| Some((c.sort?, c.title)))
        .filter(|(order, _)| !SORTS[..SORT_NAMES.len()].contains(order))
        .map(|(order, name)| entry(order, name));
    always.chain(shown).collect()
}

fn running(live: Option<&LiveStats>) -> Figures {
    Figures {
        speed: live.map(|l| l.speed).filter(|n| *n > 0),
        eta: live.filter(|l| l.recording_ms.is_none()).and_then(|l| l.eta),
        ..Figures::default()
    }
}

/// What a download is sorted by when it isn't stored with it.
pub(super) fn figures(s: &ListState, id: DownloadId) -> Figures {
    if let Some(sending) = s.send(id) {
        return super::sends::figures(sending);
    }
    download_figures(s, id, running(s.live.get(&id)))
}

#[cfg(not(feature = "torrent"))]
const fn download_figures(_: &ListState, _: DownloadId, own: Figures) -> Figures {
    own
}

fn resort_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.duration_since(t) >= RESORT_EVERY)
}

impl Presenter {
    pub(super) fn paint_columns(&self, w: &AppWindow) {
        paint_columns(w, &self.settings.borrow(), &self.table.borrow());
    }

    /// The widths as they are, to be kept for the next start.
    pub fn table_layout(&self) -> TableLayout {
        self.table.borrow().clone()
    }

    pub fn set_table_layout(&self, layout: TableLayout) {
        *self.table.borrow_mut() = layout;
        if let Some(w) = self.window() {
            self.paint_columns(&w);
        }
    }

    fn shown_columns(&self) -> Vec<Column> {
        table::columns(&self.settings.borrow().list_columns, &self.table.borrow())
    }

    fn column(&self, kind: i32) -> Option<Column> {
        self.shown_columns().into_iter().find(|c| c.kind == kind)
    }

    fn move_column(&self, kind: i32, to: usize) {
        let shown = self.shown_columns();
        let Some(column) = shown.iter().find(|c| c.kind == kind) else {
            return;
        };
        let mut layout = self.table_layout();
        table::move_to(&mut layout, &shown, column.key, to);
        if layout != self.table_layout() {
            self.change_layout(layout);
        }
    }

    /// A title is held `x` after the name; the line shows where it would go, and it goes there once let go.
    pub(super) fn drag_column(&self, kind: i32, x: f32, dropped: bool) {
        let shown = self.shown_columns();
        let Some(from) = shown.iter().position(|c| c.kind == kind) else {
            return;
        };
        let (to, line) = table::drop_at(&shown, from, x);
        if let Some(w) = self.window() {
            w.global::<Table>().set_drop_at(if dropped { -1.0 } else { line });
        }
        if dropped {
            self.move_column(kind, to);
        }
    }

    pub(super) fn sort_by_column(&self, kind: i32) {
        let Some(order) = self.column(kind).and_then(|c| c.sort) else {
            return;
        };
        self.service.update_settings(|s| {
            (s.sort_order, s.sort_reversed) = list::header_sort(s.sort_order, s.sort_reversed, order);
        });
    }

    /// `name` is the name column's width at the moment. It is kept from the first change on, so the line between two
    /// columns follows the mouse.
    pub(super) fn resize_column(&self, kind: i32, width: f32, name: f32) {
        let Some(column) = self.column(kind) else { return };
        {
            let mut layout = self.table.borrow_mut();
            if kind != 0 && layout.name <= 0.0 {
                layout.name = name;
            }
            table::resize(&mut layout, column.key, width);
        }
        if let Some(w) = self.window() {
            self.paint_columns(&w);
        }
    }

    pub(super) fn reset_column(&self, kind: i32) {
        let Some(column) = self.column(kind) else { return };
        let mut layout = self.table_layout();
        table::reset(&mut layout, column.key);
        self.change_layout(layout);
    }

    fn change_layout(&self, layout: TableLayout) {
        self.set_table_layout(layout);
        if let Some(w) = self.window() {
            w.invoke_columns_changed();
        }
    }

    pub(super) fn column_picked(&self, name: &str) {
        if name == "reset" {
            self.change_layout(TableLayout::default());
            return;
        }
        if matches!(name, "earlier" | "later") {
            let kind = self.window().map_or(0, |w| w.get_column_asked());
            if let Some(at) = self.shown_columns().iter().position(|c| c.kind == kind) {
                self.move_column(kind, if name == "later" { at + 1 } else { at.saturating_sub(1) });
            }
            return;
        }
        let Ok(column) = name.parse::<ListColumn>() else { return };
        self.service.update_settings(|s| {
            if s.list_columns.contains(&column) {
                s.list_columns.retain(|c| *c != column);
            } else {
                s.list_columns.push(column);
                s.list_columns
                    .sort_by_key(|c| ListColumn::ALL.iter().position(|x| x == c));
            }
        });
    }

    /// Puts the list in order again when it is sorted by a figure that changes while downloading. Not while a mouse
    /// button is down on a row or a menu is open: the row would move away from it.
    pub(super) fn keep_sorted(&self) {
        let sort = {
            let settings = self.settings.borrow();
            (settings.sort_order, settings.sort_reversed)
        };
        let now = Instant::now();
        if !list::is_live(sort.0)
            || !resort_due(self.state.borrow().sorted_at, now)
            || self.window().is_none_or(|w| w.get_list_busy())
        {
            return;
        }
        let moved = {
            let mut s = self.state.borrow_mut();
            s.sorted_at = Some(now);
            s.sorted(sort) != s.order
        };
        if moved {
            self.refresh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_order_is_renewed_every_two_seconds() {
        let start = Instant::now();
        assert!(resort_due(None, start));
        assert!(!resort_due(Some(start), start + Duration::from_millis(1900)));
        assert!(resort_due(Some(start), start + Duration::from_secs(2)));
        assert!(list::is_live(SortOrder::Speed) && !list::is_live(SortOrder::Name));
    }

    #[test]
    fn the_sort_menu_follows_the_columns() {
        let layout = TableLayout::default();
        let ids = |chosen: &[ListColumn]| -> Vec<String> {
            sort_entries(&table::columns(chosen, &layout), SortOrder::Name)
                .iter()
                .map(|e| format!("{} {}", e.id, e.check))
                .collect()
        };
        assert_eq!(ids(&[]), ["0 3", "1 3", "2 4", "3 3", "4 3", "5 3"]);
        assert_eq!(ids(&[ListColumn::Size, ListColumn::Speed])[5..], ["5 3", "6 3"]);
    }
}
