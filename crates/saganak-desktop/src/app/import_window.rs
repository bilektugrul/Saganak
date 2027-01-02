//! The window that imports from another app: what comes in, which downloads and settings, and how it went.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rfd::AsyncFileDialog;
use saganak_domain::format;
use saganak_domain::import::{SecretKind, SettingKey, Unsupported};
use saganak_i18n::texts;
use saganak_service::import::{
    Choices, Found, Import, ImportPlan, ImportReport, LeftOut, Outcome, Part, PlanItem, Why, read_error_text,
    unsupported_text,
};
use slint::{ComponentHandle, Global, Model};

use super::own_window::{self, Follows, Made, follow, let_go, own};
use super::pick::{Ask, pick};
use super::{Presenter, keep_rows, later};
use crate::{ImportLeft, ImportMissing, ImportPart, ImportSetting, ImportState, ImportWindow, SettingsIndex, TickRow};

const WHAT: i32 = 0;
const DOWNLOADS: i32 = 1;
const SETTINGS: i32 = 2;
const RUNS: i32 = 3;
const DONE: i32 = 4;

/// The kinds of `ImportPart` in `import_window.slint`.
const PARTS: [(i32, Part); 8] = [
    (0, Part::UnfinishedTorrents),
    (1, Part::FinishedTorrents),
    (2, Part::UnfinishedDownloads),
    (3, Part::FinishedDownloads),
    (4, Part::Queues),
    (5, Part::Categories),
    (7, Part::Rules),
    (8, Part::Banned),
];
const KIND_SETTINGS: i32 = 6;
const KIND_PASSWORD: i32 = 9;
const KIND_COOKIES: i32 = 10;

/// How many names are listed for each reason something stayed behind.
const NAMES: usize = 5;

/// Taking the import back, from the window that shows it.
#[derive(Default)]
enum Undo {
    #[default]
    Not,
    Runs,
    Done(String),
}

struct Page {
    found: Found,
    import: Option<Arc<Import>>,
    problem: String,
    running: bool,
    choices: Choices,
    with_settings: bool,
    plan: Option<ImportPlan>,
    /// Answers to an earlier question are dropped.
    turn: u32,
    busy: bool,
    filter: usize,
    query: String,
    /// The entries the rows stand for.
    shown: Vec<usize>,
    /// The row ticked last, where a Shift range starts.
    anchor: Option<usize>,
    step: i32,
    stop: Arc<AtomicBool>,
    done: (usize, usize),
    report: Option<ImportReport>,
    undo: Undo,
}

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn with_page<R>(f: impl FnOnce(&mut Page) -> R) -> Option<R> {
    PAGE.with_borrow_mut(|p| p.as_mut().map(f))
}

/// Whether an import goes on now.
pub(super) fn importing() -> bool {
    with_page(|p| p.step == RUNS).unwrap_or_default()
}

fn int(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

const fn skipped(item: &PlanItem) -> bool {
    matches!(item.outcome, Outcome::Skipped(_))
}

fn has_problem(item: &PlanItem) -> bool {
    match item.outcome {
        Outcome::Skipped(_) => true,
        Outcome::Checked { found, wanted } => found < wanted,
        _ => false,
    }
}

const fn finished(part: Part) -> bool {
    matches!(part, Part::FinishedTorrents | Part::FinishedDownloads)
}

/// Whether the entry is among those of the filter: all, unfinished, finished, with a problem.
fn in_filter(item: &PlanItem, filter: usize) -> bool {
    match filter {
        0 => true,
        1 => !finished(item.part),
        2 => finished(item.part),
        _ => has_problem(item),
    }
}

/// Where the setting is in the settings, whose title it is shown by.
const fn anchor(key: SettingKey) -> &'static str {
    match key {
        SettingKey::TorrentDir => "torrents-folder",
        SettingKey::IncompleteDir => "torrents-incomplete",
        SettingKey::Layout => "torrents-layout",
        SettingKey::StartNow => "torrents-start-now",
        SettingKey::Preallocate => "torrents-preallocate",
        SettingKey::PartExtension => "torrents-part",
        SettingKey::ExcludedNames => "torrents-excluded",
        SettingKey::DownLimit => "bittorrent-download-limit",
        SettingKey::UpLimit => "bittorrent-upload-limit",
        SettingKey::MaxDownloads => "bittorrent-at-once",
        SettingKey::MaxSeeds => "bittorrent-max-seeds",
        SettingKey::MaxActive => "bittorrent-max-active",
        SettingKey::IgnoreSlow => "bittorrent-ignore-slow",
        SettingKey::SlowDown => "bittorrent-slow-down",
        SettingKey::SlowUp => "bittorrent-slow-up",
        SettingKey::SlowSecs => "bittorrent-slow-secs",
        SettingKey::Dht => "bittorrent-dht",
        SettingKey::Lsd => "bittorrent-lsd",
        SettingKey::Protocol => "bittorrent-protocol",
        SettingKey::Encryption => "bittorrent-encryption",
        SettingKey::Anonymous => "bittorrent-anonymous",
        SettingKey::MaxPeers => "connection-torrent-peers",
        SettingKey::MaxChecking => "bittorrent-checking",
        SettingKey::HashThreads => "bittorrent-hashing-threads",
        SettingKey::OpenFiles => "bittorrent-open-files",
        SettingKey::HttpAnnounces => "bittorrent-announces",
        SettingKey::TrackerTimeout => "bittorrent-stop-secs",
        SettingKey::ValidateHttps => "bittorrent-validate-https",
        SettingKey::AnnounceIp => "bittorrent-announce-ip",
        SettingKey::ExtraTrackers => "bittorrent-extra-trackers",
        SettingKey::PublicTrackers => "bittorrent-public-trackers",
        SettingKey::IpFilter => "bittorrent-ip-filter",
        SettingKey::IpFilterUrl => "bittorrent-ip-filter-url",
        SettingKey::FilterTrackers => "bittorrent-filter-trackers",
        SettingKey::Incoming => "connection-torrent-incoming",
        SettingKey::Port => "connection-torrent-port",
        SettingKey::PortForwarding => "connection-torrent-upnp",
        SettingKey::Adapter => "connection-torrent-adapter",
        SettingKey::SpeedLimit => "speed-total-speed-limit-kb",
        SettingKey::Connections => "connection-default-connections",
        SettingKey::UserAgent => "connection-user-agents",
        SettingKey::Clipboard => "general-clipboard-detection",
        SettingKey::CloseToTray => "general-close-to-tray",
        SettingKey::Folder => "files-default-location",
        SettingKey::ShareLimits | SettingKey::Proxy | SettingKey::Dns => "",
    }
}

fn setting_title(w: &ImportWindow, key: SettingKey) -> String {
    match key {
        SettingKey::ShareLimits => texts().get("import_set_share", &[]),
        SettingKey::Proxy => texts().get("import_set_proxy", &[]),
        SettingKey::Dns => texts().get("import_set_dns", &[]),
        _ => {
            let entries = SettingsIndex::get(w).get_entries();
            let found = entries.iter().find(|e| e.anchor.as_str() == anchor(key));
            found.map_or_else(|| key.to_string(), |e| e.title.to_string())
        }
    }
}

fn unsupported(all: &BTreeMap<Unsupported, u32>) -> String {
    let lines = all.iter().map(|(what, count)| match count {
        1 => unsupported_text(*what),
        count => format!("{} ({count})", unsupported_text(*what)),
    });
    lines.collect::<Vec<_>>().join(", ")
}

/// What stayed behind, by reason, with the first few names.
fn left(all: &[LeftOut]) -> Vec<ImportLeft> {
    let mut groups: Vec<(Why, Vec<&str>)> = Vec::new();
    for one in all {
        match groups.iter_mut().find(|(why, _)| *why == one.why) {
            Some((_, names)) => names.push(&one.name),
            None => groups.push((one.why, vec![one.name.as_str()])),
        }
    }
    let private = texts().get("import_report_private", &[]);
    let listed = |names: &[&str]| {
        let first = names.iter().take(NAMES);
        let first: Vec<&str> = first
            .map(|n| if n.is_empty() { private.as_str() } else { *n })
            .collect();
        match names.len().saturating_sub(NAMES) {
            0 => first.join(", "),
            more => format!("{} +{more}", first.join(", ")),
        }
    };
    groups
        .iter()
        .map(|(why, names)| ImportLeft {
            why: why.text().into(),
            names: listed(names).into(),
        })
        .collect()
}

impl Page {
    fn new(found: Found, import: Option<Arc<Import>>) -> Self {
        Self {
            found,
            import,
            problem: String::new(),
            running: false,
            choices: Choices::default(),
            with_settings: true,
            plan: None,
            turn: 0,
            busy: true,
            filter: 0,
            query: String::new(),
            shown: Vec::new(),
            anchor: None,
            step: WHAT,
            stop: Arc::default(),
            done: (0, 0),
            report: None,
            undo: Undo::Not,
        }
    }

    fn items(&self) -> &[PlanItem] {
        self.plan.as_ref().map_or(&[], |p| &p.items)
    }

    /// The entries of the parts that come in.
    fn candidates(&self) -> impl Iterator<Item = (usize, &PlanItem)> {
        let items = self.items().iter().enumerate();
        items.filter(move |(_, item)| self.choices.parts.contains(&item.part))
    }

    fn chosen(&self) -> impl Iterator<Item = &PlanItem> {
        self.items().iter().filter(move |item| item.chosen(&self.choices))
    }

    /// The first choice: everything but what has to be asked for.
    fn choose_first(&mut self, plan: &ImportPlan) {
        let parts = PARTS.iter().map(|(_, part)| *part);
        self.choices.parts = parts.filter(|part| *part != Part::Categories).collect();
        let safe = plan.settings.iter().filter(|s| !s.risky);
        self.choices.settings = safe.map(|s| s.key).collect();
    }

    fn has_settings_step(&self) -> bool {
        self.with_settings && self.plan.as_ref().is_some_and(|p| !p.settings.is_empty())
    }

    /// The step after this one; `RUNS` starts the import.
    fn next_step(&self) -> i32 {
        if self.step < DOWNLOADS && self.candidates().next().is_some() {
            DOWNLOADS
        } else if self.step < SETTINGS && self.has_settings_step() {
            SETTINGS
        } else {
            RUNS
        }
    }

    fn can_go_on(&self) -> bool {
        let Some(import) = self.import.as_ref().filter(|_| !self.busy && self.plan.is_some()) else {
            return false;
        };
        let on = |part: Part| self.choices.parts.contains(&part);
        let bundle = &import.bundle;
        self.next_step() != RUNS
            || self.chosen().next().is_some()
            || self.has_settings_step() && !self.choices.settings.is_empty()
            || on(Part::Rules) && !bundle.rules.is_empty()
            || on(Part::Banned) && !bundle.banned.is_empty()
            || bundle.queues.iter().any(|q| on(queue_part(q.from_category)))
    }

    fn part_detail(&self, part: Part, import: &Import, decimal: char) -> Option<String> {
        let bundle = &import.bundle;
        let count = match part {
            Part::Queues | Part::Categories => {
                let queues = bundle.queues.iter();
                queues.filter(|q| queue_part(q.from_category) == part).count()
            }
            Part::Rules => bundle.rules.len(),
            Part::Banned => bundle.banned.len(),
            _ => {
                let all = self.items().iter().filter(|item| item.part == part);
                all.clone().next()?;
                let able = all.filter(|item| !skipped(item));
                let (count, size) = able.fold((0_usize, 0_u64), |(n, sum), item| {
                    (n + 1, sum.saturating_add(item.size.unwrap_or(0)))
                });
                return Some(if size > 0 {
                    format!("{count} · {}", format::bytes(size, decimal))
                } else {
                    count.to_string()
                });
            }
        };
        (count > 0).then(|| count.to_string())
    }

    fn parts(&self, decimal: char) -> Vec<ImportPart> {
        let (Some(import), Some(plan)) = (&self.import, &self.plan) else {
            return Vec::new();
        };
        let mut rows: Vec<ImportPart> = PARTS
            .iter()
            .filter_map(|(kind, part)| {
                Some(ImportPart {
                    kind: *kind,
                    detail: self.part_detail(*part, import, decimal)?.into(),
                    on: self.choices.parts.contains(part),
                })
            })
            .collect();
        if !plan.settings.is_empty() {
            rows.push(ImportPart {
                kind: KIND_SETTINGS,
                detail: plan.settings.len().to_string().into(),
                on: self.with_settings,
            });
        }
        for (kind, secret) in [
            (KIND_PASSWORD, SecretKind::ProxyPassword),
            (KIND_COOKIES, SecretKind::Cookies),
        ] {
            let count = import.bundle.secrets.iter().filter(|s| s.kind == secret).count();
            if count > 0 {
                rows.push(ImportPart {
                    kind,
                    detail: count.to_string().into(),
                    on: self.choices.secrets.contains(&secret),
                });
            }
        }
        rows.sort_by_key(|row| row.kind);
        rows
    }

    /// Works out which entries the filter and the search leave.
    fn filter_rows(&mut self) {
        let query = self.query.trim().to_lowercase();
        let fits = |item: &PlanItem| {
            in_filter(item, self.filter) && (query.is_empty() || item.name.to_lowercase().contains(&query))
        };
        let shown = self
            .candidates()
            .filter(|(_, item)| fits(item))
            .map(|(i, _)| i)
            .collect();
        self.shown = shown;
        self.anchor = None;
    }

    fn rows(&self, decimal: char) -> Vec<TickRow> {
        let items = self.items();
        self.shown
            .iter()
            .zip(0..)
            .map(|(i, index)| {
                let item = &items[*i];
                let size = item.size.map_or_default(|size| format::bytes(size, decimal));
                let outcome = item.outcome.text();
                TickRow {
                    index,
                    label: format!("{}, {size}, {outcome}", item.name).into(),
                    text: item.name.as_str().into(),
                    second: size.into(),
                    third: outcome.into(),
                    available: !skipped(item),
                    checked: item.chosen(&self.choices),
                    ..TickRow::default()
                }
            })
            .collect()
    }

    /// Ticks or clears the entries of these rows.
    fn tick(&mut self, rows: RangeInclusive<usize>, on: bool) {
        let Some(plan) = &self.plan else { return };
        for i in self.shown.iter().take(rows.end() + 1).skip(*rows.start()) {
            let item = &plan.items[*i];
            if skipped(item) {
                continue;
            }
            let (list, adds) = if item.ticked {
                (&mut self.choices.skip, !on)
            } else {
                (&mut self.choices.take, on)
            };
            if adds {
                list.insert(item.key.clone());
            } else {
                list.remove(&item.key);
            }
        }
    }

    /// The box over the rows: 0 none of them, 1 some, 2 all.
    fn all_box(&self) -> i32 {
        let items = self.items();
        let able = self.shown.iter().map(|i| &items[*i]).filter(|item| !skipped(item));
        let (mut on, mut off) = (false, false);
        for item in able {
            if item.chosen(&self.choices) {
                on = true;
            } else {
                off = true;
            }
        }
        match (on, off) {
            (true, false) => 2,
            (true, true) => 1,
            (false, _) => 0,
        }
    }

    fn settings(&self, w: &ImportWindow, risky: bool) -> Vec<ImportSetting> {
        let all = self.plan.iter().flat_map(|p| &p.settings);
        all.filter(|s| s.risky == risky)
            .map(|s| ImportSetting {
                title: setting_title(w, s.key).into(),
                now: s.now_text().into(),
                next: s.next_text().into(),
                on: self.choices.settings.contains(&s.key),
            })
            .collect()
    }
}

const fn queue_part(from_category: bool) -> Part {
    if from_category { Part::Categories } else { Part::Queues }
}

impl Made for ImportWindow {
    fn make(p: &Rc<Presenter>) -> Option<Self> {
        let w = Self::new().ok()?;
        p.connect_import_window(&w);
        Some(w)
    }
}

impl Follows for ImportWindow {
    fn renew(&self, p: &Presenter) {
        p.show_import();
    }

    fn leave_questions(&self) {
        self.invoke_leave_questions();
    }
}

impl Presenter {
    /// Opens the window for an app that was found, read already or not. One that is importing only comes to the front.
    pub(super) fn open_import(self: &Rc<Self>, found: Found, import: Option<Arc<Import>>) {
        if !importing() {
            PAGE.with_borrow_mut(|page| {
                let turn = page.as_ref().map_or(0, |old| {
                    old.stop.store(true, Ordering::Relaxed);
                    old.turn + 1
                });
                *page = Some(Page {
                    turn,
                    ..Page::new(found, import)
                });
            });
            self.import_prepare();
        }
        self.show_own::<ImportWindow>(true);
        self.show_import();
    }

    /// Reads the app's data when that wasn't done yet, and works out what would come in.
    fn import_prepare(&self) {
        let asked = with_page(|p| {
            p.turn += 1;
            p.busy = true;
            (
                p.turn,
                p.found.clone(),
                p.import.clone(),
                p.choices.clone(),
                Arc::clone(&p.stop),
            )
        });
        let Some((turn, found, import, choices, stop)) = asked else {
            return;
        };
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let running = service.import_source_running(found.app);
            let read = match import {
                Some(import) => Ok(import),
                None => service.import_read(&found, &stop),
            };
            let answer = read
                .map(|import| {
                    let plan = service.import_plan(&import, &choices);
                    (import, plan)
                })
                .map_err(|e| read_error_text(&e, found.app));
            later(move |p| p.import_prepared(turn, running, answer));
        });
    }

    fn import_prepared(&self, turn: u32, running: bool, answer: Result<(Arc<Import>, ImportPlan), String>) {
        with_page(|p| {
            if p.turn != turn {
                return;
            }
            p.busy = false;
            p.running = running;
            match answer {
                Ok((import, plan)) => {
                    if p.plan.is_none() {
                        p.choose_first(&plan);
                    }
                    p.import = Some(import);
                    p.plan = Some(plan);
                    p.filter_rows();
                }
                Err(problem) => p.problem = problem,
            }
        });
        self.show_import();
    }

    /// Puts everything on the window.
    #[allow(clippy::unused_self)]
    pub(super) fn show_import(&self) {
        if own_window::unseen::<ImportWindow>() {
            return;
        }
        let Some(w) = own::<ImportWindow>() else { return };
        let decimal = texts().decimal();
        with_page(|p| {
            let s = ImportState::get(&w);
            s.set_app(p.found.app.label().into());
            s.set_running(p.running);
            s.set_busy(p.busy);
            s.set_problem(p.problem.as_str().into());
            keep_rows(&s.get_parts(), p.parts(decimal), |m| s.set_parts(m));
            let bundle = p.import.as_ref().map(|i| &i.bundle);
            s.set_unsupported(bundle.map_or_default(|b| unsupported(&b.unsupported)).into());
            s.set_private_trackers(p.plan.as_ref().is_some_and(|plan| plan.private_trackers));
            s.set_check_all(p.choices.check_all);
            let missing = p.plan.iter().flat_map(|plan| &plan.missing);
            let missing = missing.map(|m| ImportMissing {
                root: m.root.as_str().into(),
                items: int(m.items),
            });
            keep_rows(&s.get_missing(), missing.collect(), |m| s.set_missing(m));
            keep_rows(&s.get_settings(), p.settings(&w, false), |m| s.set_settings(m));
            keep_rows(&s.get_careful(), p.settings(&w, true), |m| s.set_careful(m));
            s.set_filter(int(p.filter));
            let counts = (0..4).map(|f| int(p.candidates().filter(|(_, item)| in_filter(item, f)).count()));
            keep_rows(&s.get_filter_counts(), counts.collect(), |m| s.set_filter_counts(m));
            keep_rows(&s.get_rows(), p.rows(decimal), |m| s.set_rows(m));
            show_chosen(&s, p, decimal);
            show_result(&s, p);
            s.set_step(p.step);
        });
    }

    fn import_changed(&self, change: impl FnOnce(&mut Page)) {
        with_page(change);
        self.show_import();
    }

    fn import_part(&self, kind: i32, on: bool) {
        self.import_changed(|p| {
            let secret = match kind {
                KIND_PASSWORD => Some(SecretKind::ProxyPassword),
                KIND_COOKIES => Some(SecretKind::Cookies),
                _ => None,
            };
            if kind == KIND_SETTINGS {
                p.with_settings = on;
            } else if let Some(secret) = secret {
                set(&mut p.choices.secrets, secret, on);
                if secret == SecretKind::ProxyPassword && on {
                    p.choices.settings.insert(SettingKey::Proxy);
                }
            } else if let Some((_, part)) = PARTS.iter().find(|(k, _)| *k == kind) {
                set(&mut p.choices.parts, *part, on);
                p.filter_rows();
            }
        });
    }

    fn import_check_all(&self, on: bool) {
        with_page(|p| p.choices.check_all = on);
        self.import_prepare();
        self.show_import();
    }

    #[allow(clippy::unused_self)]
    fn import_show_folder(&self, row: i32) {
        let Some(w) = own::<ImportWindow>() else { return };
        let root = with_page(|p| {
            let missing = &p.plan.as_ref()?.missing;
            Some(missing.get(usize::try_from(row).ok()?)?.root.clone())
        });
        let Some(root) = root.flatten() else { return };
        pick(w.window(), AsyncFileDialog::new(), Ask::Folder, move |p, dir| {
            with_page(|page| {
                page.choices.folders.retain(|(there, _)| *there != root);
                page.choices.folders.push((root, dir.to_string_lossy().into_owned()));
            });
            p.import_prepare();
            p.show_import();
        });
    }

    fn import_tick_row(&self, row: i32, on: bool, shift: bool) {
        let Ok(row) = usize::try_from(row) else { return };
        self.import_tick(|p| {
            let from = p.anchor.filter(|_| shift).unwrap_or(row);
            p.tick(from.min(row)..=from.max(row), on);
            p.anchor = Some(row);
        });
    }

    fn import_tick_all(&self, always: bool) {
        self.import_tick(|p| {
            let on = always || p.all_box() != 2;
            p.tick(0..=p.shown.len(), on);
        });
    }

    /// Changes ticks, and only the rows they belong to.
    #[allow(clippy::unused_self)]
    fn import_tick(&self, change: impl FnOnce(&mut Page)) {
        let Some(w) = own::<ImportWindow>() else { return };
        with_page(|p| {
            change(p);
            let s = ImportState::get(&w);
            let (rows, items) = (s.get_rows(), p.items());
            for (row, i) in p.shown.iter().enumerate() {
                let checked = items[*i].chosen(&p.choices);
                if let Some(now) = rows.row_data(row).filter(|now| now.checked != checked) {
                    rows.set_row_data(row, TickRow { checked, ..now });
                }
            }
            show_chosen(&s, p, texts().decimal());
        });
    }

    fn import_filter(&self, filter: i32) {
        self.import_changed(|p| {
            p.filter = usize::try_from(filter).unwrap_or(0);
            p.filter_rows();
        });
    }

    fn import_search(&self) {
        let Some(w) = own::<ImportWindow>() else { return };
        let query = ImportState::get(&w).get_query().to_string();
        self.import_changed(|p| {
            p.query = query;
            p.filter_rows();
        });
    }

    fn import_setting(&self, risky: bool, row: i32, on: bool) {
        self.import_changed(|p| {
            let all = p.plan.iter().flat_map(|plan| &plan.settings);
            let mut of = all.filter(|s| s.risky == risky).map(|s| s.key);
            let key = usize::try_from(row).ok().and_then(|row| of.nth(row));
            if let Some(key) = key {
                set(&mut p.choices.settings, key, on);
            }
        });
    }

    fn import_next(&self) {
        let next = with_page(|p| p.can_go_on().then(|| p.next_step())).flatten();
        match next {
            Some(RUNS) => self.import_start(),
            Some(step) => self.import_changed(|p| p.step = step),
            None => {}
        }
    }

    fn import_back(&self) {
        self.import_changed(|p| {
            p.step = if p.step == SETTINGS && p.candidates().next().is_some() {
                DOWNLOADS
            } else {
                WHAT
            };
        });
    }

    fn import_start(&self) {
        let asked = with_page(|p| {
            let mut choices = p.choices.clone();
            if !p.with_settings {
                choices.settings.clear();
            }
            p.turn += 1;
            p.step = RUNS;
            p.done = (0, 0);
            p.stop = Arc::default();
            Some((p.import.clone()?, choices, Arc::clone(&p.stop)))
        });
        let Some((import, choices, stop)) = asked.flatten() else {
            return;
        };
        self.show_import();
        self.import_offered();
        let service = self.service.clone();
        self.rt.spawn(async move {
            let progress = |done: usize, total: usize| later(move |p| p.import_progress((done, total)));
            let report = service.import_apply(import, choices, stop, Box::new(progress)).await;
            later(move |p| p.import_ended(report));
        });
    }

    #[allow(clippy::unused_self)]
    fn import_progress(&self, done: (usize, usize)) {
        with_page(|p| p.done = done);
        if own_window::unseen::<ImportWindow>() {
            return;
        }
        if let Some(w) = own::<ImportWindow>() {
            let s = ImportState::get(&w);
            s.set_done(int(done.0));
            s.set_total(int(done.1));
        }
    }

    fn import_ended(&self, report: Option<ImportReport>) {
        self.refresh_last_import();
        if own::<ImportWindow>().is_none() {
            PAGE.set(None);
            return;
        }
        self.import_changed(|p| {
            if let Some(report) = report {
                p.step = DONE;
                p.report = Some(report);
            } else {
                p.step = WHAT;
                p.problem = texts().get("import_err_busy", &[]);
            }
        });
    }

    #[allow(clippy::unused_self)]
    fn import_stop(&self) {
        with_page(|p| p.stop.store(true, Ordering::Relaxed));
    }

    fn import_window_report(&self) {
        if let Some(w) = own::<ImportWindow>() {
            self.save_import_report(w.window());
        }
    }

    /// Shows what went wrong while the window is open.
    pub(super) fn import_problem(&self, problem: &str) {
        self.import_changed(|p| problem.clone_into(&mut p.problem));
    }

    /// Starts the unfinished ones that came in; the queues still decide how many run.
    fn import_start_unfinished(&self) {
        let ids = with_page(|p| p.report.as_mut().map(|r| std::mem::take(&mut r.unfinished))).flatten();
        let Some(ids) = ids.filter(|ids| !ids.is_empty()) else {
            return;
        };
        let service = self.service.clone();
        self.rt.spawn_blocking(move || service.resume(&ids));
        self.close_import();
    }

    /// Shows in the window that the import is being taken back, or what that did.
    pub(super) fn import_undoing(&self, undone: Option<String>) {
        self.import_changed(|p| {
            p.undo = match undone {
                None => Undo::Runs,
                Some(text) if text.is_empty() => Undo::Not,
                Some(text) => Undo::Done(text),
            };
        });
    }

    #[allow(clippy::unused_self)]
    fn close_import(&self) {
        let Some(w) = own::<ImportWindow>() else { return };
        let_go(w);
        if !importing() {
            with_page(|p| p.stop.store(true, Ordering::Relaxed));
            PAGE.set(None);
        }
    }

    pub(super) fn dress_import_window(&self, w: &ImportWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
        self.show_import();
    }

    fn connect_import_window(self: &Rc<Self>, w: &ImportWindow) {
        crate::menu_keys::install(&w.global());
        follow(w);
        let s = ImportState::get(w);
        Self::connect_import(&s, &self.on());
        s.on_toggle_part(|kind, on| super::with_presenter(|p| p.import_part(kind, on)));
        s.on_set_check_all(|on| super::with_presenter(|p| p.import_check_all(on)));
        s.on_show_folder(|row| super::with_presenter(|p| p.import_show_folder(row)));
        s.on_toggle_row(|row, on, shift| super::with_presenter(|p| p.import_tick_row(row, on, shift)));
        s.on_toggle_all(|| super::with_presenter(|p| p.import_tick_all(false)));
        s.on_tick_all(|| super::with_presenter(|p| p.import_tick_all(true)));
        s.on_pick_filter(|i| super::with_presenter(|p| p.import_filter(i)));
        s.on_search(|| super::with_presenter(|p| p.import_search()));
        s.on_toggle_setting(|risky, row, on| super::with_presenter(|p| p.import_setting(risky, row, on)));
        s.on_next(|| super::with_presenter(|p| p.import_next()));
        s.on_back(|| super::with_presenter(|p| p.import_back()));
        s.on_stop(|| super::with_presenter(|p| p.import_stop()));
        s.on_save_report(|| super::with_presenter(|p| p.import_window_report()));
        s.on_start_unfinished(|| super::with_presenter(|p| p.import_start_unfinished()));
        w.on_window_key(|action| super::with_presenter(|p| p.window_key(&action)));
        w.on_cancelled(|| super::with_presenter(|p| p.close_import()));
        w.window().on_close_requested(|| {
            later(|p| p.close_import());
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// Opens the window for a folder or file the user picked, if it is an app's data.
    pub(super) fn import_from(&self, path: &Path) {
        self.import_says(String::new());
        let (service, path) = (self.service.clone(), path.to_owned());
        self.rt.spawn_blocking(move || {
            let found = service.import_recognise(&path);
            later(move |p| match found {
                Some(found) => p.open_import(found, None),
                None => p.import_says(texts().get("import_err_unknown", &[])),
            });
        });
    }
}

fn set<T: Ord>(all: &mut std::collections::BTreeSet<T>, one: T, on: bool) {
    if on {
        all.insert(one);
    } else {
        all.remove(&one);
    }
}

/// What hangs on the ticks.
fn show_chosen(s: &ImportState<'_>, p: &Page, decimal: char) {
    let (mut count, mut size) = (0, 0_u64);
    for item in p.chosen() {
        count += 1;
        size = size.saturating_add(item.size.unwrap_or(0));
    }
    s.set_all(p.all_box());
    s.set_chosen(count);
    s.set_chosen_size(format::bytes(size, decimal).into());
    s.set_can_next(p.can_go_on());
    s.set_imports_next(p.next_step() == RUNS);
}

fn show_result(s: &ImportState<'_>, p: &Page) {
    s.set_done(int(p.done.0));
    s.set_total(int(p.done.1));
    let undone = match &p.undo {
        Undo::Done(text) => text.as_str(),
        Undo::Not | Undo::Runs => "",
    };
    s.set_undone(undone.into());
    s.set_undoing(matches!(p.undo, Undo::Runs));
    let Some(report) = &p.report else { return };
    s.set_stopped(report.stopped);
    s.set_added(int(report.added()));
    s.set_changed(int(report.settings));
    s.set_left_out(int(report.left_out.len()));
    s.set_unfinished(int(report.unfinished.len()));
    s.set_has_torrents(report.torrents > 0);
    keep_rows(&s.get_left(), left(&report.left_out), |m| s.set_left(m));
}
