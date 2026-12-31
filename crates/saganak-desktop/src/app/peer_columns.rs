//! The columns of a torrent's Peers tab: which ones show and in what order. The address always shows.

use std::cell::RefCell;

use saganak_domain::settings::Settings;
use saganak_i18n::texts;
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::{Presenter, keep_rows, widths};
use crate::{AppWindow, MenuEntry, TableColumn, TorrentTabsState};

const ADDRESS: i32 = 0;
/// The country; it shows when the settings say so.
pub const COUNTRY: i32 = 9;
/// The numbers of the columns in the order they come with.
const COLUMNS: [i32; 10] = [COUNTRY, ADDRESS, 1, 2, 3, 4, 5, 6, 7, 8];

/// What somebody changed about the columns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PeerColumns {
    hidden: Vec<i32>,
    /// Every column, also those that don't show now; empty until one is moved.
    order: Vec<i32>,
}

impl PeerColumns {
    fn all(&self) -> Vec<i32> {
        let mut known = self.order.clone();
        known.sort_unstable();
        if known.iter().copied().eq(0..=COUNTRY) {
            self.order.clone()
        } else {
            COLUMNS.to_vec()
        }
    }

    fn shown(&self, countries: bool) -> Vec<i32> {
        let mut list = self.all();
        list.retain(|c| match *c {
            ADDRESS => true,
            COUNTRY => countries,
            c => !self.hidden.contains(&c),
        });
        list
    }

    /// Moves a column past the next one that shows.
    fn shift(&mut self, countries: bool, column: i32, later: bool) {
        let shown = self.shown(countries);
        let Some(at) = shown.iter().position(|c| *c == column) else {
            return;
        };
        let beside = if later { Some(at + 1) } else { at.checked_sub(1) };
        let Some(beside) = beside.and_then(|i| shown.get(i)) else {
            return;
        };
        let mut all = self.all();
        let Some(to) = all.iter().position(|c| c == beside) else {
            return;
        };
        all.retain(|c| *c != column);
        all.insert(to, column);
        self.order = all;
    }

    fn toggle(&mut self, column: i32) {
        if self.hidden.contains(&column) {
            self.hidden.retain(|c| *c != column);
        } else if (1..COUNTRY).contains(&column) {
            self.hidden.push(column);
        }
    }
}

type Save = Box<dyn Fn(&PeerColumns)>;

#[derive(Default)]
struct Kept {
    columns: PeerColumns,
    save: Option<Save>,
}

thread_local! {
    static KEPT: RefCell<Kept> = RefCell::default();
}

/// Takes the columns of the last run, and what keeps changes for the next.
pub fn keep(columns: PeerColumns, save: impl Fn(&PeerColumns) + 'static) {
    KEPT.set(Kept {
        columns,
        save: Some(Box::new(save)),
    });
}

/// The place of every column by its number, -1 for one that doesn't show.
fn places(shown: &[i32]) -> Vec<i32> {
    (0..=COUNTRY)
        .map(|c| {
            shown
                .iter()
                .zip(0..)
                .find_map(|(x, i)| (*x == c).then_some(i))
                .unwrap_or(-1)
        })
        .collect()
}

pub(super) fn paint(w: &AppWindow, s: &Settings) {
    let shown = KEPT.with_borrow(|k| k.columns.shown(s.torrent_peer_countries));
    let st = w.global::<TorrentTabsState>();
    st.set_peer_places(ModelRc::new(VecModel::from(places(&shown))));
    st.set_peer_first(shown[0]);
    st.set_peer_country_names(s.torrent_peer_country_names);
}

/// What a right click on the titles offers; `asked` is the column under the mouse, or -1.
fn entries(titles: &[TableColumn], columns: &PeerColumns, s: &Settings, asked: i32, rtl: bool) -> Vec<MenuEntry> {
    let text = |id: String, name: &str| MenuEntry {
        id: id.into(),
        text: texts().get(name, &[]).into(),
        ..MenuEntry::default()
    };
    let separator = || MenuEntry {
        separator: true,
        ..MenuEntry::default()
    };
    let tick = |on: bool| if on { 2 } else { 1 };
    let shown = columns.shown(s.torrent_peer_countries);
    let mut list = Vec::new();
    if let Some(at) = shown.iter().position(|c| *c == asked) {
        let earlier = (format!("earlier:{asked}"), at == 0);
        let later = (format!("later:{asked}"), at + 1 == shown.len());
        let (left, right) = if rtl { (later, earlier) } else { (earlier, later) };
        for ((id, off), name) in [(left, "column_move_left"), (right, "column_move_right")] {
            list.push(MenuEntry { off, ..text(id, name) });
        }
        list.push(separator());
    }
    for column in COLUMNS.into_iter().filter(|c| *c != ADDRESS) {
        let title = usize::try_from(column).ok().and_then(|i| titles.get(i));
        list.push(MenuEntry {
            id: format!("show:{column}").into(),
            text: title.map_or_default(|t| t.title.clone()),
            check: tick(shown.contains(&column)),
            ..MenuEntry::default()
        });
    }
    list.push(separator());
    list.push(MenuEntry {
        check: tick(s.torrent_peer_country_names),
        off: !s.torrent_peer_countries,
        ..text("names".into(), "peers_country_names")
    });
    list.push(separator());
    list.push(text("reset".into(), "columns_reset"));
    list
}

/// Fills the menu of the titles before it opens.
pub fn fill_menu(w: &AppWindow, s: &Settings, titles: &ModelRc<TableColumn>, asked: i32) {
    let titles: Vec<TableColumn> = titles.iter().collect();
    let rtl = w.global::<crate::Locale>().get_rtl();
    let list = KEPT.with_borrow(|k| entries(&titles, &k.columns, s, asked, rtl));
    let st = w.global::<TorrentTabsState>();
    keep_rows(&st.get_peer_column_entries(), list, |m| st.set_peer_column_entries(m));
}

impl Presenter {
    pub(super) fn peer_columns_asked(&self, titles: &ModelRc<TableColumn>, asked: i32) {
        if let Some(w) = self.window() {
            fill_menu(&w, &self.settings.borrow(), titles, asked);
        }
    }

    fn change_peer_columns(&self, change: impl FnOnce(&mut PeerColumns)) {
        KEPT.with_borrow_mut(|k| {
            change(&mut k.columns);
            if let Some(save) = &k.save {
                save(&k.columns);
            }
        });
        if let Some(w) = self.window() {
            paint(&w, &self.settings.borrow());
        }
    }

    pub(super) fn peer_column_picked(&self, id: &str) {
        let (what, column) = id.split_once(':').unwrap_or((id, ""));
        let column = column.parse().unwrap_or(-1);
        let countries = self.settings.borrow().torrent_peer_countries;
        match what {
            "earlier" | "later" => self.change_peer_columns(|c| c.shift(countries, column, what == "later")),
            "show" if column == COUNTRY => {
                self.service
                    .update_settings(|s| s.torrent_peer_countries = !s.torrent_peer_countries);
            }
            "show" => self.change_peer_columns(|c| c.toggle(column)),
            "names" => {
                self.service
                    .update_settings(|s| s.torrent_peer_country_names = !s.torrent_peer_country_names);
            }
            "reset" => {
                self.change_peer_columns(|c| c.order.clear());
                widths::forget("peers");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_columns_keep_their_place_and_the_address_stays() {
        let mut c = PeerColumns::default();
        assert_eq!(c.shown(true), COLUMNS);
        assert_eq!(c.shown(false), [0, 1, 2, 3, 4, 5, 6, 7, 8]);
        for column in [1, 3, ADDRESS, COUNTRY, 40] {
            c.toggle(column);
        }
        assert_eq!(c.shown(true), [9, 0, 2, 4, 5, 6, 7, 8]);
        assert_eq!(places(&c.shown(true)), [1, -1, 2, -1, 3, 4, 5, 6, 7, 0]);
        c.toggle(3);
        assert_eq!(c.shown(true), [9, 0, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn a_column_moves_past_the_next_one_that_shows() {
        let mut c = PeerColumns::default();
        c.toggle(1);
        c.shift(true, 2, false);
        assert_eq!(c.all(), [9, 2, 0, 1, 3, 4, 5, 6, 7, 8]);
        c.shift(true, 0, true);
        assert_eq!(c.all(), [9, 2, 1, 3, 0, 4, 5, 6, 7, 8]);
        let before = c.clone();
        c.shift(true, COUNTRY, false);
        c.shift(true, 8, true);
        c.shift(true, 1, true);
        assert_eq!(c, before, "the ends and a hidden column stay");
    }

    #[test]
    fn an_order_that_misses_a_column_is_not_used() {
        for order in [vec![0, 1], vec![0, 0, 1, 2, 3, 4, 5, 6, 7, 8]] {
            let c = PeerColumns {
                hidden: Vec::new(),
                order,
            };
            assert_eq!(c.all(), COLUMNS);
        }
    }

    #[test]
    fn the_menu_offers_what_can_be_done() {
        let ids = |s: &Settings, asked: i32, rtl: bool| -> Vec<String> {
            entries(&[], &PeerColumns::default(), s, asked, rtl)
                .iter()
                .filter(|e| !e.separator)
                .map(|e| {
                    let check = match e.check {
                        1 => " -",
                        2 => " +",
                        _ => "",
                    };
                    format!("{}{check}{}", e.id, if e.off { " off" } else { "" })
                })
                .collect()
        };
        let mut s = Settings::default();
        assert_eq!(ids(&s, COUNTRY, false)[..3], ["earlier:9 off", "later:9", "show:9 +"]);
        assert_eq!(ids(&s, 8, true)[..2], ["later:8 off", "earlier:8"]);
        let whole = ids(&s, -1, false);
        assert_eq!((whole.len(), whole[0].as_str()), (11, "show:9 +"));
        assert_eq!(whole[9..], ["names +", "reset"]);
        s.torrent_peer_countries = false;
        assert_eq!(ids(&s, -1, false)[0], "show:9 -");
        assert_eq!(ids(&s, -1, false)[9], "names + off");
    }
}
