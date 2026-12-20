//! The entries of a playlist or channel being picked from: pages of 50, a search filter, the selection and the
//! file names each picked entry gets. Desktop and Android draw it; only the visible page becomes rows.

use std::collections::HashSet;

use saganak_ytdlp::PlaylistEntry;

pub const PAGE_SIZE: usize = 50;
pub const DEFAULT_TEMPLATE: &str = "{number} - {title}";

/// An entry and its number in the whole list (1 based), which ranges and file names use.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub number: u64,
    pub entry: PlaylistEntry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Everything loaded is picked except the marked entries; entries arriving later come picked.
    AllLoaded,
    /// Only the marked entries are picked; entries arriving later come unpicked.
    Manual,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub index: usize,
    pub number: u64,
    pub title: String,
    pub duration: Option<f64>,
    pub available: bool,
    pub checked: bool,
}

/// One button of the page bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Page(usize),
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageCheck {
    None,
    Some,
    All,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RangeError {
    /// The part of the text that isn't a number, a `a-b` range or an open `a-`.
    Invalid(String),
    Empty,
}

#[derive(Clone, Debug, Default)]
pub struct ListPicker {
    pub title: String,
    pub channel: Option<String>,
    /// The list's length when yt-dlp knows it.
    pub count: Option<u64>,
    /// More entries exist after the loaded ones.
    pub more: bool,
    items: Vec<Item>,
    ids: HashSet<String>,
    marks: Vec<bool>,
    manual: bool,
    page: usize,
    filter: String,
    hide_unavailable: bool,
    /// Grows on every change, so an interface can tell a newer view from an older one.
    pub revision: u64,
}

impl ListPicker {
    pub fn new(title: String, channel: Option<String>, count: Option<u64>) -> Self {
        Self {
            title,
            channel,
            count,
            ..Self::default()
        }
    }

    fn mode(&self) -> Mode {
        if self.manual { Mode::Manual } else { Mode::AllLoaded }
    }

    fn changed(&mut self) {
        self.revision += 1;
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Adds entries that arrived; ones already loaded (same id) are dropped. Returns how many were added.
    pub fn append(&mut self, entries: impl IntoIterator<Item = PlaylistEntry>) -> usize {
        let mut added = 0;
        for entry in entries {
            if !entry.id.is_empty() && !self.ids.insert(entry.id.clone()) {
                continue;
            }
            let number = entry
                .number
                .unwrap_or_else(|| self.items.last().map_or(1, |i| i.number + 1));
            self.items.push(Item { number, entry });
            self.marks.push(false);
            added += 1;
        }
        if added > 0 {
            self.changed();
        }
        added
    }

    pub fn is_checked(&self, index: usize) -> bool {
        let Some(item) = self.items.get(index) else {
            return false;
        };
        let mark = self.marks[index];
        item.entry.available && (mark == (self.mode() == Mode::Manual))
    }

    /// Whether "everything loaded" is picked as a rule, so entries arriving later come picked too.
    pub fn all_loaded(&self) -> bool {
        self.mode() == Mode::AllLoaded
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.trim().to_lowercase();
        self.page = 0;
        self.changed();
    }

    pub fn hides_unavailable(&self) -> bool {
        self.hide_unavailable
    }

    pub fn set_hide_unavailable(&mut self, hide: bool) {
        self.hide_unavailable = hide;
        self.page = self.page.min(self.pages().saturating_sub(1));
        self.changed();
    }

    fn filtering(&self) -> bool {
        !self.filter.is_empty() || self.hide_unavailable
    }

    fn shown(&self, item: &Item) -> bool {
        (!self.hide_unavailable || item.entry.available)
            && (self.filter.is_empty()
                || item
                    .entry
                    .title
                    .as_deref()
                    .unwrap_or(&item.entry.id)
                    .to_lowercase()
                    .contains(&self.filter))
    }

    /// The indexes the filter lets through, in list order.
    pub fn visible(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|&i| self.shown(&self.items[i])).collect()
    }

    pub fn pages(&self) -> usize {
        self.visible().len().div_ceil(PAGE_SIZE).max(1)
    }

    pub fn page(&self) -> usize {
        self.page
    }

    pub fn set_page(&mut self, page: usize) {
        let page = page.min(self.pages() - 1);
        if page != self.page {
            self.page = page;
            self.changed();
        }
    }

    fn page_indexes(&self) -> Vec<usize> {
        self.visible()
            .into_iter()
            .skip(self.page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .collect()
    }

    pub fn page_rows(&self) -> Vec<Row> {
        self.page_indexes()
            .into_iter()
            .map(|i| {
                let e = &self.items[i].entry;
                Row {
                    index: i,
                    number: self.items[i].number,
                    title: e.title.clone().unwrap_or_else(|| e.id.clone()),
                    duration: e.duration,
                    available: e.available,
                    checked: self.is_checked(i),
                }
            })
            .collect()
    }

    /// The first and last place (1 based, among the visible entries) the current page shows.
    pub fn page_span(&self) -> (usize, usize) {
        let shown = self.visible().len();
        if shown == 0 {
            return (0, 0);
        }
        let first = self.page * PAGE_SIZE + 1;
        (first, (first + PAGE_SIZE - 1).min(shown))
    }

    fn set_mark(&mut self, index: usize, on: bool) {
        if self.items.get(index).is_some_and(|i| i.entry.available) {
            self.marks[index] = on == (self.mode() == Mode::Manual);
        }
    }

    pub fn toggle(&mut self, index: usize, on: bool) {
        self.set_mark(index, on);
        self.changed();
    }

    /// Sets every entry shown between `from` and `to` (both included) to `on`, like Shift+click in a file list.
    pub fn toggle_range(&mut self, from: usize, to: usize, on: bool) {
        let shown = self.visible();
        let (Some(a), Some(b)) = (
            shown.iter().position(|&i| i == from),
            shown.iter().position(|&i| i == to),
        ) else {
            self.toggle(to, on);
            return;
        };
        for &i in &shown[a.min(b)..=a.max(b)] {
            self.set_mark(i, on);
        }
        self.changed();
    }

    pub fn page_check(&self) -> PageCheck {
        let rows: Vec<usize> = self
            .page_indexes()
            .into_iter()
            .filter(|&i| self.items[i].entry.available)
            .collect();
        let on = rows.iter().filter(|&&i| self.is_checked(i)).count();
        match on {
            0 => PageCheck::None,
            n if n == rows.len() => PageCheck::All,
            _ => PageCheck::Some,
        }
    }

    pub fn set_page_checked(&mut self, on: bool) {
        for i in self.page_indexes() {
            self.set_mark(i, on);
        }
        self.changed();
    }

    /// Picks or unpicks everything: with a filter only the matching entries, otherwise everything loaded (and,
    /// when picking, entries arriving later too).
    pub fn set_all(&mut self, on: bool) {
        if self.filtering() {
            for i in self.visible() {
                self.set_mark(i, on);
            }
        } else {
            self.manual = !on;
            self.marks.iter_mut().for_each(|m| *m = false);
        }
        self.changed();
    }

    /// Picks the entries whose numbers `text` names (`1-20, 45, 60-`), among the visible ones, instead of the
    /// current selection. Fixed when applied: entries arriving later aren't added. Returns how many were picked.
    pub fn select_range(&mut self, text: &str) -> Result<usize, RangeError> {
        let ranges = parse_ranges(text)?;
        let visible: HashSet<usize> = self.visible().into_iter().collect();
        self.manual = true;
        let mut picked = 0;
        for i in 0..self.items.len() {
            let n = self.items[i].number;
            let on = visible.contains(&i)
                && self.items[i].entry.available
                && ranges.iter().any(|&(a, b)| n >= a && b.is_none_or(|b| n <= b));
            self.marks[i] = on;
            picked += usize::from(on);
        }
        self.changed();
        Ok(picked)
    }

    /// How many entries are picked, and on how many pages (of the visible entries) they are.
    pub fn summary(&self) -> (usize, usize) {
        let checked = (0..self.items.len()).filter(|&i| self.is_checked(i)).count();
        let pages: HashSet<usize> = self
            .visible()
            .into_iter()
            .enumerate()
            .filter(|&(_, i)| self.is_checked(i))
            .map(|(place, _)| place / PAGE_SIZE)
            .collect();
        (checked, pages.len())
    }

    pub fn checked(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|&i| self.is_checked(i)).collect()
    }

    pub fn nav(&self) -> Vec<Nav> {
        nav(self.page, self.pages())
    }

    fn number_width(&self) -> usize {
        let highest = self.items.iter().map(|i| i.number).max().unwrap_or(1);
        self.count.unwrap_or(0).max(highest).max(1).to_string().len()
    }

    /// The file name (without extension) `template` gives the entry at `index`.
    pub fn file_name(&self, template: &str, index: usize) -> String {
        let Some(item) = self.items.get(index) else {
            return String::new();
        };
        let e = &item.entry;
        let template = if template.trim().is_empty() {
            DEFAULT_TEMPLATE
        } else {
            template
        };
        let width = self.number_width();
        let name = template
            .replace("{number}", &format!("{:0width$}", item.number))
            .replace("{title}", e.title.as_deref().unwrap_or(&e.id))
            .replace(
                "{channel}",
                e.channel.as_deref().or(self.channel.as_deref()).unwrap_or_default(),
            )
            .replace("{playlist}", &self.title)
            .replace("{id}", &e.id);
        saganak_domain::files::sanitize(name.trim(), "video")
    }

    /// The file name of the first picked entry, to show what the template makes.
    pub fn preview(&self, template: &str) -> String {
        self.checked().first().map_or_default(|&i| self.file_name(template, i))
    }
}

/// `1-20, 45, 60-` as (first, last) pairs; `None` for an open end.
pub fn parse_ranges(text: &str) -> Result<Vec<(u64, Option<u64>)>, RangeError> {
    let mut out = Vec::new();
    for part in text.split([',', ';', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        let bad = || RangeError::Invalid(part.to_owned());
        let range = match part.split_once('-') {
            Some((a, "")) => (a.trim().parse().map_err(|_| bad())?, None),
            Some(("", b)) => (1, Some(b.trim().parse().map_err(|_| bad())?)),
            Some((a, b)) => {
                let (a, b): (u64, u64) = (
                    a.trim().parse().map_err(|_| bad())?,
                    b.trim().parse().map_err(|_| bad())?,
                );
                (a.min(b), Some(a.max(b)))
            }
            None => {
                let n = part.parse().map_err(|_| bad())?;
                (n, Some(n))
            }
        };
        out.push(range);
    }
    if out.is_empty() {
        Err(RangeError::Empty)
    } else {
        Ok(out)
    }
}

/// The page bar for `current` of `total` pages: the first, the last, the current one and its neighbours, with
/// gaps between.
pub fn nav(current: usize, total: usize) -> Vec<Nav> {
    let mut out = Vec::new();
    let mut last = None;
    for p in 0..total {
        if p == 0 || p + 1 == total || p.abs_diff(current) <= 1 {
            if last.is_some_and(|l: usize| p > l + 1) {
                out.push(Nav::Gap);
            }
            out.push(Nav::Page(p));
            last = Some(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: u64, title: &str) -> PlaylistEntry {
        PlaylistEntry {
            number: Some(n),
            id: format!("id{n}"),
            url: format!("https://x/{n}"),
            title: Some(title.to_owned()),
            duration: None,
            channel: None,
            available: true,
        }
    }

    fn picker(n: u64) -> ListPicker {
        let mut p = ListPicker::new("List".into(), Some("Chan".into()), None);
        p.append((1..=n).map(|i| entry(i, &format!("Video {i}"))));
        p
    }

    #[test]
    fn everything_loaded_is_picked_and_later_entries_join() {
        let mut p = picker(60);
        assert_eq!(p.summary(), (60, 2));
        p.toggle(3, false);
        assert!(p.all_loaded());
        p.append((61..=70).map(|i| entry(i, "x")));
        assert_eq!(p.summary().0, 69);
        assert!(!p.is_checked(3));
    }

    #[test]
    fn a_shift_range_sets_every_shown_entry_between() {
        let mut p = picker(10);
        p.set_all(false);
        p.toggle_range(6, 2, true);
        assert_eq!(p.checked(), vec![2, 3, 4, 5, 6]);
        p.toggle_range(3, 4, false);
        assert_eq!(p.checked(), vec![2, 5, 6]);
    }

    #[test]
    fn after_unpicking_all_later_entries_come_unpicked() {
        let mut p = picker(10);
        p.set_all(false);
        p.toggle(0, true);
        p.append([entry(11, "x")]);
        assert_eq!(p.checked(), vec![0]);
    }

    #[test]
    fn drops_entries_already_loaded() {
        let mut p = picker(3);
        assert_eq!(p.append([entry(2, "again"), entry(4, "new")]), 1);
        assert_eq!(p.len(), 4);
    }

    #[test]
    fn numbers_entries_without_one_after_the_last() {
        let mut p = ListPicker::default();
        let mut e = entry(0, "a");
        e.number = None;
        p.append([e.clone()]);
        e.id = "b".into();
        p.append([e]);
        assert_eq!(p.items().iter().map(|i| i.number).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn pages_and_their_rows() {
        let mut p = picker(120);
        assert_eq!(p.pages(), 3);
        p.set_page(2);
        let rows = p.page_rows();
        assert_eq!((rows.len(), rows[0].number, rows[0].index), (20, 101, 100));
        assert_eq!(p.page_span(), (101, 120));
        p.set_page(9);
        assert_eq!(p.page(), 2);
    }

    #[test]
    fn page_checkbox_state() {
        let mut p = picker(60);
        assert_eq!(p.page_check(), PageCheck::All);
        p.toggle(5, false);
        assert_eq!(p.page_check(), PageCheck::Some);
        p.set_page_checked(false);
        assert_eq!(p.page_check(), PageCheck::None);
        assert_eq!(p.summary().0, 10);
    }

    #[test]
    fn filter_pages_the_matches_and_all_acts_on_them() {
        let mut p = picker(30);
        p.set_all(false);
        p.set_filter("video 1");
        assert_eq!(p.visible().len(), 11);
        p.set_all(true);
        assert_eq!(p.summary().0, 11);
        assert!(!p.all_loaded());
        p.set_filter("");
        assert_eq!(p.visible().len(), 30);
    }

    #[test]
    fn unavailable_entries_are_never_picked() {
        let mut p = ListPicker::default();
        let mut gone = entry(2, "[Private video]");
        gone.available = false;
        p.append([entry(1, "a"), gone, entry(3, "c")]);
        assert_eq!(p.checked(), vec![0, 2]);
        p.toggle(1, true);
        assert!(!p.is_checked(1));
        p.set_hide_unavailable(true);
        assert_eq!(p.visible(), vec![0, 2]);
    }

    #[test]
    fn ranges_use_list_numbers() {
        let mut p = picker(80);
        assert_eq!(p.select_range("1-3, 10, 75-"), Ok(10));
        assert_eq!(p.checked().len(), 10);
        assert!(p.is_checked(9) && p.is_checked(79) && !p.is_checked(3));
        p.append([entry(81, "late")]);
        assert!(!p.is_checked(80));
        p.set_filter("video 7");
        assert_eq!(p.select_range("1-100"), Ok(11));
    }

    #[test]
    fn parses_ranges() {
        assert_eq!(
            parse_ranges("1-20, 45 60-"),
            Ok(vec![(1, Some(20)), (45, Some(45)), (60, None)])
        );
        assert_eq!(parse_ranges("-5;9-7"), Ok(vec![(1, Some(5)), (7, Some(9))]));
        assert_eq!(parse_ranges(" , "), Err(RangeError::Empty));
        assert_eq!(parse_ranges("3-x"), Err(RangeError::Invalid("3-x".into())));
    }

    #[test]
    fn page_bar() {
        use Nav::{Gap, Page};
        assert_eq!(nav(0, 1), vec![Page(0)]);
        assert_eq!(nav(0, 3), vec![Page(0), Page(1), Page(2)]);
        assert_eq!(nav(5, 20), vec![Page(0), Gap, Page(4), Page(5), Page(6), Gap, Page(19)]);
        assert_eq!(nav(19, 20), vec![Page(0), Gap, Page(18), Page(19)]);
    }

    #[test]
    fn file_names_pad_to_the_list_length() {
        let mut p = picker(12);
        assert_eq!(p.file_name("{number} - {title} [{id}]", 2), "03 - Video 3 [id3]");
        p.count = Some(1500);
        assert_eq!(p.file_name("", 2), "0003 - Video 3");
        assert_eq!(p.file_name("{channel} / {playlist}", 0), "Chan _ List");
        p.set_all(false);
        p.toggle(4, true);
        assert_eq!(p.preview("{title}"), "Video 5");
    }

    #[test]
    fn revision_grows_on_changes() {
        let mut p = picker(3);
        let r = p.revision;
        p.toggle(0, false);
        assert!(p.revision > r);
    }
}
