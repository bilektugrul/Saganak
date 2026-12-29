//! The columns of the download table: which ones show, in what order and how wide. The name, the progress and the status
//! always show.

use std::collections::BTreeMap;

use saganak_domain::settings::{ListColumn, SortOrder};
use serde::{Deserialize, Serialize};

/// The first of the columns whose texts a row keeps in its `extras`.
#[cfg(feature = "torrent")]
const EXTRA: i32 = 100;
const NAME: &str = "NAME";
const NAME_MIN: f32 = 200.0;
const MIN: f32 = 48.0;

/// The widths and the order somebody gave the columns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TableLayout {
    /// 0 for a name that takes the room the other columns leave.
    pub name: f32,
    pub widths: BTreeMap<String, f32>,
    /// The columns after the name as somebody put them, also those that don't show now; empty until one is moved.
    pub order: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    /// The number the interface knows it by.
    pub kind: i32,
    pub key: &'static str,
    /// The name of its title among the texts.
    pub title: &'static str,
    /// 0 for a name that takes the room the other columns leave.
    pub width: f32,
    pub at_end: bool,
    /// What a click on its title sorts by.
    pub sort: Option<SortOrder>,
}

const fn column(kind: i32, key: &'static str, title: &'static str, width: f32, sort: SortOrder) -> Column {
    Column {
        kind,
        key,
        title,
        width,
        at_end: !matches!(kind, 0 | 2 | 3 | 7),
        sort: Some(sort),
    }
}

const MAIN: [(Option<ListColumn>, Column); 8] = [
    (None, column(0, NAME, "column_name", 0.0, SortOrder::Name)),
    (
        Some(ListColumn::Size),
        column(1, "SIZE", "column_size", 80.0, SortOrder::Size),
    ),
    (
        None,
        column(2, "PROGRESS", "column_progress", 140.0, SortOrder::Progress),
    ),
    (None, column(3, "STATUS", "column_status", 160.0, SortOrder::Status)),
    (
        Some(ListColumn::Speed),
        column(4, "SPEED", "column_speed", 128.0, SortOrder::Speed),
    ),
    (
        Some(ListColumn::TimeLeft),
        column(5, "TIME_LEFT", "column_left", 84.0, SortOrder::TimeLeft),
    ),
    (
        Some(ListColumn::Added),
        column(6, "ADDED", "column_added", 88.0, SortOrder::DateDesc),
    ),
    (
        Some(ListColumn::Site),
        column(7, "SITE", "column_site", 140.0, SortOrder::Site),
    ),
];

/// The columns that show, from the first to the last.
pub fn columns(chosen: &[ListColumn], layout: &TableLayout) -> Vec<Column> {
    let mut list: Vec<Column> = MAIN
        .iter()
        .filter(|(needs, _)| needs.is_none_or(|c| chosen.contains(&c)))
        .map(|(_, column)| *column)
        .collect();
    #[cfg(feature = "torrent")]
    add_extras(&mut list, chosen);
    for column in &mut list {
        if let Some(width) = layout.widths.get(column.key) {
            column.width = width.max(MIN);
        }
    }
    if layout.name > 0.0 {
        list[0].width = layout.name.max(NAME_MIN);
    }
    arrange(&mut list, &layout.order);
    list
}

/// Puts the columns in the kept order; one that isn't in it stays after the column it comes with.
fn arrange(list: &mut Vec<Column>, order: &[String]) {
    let place = |c: &Column| order.iter().position(|key| key == c.key);
    let given = list.clone();
    let mut known: Vec<Column> = given.iter().copied().filter(|c| place(c).is_some()).collect();
    known.sort_by_key(place);
    known.insert(0, given[0]);
    for (i, column) in given.iter().enumerate().skip(1) {
        if place(column).is_none() {
            let after = known.iter().position(|c| c.key == given[i - 1].key).unwrap_or(0);
            known.insert(after + 1, *column);
        }
    }
    *list = known;
}

/// Moves a column to another place among those that show; the name stays first.
pub fn move_to(layout: &mut TableLayout, shown: &[Column], key: &str, to: usize) {
    let mut keys: Vec<String> = shown.iter().skip(1).map(|c| c.key.to_owned()).collect();
    let Some(from) = keys.iter().position(|k| k == key) else {
        return;
    };
    let moved = keys.remove(from);
    keys.insert(to.clamp(1, shown.len() - 1) - 1, moved);
    for (i, hidden) in layout.order.iter().enumerate() {
        if keys.contains(hidden) {
            continue;
        }
        let before = |k: &String| keys.iter().position(|x| x == k);
        let at = layout.order[..i].iter().rev().find_map(before).map_or(0, |p| p + 1);
        keys.insert(at, hidden.clone());
    }
    layout.order = keys;
}

/// Where a column let go `x` after the name lands: its new place, and how far after the name the line to it is.
pub fn drop_at(shown: &[Column], from: usize, x: f32) -> (usize, f32) {
    let (mut gap, mut line, mut start) = (0, 0.0, 0.0);
    for (i, column) in shown.iter().enumerate().skip(1) {
        if x < start + column.width / 2.0 {
            break;
        }
        start += column.width;
        (gap, line) = (i, start);
    }
    (if gap >= from { gap } else { gap + 1 }, line)
}

/// The upload stands beside the download's speed, the others after everything else.
#[cfg(feature = "torrent")]
fn add_extras(list: &mut Vec<Column>, chosen: &[ListColumn]) {
    let beside = list.iter().position(|c| c.kind > 4).unwrap_or(list.len());
    for (kind, (column, title, width)) in (EXTRA..).zip(super::columns::chosen(chosen)) {
        let made = Column {
            kind,
            key: column.as_str(),
            title,
            width: f32::from(width),
            at_end: !matches!(
                column,
                ListColumn::Tracker
                    | ListColumn::SavePath
                    | ListColumn::Private
                    | ListColumn::InfoHash
                    | ListColumn::Comment
            ),
            sort: match column {
                ListColumn::Upload => Some(SortOrder::Upload),
                ListColumn::Ratio => Some(SortOrder::Ratio),
                ListColumn::Seeds => Some(SortOrder::Seeds),
                ListColumn::Peers => Some(SortOrder::Peers),
                ListColumn::Completed => Some(SortOrder::Completed),
                _ => None,
            },
        };
        if column == ListColumn::Upload {
            list.insert(beside, made);
        } else {
            list.push(made);
        }
    }
}

pub fn resize(layout: &mut TableLayout, key: &str, width: f32) {
    if key == NAME {
        layout.name = width.max(NAME_MIN);
    } else {
        layout.widths.insert(key.to_owned(), width.max(MIN));
    }
}

/// Gives a column the width it comes with.
pub fn reset(layout: &mut TableLayout, key: &str) {
    if key == NAME {
        layout.name = 0.0;
    } else {
        layout.widths.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widths(list: &[Column]) -> Vec<String> {
        list.iter().map(|c| format!("{} {}", c.key, c.width)).collect()
    }

    #[test]
    fn the_keys_are_the_names_in_the_settings() {
        for (needs, column) in MAIN {
            assert_eq!(needs.map_or(column.key, ListColumn::as_str), column.key);
        }
    }

    #[test]
    fn three_columns_always_show() {
        assert_eq!(
            widths(&columns(&[], &TableLayout::default())),
            ["NAME 0", "PROGRESS 140", "STATUS 160"]
        );
        assert_eq!(
            widths(&columns(
                &[ListColumn::Site, ListColumn::Size, ListColumn::TimeLeft],
                &TableLayout::default()
            )),
            [
                "NAME 0",
                "SIZE 80",
                "PROGRESS 140",
                "STATUS 160",
                "TIME_LEFT 84",
                "SITE 140"
            ]
        );
    }

    #[cfg(feature = "torrent")]
    #[test]
    fn the_upload_stands_beside_the_speed() {
        let chosen = [
            ListColumn::Peers,
            ListColumn::Upload,
            ListColumn::TimeLeft,
            ListColumn::Tracker,
            ListColumn::Speed,
        ];
        let list = columns(&chosen, &TableLayout::default());
        let kinds: Vec<_> = list.iter().map(|c| (c.kind, c.at_end)).collect();
        assert_eq!(
            kinds,
            [
                (0, false),
                (2, false),
                (3, false),
                (4, true),
                (100, true),
                (5, true),
                (101, true),
                (102, false)
            ]
        );
    }

    #[cfg(not(feature = "torrent"))]
    #[test]
    fn torrent_columns_need_torrents() {
        assert_eq!(columns(&[ListColumn::Upload], &TableLayout::default()).len(), 3);
    }

    #[test]
    fn widths_are_kept_and_never_too_small() {
        let mut layout = TableLayout::default();
        resize(&mut layout, "STATUS", 20.0);
        resize(&mut layout, "PROGRESS", 200.0);
        resize(&mut layout, "NAME", 90.0);
        let text = serde_json::to_string(&layout).unwrap();
        let mut read: TableLayout = serde_json::from_str(&text).unwrap();
        assert_eq!(widths(&columns(&[], &read)), ["NAME 200", "PROGRESS 200", "STATUS 48"]);
        reset(&mut read, "NAME");
        reset(&mut read, "STATUS");
        assert_eq!(widths(&columns(&[], &read)), ["NAME 0", "PROGRESS 200", "STATUS 160"]);
    }

    #[test]
    fn a_moved_column_keeps_its_place_also_while_others_are_hidden() {
        let all = [ListColumn::Size, ListColumn::Speed, ListColumn::TimeLeft];
        let keys =
            |chosen: &[ListColumn], l: &TableLayout| columns(chosen, l).iter().map(|c| c.key).collect::<Vec<_>>();
        let mut layout = TableLayout::default();
        move_to(&mut layout, &columns(&all, &TableLayout::default()), "SPEED", 1);
        assert_eq!(
            keys(&all, &layout),
            ["NAME", "SPEED", "SIZE", "PROGRESS", "STATUS", "TIME_LEFT"]
        );
        let fewer = [ListColumn::Size];
        let shown = columns(&fewer, &layout);
        move_to(&mut layout, &shown, "SIZE", 9);
        assert_eq!(keys(&fewer, &layout), ["NAME", "PROGRESS", "STATUS", "SIZE"]);
        assert_eq!(
            keys(&all, &layout),
            ["NAME", "SPEED", "PROGRESS", "STATUS", "TIME_LEFT", "SIZE"]
        );
        let new = [&all[..], &[ListColumn::Added]].concat();
        assert_eq!(keys(&new, &layout)[4..], ["TIME_LEFT", "ADDED", "SIZE"]);
        let untouched = layout.clone();
        move_to(&mut layout, &columns(&all, &untouched), "NAME", 2);
        assert_eq!(layout, untouched, "the name stays first");
    }

    #[test]
    fn a_dragged_column_lands_at_the_nearest_gap() {
        // Size 80, progress 140, status 160.
        let shown = columns(&[ListColumn::Size], &TableLayout::default());
        assert_eq!(drop_at(&shown, 1, 10.0), (1, 0.0));
        assert_eq!(drop_at(&shown, 1, 100.0), (1, 80.0));
        assert_eq!(drop_at(&shown, 1, 200.0), (2, 220.0));
        assert_eq!(drop_at(&shown, 1, 900.0), (3, 380.0));
        assert_eq!(drop_at(&shown, 3, -50.0), (1, 0.0));
        assert_eq!(drop_at(&shown, 3, 100.0), (2, 80.0));
        assert_eq!(drop_at(&shown, 3, 900.0), (3, 380.0));
    }

    #[test]
    fn a_layout_without_every_field_is_read() {
        let layout: TableLayout = serde_json::from_str(r#"{"widths":{"SIZE":120}}"#).unwrap();
        assert_eq!(
            widths(&columns(&[ListColumn::Size], &layout))[..2],
            ["NAME 0", "SIZE 120"]
        );
    }
}
