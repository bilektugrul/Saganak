//! The numbers beside the sidebar's filters, and the menu that holds most filters while the sidebar is narrow.

use saganak_domain::files::FileCategory;
use saganak_i18n::texts;
use slint::{ComponentHandle, Model};

use super::{Presenter, keep_rows};
use crate::list::{self, Counts, StatusFilter};
use crate::{AppWindow, Labels, MenuEntry};

fn shown(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

impl Presenter {
    /// Counts the downloads of each filter; the categories are those of the list shown.
    pub(super) fn paint_counts(&self, w: &AppWindow) {
        let queues: Vec<String> = self.settings.borrow().queues.iter().map(|q| q.name.clone()).collect();
        let mut guard = self.state.borrow_mut();
        let s = &mut *guard;
        s.counts = list::counts(s.entries(), &s.undo.hidden);
        let deleted = (s.filter.status == StatusFilter::Deleted).then(|| list::counts(&s.deleted, &s.undo.hidden));
        let listed = deleted.as_ref().unwrap_or(&s.counts);
        paint_counts(w, &s.counts, listed, s.deleted.len(), &queues, s.filter.category);
    }

    pub(super) fn filter_picked(&self, id: &str) {
        let Some(w) = self.window() else { return };
        w.set_section(0);
        let Some((kind, key)) = id.split_once(':') else {
            return;
        };
        let index = key.parse().unwrap_or(-1);
        let toggled = |now: i32| if now == index { -1 } else { index };
        match kind {
            "category" => w.invoke_set_category(index),
            "queue" => w.invoke_set_queue_filter(toggled(w.get_queue_filter())),
            "between" => w.invoke_set_between(toggled(w.get_between_filter())),
            _ => w.invoke_set_torrent_filter(key.into()),
        }
    }
}

/// The numbers of all downloads, and of the list shown for the categories.
pub fn paint_counts(
    w: &AppWindow,
    all: &Counts,
    listed: &Counts,
    deleted: usize,
    queues: &[String],
    category: Option<FileCategory>,
) {
    let status = all.status.into_iter().chain([deleted]).map(shown).collect();
    keep_rows(&w.get_status_counts(), status, |m| w.set_status_counts(m));
    let categories = listed.categories.into_iter().map(shown).collect();
    keep_rows(&w.get_category_counts(), categories, |m| w.set_category_counts(m));
    let queues = std::iter::once(None)
        .chain(queues.iter().cloned().map(Some))
        .map(|name| shown(all.queues.get(&name).copied().unwrap_or(0)))
        .collect();
    keep_rows(&w.get_queue_counts(), queues, |m| w.set_queue_counts(m));
    let between = [listed.sent, listed.received].map(shown).to_vec();
    keep_rows(&w.get_between_counts(), between, |m| w.set_between_counts(m));
    let present = list::categories_present(listed, category);
    let present = present.into_iter().map(list::category_index).collect();
    keep_rows(&w.get_categories_present(), present, |m| w.set_categories_present(m));
}

/// The category, queue, torrent and tracker filters as one menu.
pub fn paint_filter_menu(w: &AppWindow) {
    let labels = w.global::<Labels>();
    let entry = |id: String, text: slint::SharedString, chosen: bool| MenuEntry {
        id: id.into(),
        text,
        check: if chosen { 4 } else { 3 },
        ..MenuEntry::default()
    };
    let line = || MenuEntry {
        separator: true,
        ..MenuEntry::default()
    };
    let category = w.get_category_filter();
    let mut entries: Vec<MenuEntry> = std::iter::once(-1)
        .chain(w.get_categories_present().iter())
        .map(|c| entry(format!("category:{c}"), labels.invoke_category(c), c == category))
        .collect();
    if w.get_queue_names().row_count() > 0 {
        let chosen = w.get_queue_filter();
        entries.push(line());
        entries.extend(
            w.get_queue_entries()
                .iter()
                .zip(0..)
                .map(|(q, i)| entry(format!("queue:{i}"), q.text, i == chosen)),
        );
    }
    let (counts, chosen) = (w.get_between_counts(), w.get_between_filter());
    let between = [("between_sent", 0), ("between_received", 1)];
    let between = between
        .into_iter()
        .zip(counts.iter())
        .filter(|((_, i), n)| *n > 0 || *i == chosen);
    let between: Vec<MenuEntry> = between
        .map(|((name, i), _)| entry(format!("between:{i}"), texts().get(name, &[]).into(), i == chosen))
        .collect();
    if !between.is_empty() {
        entries.push(line());
        entries.extend(between);
    }
    let chosen = w.get_torrent_filter();
    for filters in [w.get_torrent_filters(), w.get_tracker_filters()] {
        if filters.row_count() > 0 {
            entries.push(line());
            entries.extend(
                filters
                    .iter()
                    .map(|f| entry(format!("torrent:{}", f.key), f.text, f.key == chosen)),
            );
        }
    }
    keep_rows(&w.get_filter_entries(), entries, |m| w.set_filter_entries(m));
}
