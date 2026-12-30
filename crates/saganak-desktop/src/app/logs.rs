//! The log window: queries the records for the chosen level and search, grouped by day.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::time::Duration;

use saganak_domain::download::DownloadId;
use saganak_domain::log::{LogCategory, LogEntry, LogFilter, LogLevel};
use saganak_i18n::texts;
use slint::{ComponentHandle, Model};

use super::own_window::{self, Follows, Made, follow, let_go, own};
use super::pick::{Ask, pick};
use super::{Presenter, later};
use crate::calendar::{self, Names};
use crate::{DetailState, LogRow, LogState, LogsWindow};

/// The log's place among a torrent's tabs.
const TORRENT_LOG: i32 = 7;

const LEVELS: [LogLevel; 4] = [LogLevel::Debug, LogLevel::Info, LogLevel::Warn, LogLevel::Error];

#[derive(Default)]
struct Page {
    entries: Vec<LogEntry>,
    /// The least important records shown, as a place in `LEVELS`.
    level: i32,
    /// Only the records of this download, with its name.
    download: Option<(i64, String)>,
    /// The latest records of the download shown in the details, and which download they belong to.
    detail_entries: Vec<LogEntry>,
    detail_for: Option<i64>,
    expanded: BTreeSet<i64>,
    search: String,
    debounce: Option<slint::Timer>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
}

const fn level_code(l: LogLevel) -> i32 {
    match l {
        LogLevel::Debug => 0,
        LogLevel::Info => 1,
        LogLevel::Warn => 2,
        LogLevel::Error => 3,
    }
}

const fn category_code(c: LogCategory) -> i32 {
    match c {
        LogCategory::Queue => 0,
        LogCategory::Probe => 1,
        LogCategory::Connection => 2,
        LogCategory::Http => 3,
        LogCategory::Network => 4,
        LogCategory::Storage => 5,
        LogCategory::System => 6,
        LogCategory::Torrent => 7,
    }
}

/// The records the window shows now, by its level, its search and its download.
fn shown_filter() -> LogFilter {
    PAGE.with_borrow(|p| LogFilter {
        min_level: LEVELS[usize::try_from(p.level).unwrap_or(0).min(3)],
        search: p.search.clone(),
        download_id: p.download.as_ref().map(|(id, _)| DownloadId(*id)),
        ..LogFilter::default()
    })
}

fn hides_some(filter: &LogFilter) -> bool {
    filter.min_level != LogLevel::Debug || !filter.search.trim().is_empty() || filter.download_id.is_some()
}

/// Day headers and records, newest first; `day` is 0 today, 1 yesterday, 2 an older date in `date`.
pub fn rows(entries: &[LogEntry], expanded: &BTreeSet<i64>, names: &Names) -> Vec<LogRow> {
    let today = calendar::today();
    let mut out = Vec::with_capacity(entries.len() + 8);
    let mut last = None;
    for e in entries {
        let Some(at) = calendar::local(e.time) else { continue };
        let date = at.date();
        if last != Some(date) {
            last = Some(date);
            let ago = (today - date).get_days();
            out.push(LogRow {
                header: true,
                day: if ago == 0 {
                    0
                } else if ago == 1 {
                    1
                } else {
                    2
                },
                date: names.medium(date).into(),
                ..LogRow::default()
            });
        }
        let detail = e.detail.as_deref().unwrap_or_default();
        out.push(LogRow {
            header: false,
            id: i32::try_from(e.id).unwrap_or(0),
            time: at.strftime("%H:%M:%S").to_string().into(),
            level: level_code(e.level),
            category: category_code(e.category),
            repeat: i32::try_from(e.repeat).unwrap_or(0),
            title: e.title.as_deref().unwrap_or_default().into(),
            message: e.message.as_str().into(),
            detail: detail.into(),
            first_line: detail.lines().next().unwrap_or_default().into(),
            expanded: expanded.contains(&e.id),
            of_download: e.download_id.is_some(),
            ..LogRow::default()
        });
    }
    out
}

fn show_filter(w: &LogsWindow) {
    let s = w.global::<LogState>();
    let (level, search, name) = PAGE.with_borrow(|p| {
        let name = p.download.as_ref().map(|(_, name)| name.clone());
        (p.level, p.search.clone(), name.unwrap_or_default())
    });
    s.set_level(level);
    s.set_query(search.into());
    s.set_download_name(name.into());
}

impl Made for LogsWindow {
    fn make(p: &Rc<Presenter>) -> Option<Self> {
        let w = Self::new().ok()?;
        p.connect_logs_window(&w);
        show_filter(&w);
        Some(w)
    }
}

impl Follows for LogsWindow {
    fn renew(&self, p: &Presenter) {
        p.refresh_logs();
    }

    fn leave_questions(&self) {
        self.invoke_leave_questions();
    }
}

impl Presenter {
    pub(super) fn open_logs(self: &Rc<Self>) {
        self.show_own::<LogsWindow>(true);
    }

    /// Opens the log with only this download's records, unless a question is open there.
    fn open_logs_of(self: &Rc<Self>, id: DownloadId, name: String) {
        let asking = own::<LogsWindow>().is_some_and(|w| w.get_boxed());
        if !asking {
            self.filter_logs(|p| {
                p.level = 0;
                p.search.clear();
                p.debounce = None;
                p.download = Some((id.0, name));
            });
        }
        self.open_logs();
    }

    #[allow(clippy::unused_self)]
    fn close_logs(&self) {
        let Some(w) = own::<LogsWindow>() else { return };
        let_go(w);
        PAGE.with_borrow_mut(|p| {
            p.entries = Vec::new();
            p.search.clear();
            p.debounce = None;
            p.download = None;
            let left: BTreeSet<i64> = p.detail_entries.iter().map(|e| e.id).collect();
            p.expanded.retain(|id| left.contains(id));
        });
    }

    pub(super) fn dress_logs_window(&self, w: &LogsWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
        w.global::<LogState>().set_verbose(self.settings.borrow().verbose_log);
    }

    fn connect_logs_window(self: &Rc<Self>, w: &LogsWindow) {
        crate::menu_keys::install(&w.global());
        follow(w);
        Self::connect_logs(&w.global(), &self.on());
        w.on_window_key(|action| super::with_presenter(|p| p.window_key(&action)));
        w.on_cancelled(|| super::with_presenter(|p| p.close_logs()));
        w.window().on_close_requested(|| {
            later(|p| p.close_logs());
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// Changes which records are shown and loads those.
    fn filter_logs(&self, change: impl FnOnce(&mut Page)) {
        PAGE.with_borrow_mut(change);
        if let Some(w) = own::<LogsWindow>() {
            show_filter(&w);
        }
        self.refresh_logs();
    }

    /// Reloads the records while somebody can see the window.
    pub(super) fn refresh_logs(&self) {
        if own_window::unseen::<LogsWindow>() {
            return;
        }
        let filter = shown_filter();
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let entries = service.logger().query(&filter);
            later(move |p| p.logs_loaded(entries, &filter));
        });
    }

    /// Loads the latest records of the download in the details while its log is open; `force` reloads the same one's.
    pub(super) fn refresh_detail_logs(&self, force: bool) {
        if super::desktop::unseen() {
            return;
        }
        let id = self.selected().filter(|_| self.detail_log_open()).map(|d| d.0);
        let before = PAGE.with_borrow_mut(|p| std::mem::replace(&mut p.detail_for, id));
        let Some(id) = id else { return };
        if before != Some(id) {
            self.detail_logs_loaded(Some(id), Vec::new());
        } else if !force {
            return;
        }
        let filter = LogFilter {
            download_id: Some(DownloadId(id)),
            min_level: LogLevel::Info,
            limit: 50,
            ..LogFilter::default()
        };
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let entries = service.logger().query(&filter);
            later(move |p| p.detail_logs_loaded(Some(id), entries));
        });
    }

    fn detail_log_open(&self) -> bool {
        self.window().is_some_and(|w| {
            let t = w.global::<crate::TorrentDetailState>();
            w.get_details_open()
                && if t.get_torrent() {
                    t.get_tab() == TORRENT_LOG
                } else {
                    w.global::<DetailState>().get_tab() == super::details::LOG
                }
        })
    }

    fn detail_logs_loaded(&self, id: Option<i64>, entries: Vec<LogEntry>) {
        if PAGE.with_borrow(|p| p.detail_for) != id {
            return;
        }
        PAGE.with_borrow_mut(|p| p.detail_entries = entries);
        self.show_detail_logs();
    }

    pub(super) fn show_detail_logs(&self) {
        let Some(w) = self.window() else { return };
        let names = Names::new(&texts());
        let mut list = PAGE.with_borrow(|p| rows(&p.detail_entries, &p.expanded, &names));
        list.retain(|r| !r.header);
        let state = w.global::<DetailState>();
        super::keep_rows(&state.get_log_rows(), list, |m| state.set_log_rows(m));
    }

    /// Opens the log with only the download in the details.
    pub(super) fn show_all_logs(self: &Rc<Self>) {
        let Some(id) = self.selected() else { return };
        let name = self.download(id).map_or_default(|d| d.file_name);
        self.open_logs_of(id, name);
    }

    pub(super) fn log_clear_download(&self) {
        self.filter_logs(|p| p.download = None);
    }

    fn logs_loaded(&self, entries: Vec<LogEntry>, filter: &LogFilter) {
        let Some(w) = own::<LogsWindow>() else { return };
        if *filter != shown_filter() {
            return;
        }
        PAGE.with_borrow_mut(|p| p.entries = entries);
        w.global::<LogState>().set_filtered(hides_some(filter));
        self.show_logs();
    }

    pub(super) fn log_clear_filters(&self) {
        self.filter_logs(|p| {
            p.level = 0;
            p.search.clear();
            p.debounce = None;
            p.download = None;
        });
    }

    fn show_logs(&self) {
        let Some(w) = own::<LogsWindow>() else { return };
        let names = Names::new(&texts());
        let s = w.global::<LogState>();
        let mut list = PAGE.with_borrow(|p| {
            let known: HashSet<DownloadId> = self.state.borrow().items.iter().map(|d| d.id).collect();
            let gone: HashSet<i32> = p
                .entries
                .iter()
                .filter(|e| e.download_id.is_none_or(|id| !known.contains(&id)))
                .filter_map(|e| i32::try_from(e.id).ok())
                .collect();
            let mut list = rows(&p.entries, &p.expanded, &names);
            for r in list.iter_mut().filter(|r| !r.header) {
                r.can_show = !gone.contains(&r.id);
            }
            list
        });
        if !list.is_empty() {
            list.push(LogRow {
                header: true,
                day: 3,
                ..LogRow::default()
            });
        }
        s.set_loaded(true);
        super::keep_rows(&s.get_rows(), list, |m| s.set_rows(m));
    }

    /// Walks the records, or does something with the chosen one.
    pub(super) fn log_key(&self, key: &str) {
        let Some(w) = own::<LogsWindow>() else { return };
        let s = w.global::<LogState>();
        let chosen = s.get_selected();
        let records: Vec<(usize, i32)> = s
            .get_rows()
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.header)
            .map(|(i, r)| (i, r.id))
            .collect();
        let at = records.iter().position(|(_, id)| *id == chosen);
        let last = records.len().saturating_sub(1);
        let to = match key {
            "up" => at.map_or(0, |i| i.saturating_sub(1)),
            "down" => at.map_or(0, |i| (i + 1).min(last)),
            "home" => 0,
            "end" => last,
            "menu" => at.unwrap_or(0),
            "toggle" if at.is_some() => return self.log_toggled(chosen),
            "copy" if at.is_some() => return self.log_copy(chosen, false),
            _ => return,
        };
        s.set_menu_for(-1);
        if let Some((row, id)) = records.get(to) {
            s.set_selected(*id);
            s.set_reveal_row(i32::try_from(*row).unwrap_or(0));
            s.set_reveal(s.get_reveal().wrapping_add(1));
            if key == "menu" {
                s.set_menu_for(*id);
            }
        }
    }

    fn log_entry(id: i32) -> Option<LogEntry> {
        PAGE.with_borrow(|p| {
            p.entries
                .iter()
                .chain(&p.detail_entries)
                .find(|e| e.id == i64::from(id))
                .cloned()
        })
    }

    pub(super) fn log_show_download(&self, id: i32) {
        if let Some(download) = Self::log_entry(id).and_then(|e| e.download_id) {
            self.show_window();
            self.show_download(download);
        }
    }

    pub(super) fn log_only_download(&self, id: i32) {
        let Some(entry) = Self::log_entry(id) else { return };
        if let Some(download) = entry.download_id {
            self.filter_logs(|p| p.download = Some((download.0, entry.title.unwrap_or_default())));
        }
    }

    /// The same from the details in the main window.
    pub(super) fn log_only_of_panel(self: &Rc<Self>, id: i32) {
        let Some(entry) = Self::log_entry(id) else { return };
        if let Some(download) = entry.download_id {
            self.open_logs_of(download, entry.title.unwrap_or_default());
        }
    }

    pub(super) fn log_level_picked(&self, level: i32) {
        self.filter_logs(|p| p.level = level);
    }

    pub(super) fn log_search_edited(self: &Rc<Self>, text: String) {
        let timer = slint::Timer::default();
        let weak = Rc::downgrade(self);
        timer.start(slint::TimerMode::SingleShot, Duration::from_millis(250), move || {
            if let Some(p) = weak.upgrade() {
                p.refresh_logs();
            }
        });
        PAGE.with_borrow_mut(|p| {
            p.search = text;
            p.debounce = Some(timer);
        });
    }

    pub(super) fn log_toggled(&self, id: i32) {
        let id = i64::from(id);
        PAGE.with_borrow_mut(|p| {
            if !p.expanded.remove(&id) {
                p.expanded.insert(id);
            }
        });
        self.show_logs();
        self.show_detail_logs();
    }

    /// Copies the message; with its details, the time and those as well.
    #[allow(clippy::unused_self)]
    pub(super) fn log_copy(&self, id: i32, detailed: bool) {
        let Some(e) = Self::log_entry(id) else { return };
        let text = if detailed {
            let time = calendar::local(e.time).map_or_else(String::new, |z| z.strftime("%H:%M:%S").to_string());
            format!("{time} {}\n{}", e.message, e.detail.unwrap_or_default())
        } else {
            e.message
        };
        crate::clipboard::set_text(&text);
    }

    #[allow(clippy::unused_self)]
    pub(super) fn log_export(&self) {
        let Some(w) = own::<LogsWindow>() else { return };
        let filter = shown_filter();
        let header = vec![format!("Sağanak {} · {}", crate::version::label(), os_name())];
        let name = format!("saganak-log-{}.txt", jiff::Zoned::now().strftime("%Y%m%d-%H%M%S"));
        let dialog = rfd::AsyncFileDialog::new()
            .set_file_name(&name)
            .add_filter("Text", &["txt"]);
        pick(w.window(), dialog, Ask::Save, move |p, target| {
            let dir = crate::platform::data_dir().join("exports");
            let service = p.service.clone();
            p.rt.spawn_blocking(move || {
                let Ok(made) = service.logger().export(&filter, &header, &dir) else {
                    return;
                };
                if std::fs::copy(&made, &target).is_ok() {
                    let _ = std::fs::remove_file(&made);
                    crate::platform::show_in_folder(&target);
                } else {
                    crate::platform::show_in_folder(&made);
                }
            });
        });
    }

    pub(super) fn log_clear(&self) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            service.logger().clear().await;
            later(|p| p.refresh_logs());
        });
    }
}

/// Reloads the open log whenever records are written.
pub fn watch(presenter: &Rc<Presenter>) {
    let mut version = presenter.service.logger().version();
    presenter.rt.spawn(async move {
        while version.changed().await.is_ok() {
            later(|p| {
                p.refresh_logs();
                p.refresh_detail_logs(true);
            });
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
}

fn os_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_holds_what_the_page_shows() {
        let with = |change: fn(&mut Page)| {
            PAGE.with_borrow_mut(|p| {
                *p = Page::default();
                change(p);
            });
            shown_filter()
        };
        assert!(!hides_some(&with(|_| {})));
        let warnings = with(|p| p.level = 2);
        assert_eq!(warnings.min_level, LogLevel::Warn);
        assert!(hides_some(&warnings));
        assert!(
            !hides_some(&with(|p| p.search = "  ".into())),
            "spaces look for nothing"
        );
        assert!(hides_some(&with(|p| p.search = "refused".into())));
        let one = with(|p| p.download = Some((7, "disk.iso".into())));
        assert_eq!(one.download_id, Some(DownloadId(7)));
        assert!(hides_some(&one));
    }
}
