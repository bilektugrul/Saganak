//! The presenter: turns the service's state into the window's models and the window's callbacks into commands.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use pick::Ask;
use rfd::AsyncFileDialog;
use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::format::{self, DurationUnits};
use saganak_domain::queues::WhenDone;
use saganak_domain::requests::RequestId;
use saganak_domain::settings::{DeleteMode, Settings, SortOrder, ThemeMode};
use saganak_i18n::texts;
use saganak_service::{DownloadService, LiveStats, SendingStats, ServiceEvent};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::adding::{AddView, Request};
use crate::list::sends::{Sending, all_sent, is_stopped, sent_id, split};
use crate::list::table::TableLayout;
use crate::list::{self, Formats, ListFilter, StatusFilter};
use crate::platform::{open_file, show_in_folder};
use crate::selection::{self, Move, Pick, Selection};
use crate::theme::{self, Rgb};
use crate::tray_menu::Command;
use crate::{AddState, AddWindow, AppWindow, DetailState, DownloadRow, SegmentBar, SelectionSummary, Theme};

pub mod add_window;
mod asked;
pub mod collector;
pub mod desktop;
pub mod details;
pub mod devices;
mod diagnose;
mod extension_offer;
mod external_ip;
pub mod facts;
mod language;
pub mod network_rules;
pub mod own_window;
pub mod peer_columns;
pub mod pick;
pub use language::{load_translations, log_unread};
pub mod logs;
mod queue_filter;
pub mod queues_page;
mod remote_server;
pub mod requests;
mod schedule;
pub mod send_files;
pub mod sends;
pub mod sent;
pub mod settings_page;
pub mod settings_search;
pub mod settings_window;
pub mod share_window;
mod shortcuts;
pub mod sidebar;
pub mod status_bar;
pub mod table;
mod totals;
mod tray_actions;
pub mod widths;
pub mod window_places;
pub use tray_actions::close_to_tray;
#[cfg(windows)]
mod firewall_ask;
#[cfg(feature = "torrent")]
mod piece_image;
pub mod site_rules_page;
pub mod stats;
pub mod streams;
mod system_facts;
#[cfg(feature = "torrent")]
mod torrent_asks;
#[cfg(feature = "torrent")]
mod torrent_figures;
#[cfg(feature = "torrent")]
pub mod torrent_files;
#[cfg(feature = "torrent")]
mod torrent_list;
#[cfg(feature = "torrent")]
mod torrent_live;
#[cfg(feature = "torrent")]
mod torrent_menu;
mod torrent_network;
#[cfg(feature = "torrent")]
mod torrent_places;
pub mod torrent_settings;
#[cfg(feature = "torrent")]
mod torrent_tabs;
mod undo;
pub mod update;
pub mod update_window;
pub mod ytdlp_page;

thread_local! {
    static PRESENTER: RefCell<Option<Rc<Presenter>>> = const { RefCell::new(None) };
}

#[cfg(all(test, feature = "torrent"))]
pub use torrent_figures::{show_piece_bar, show_piece_map};

/// Runs `f` with the presenter on the interface thread.
pub(crate) fn with_presenter(f: impl FnOnce(&Rc<Presenter>)) {
    let p = PRESENTER.with(|cell| cell.borrow().clone());
    if let Some(p) = p {
        f(&p);
    }
}

/// Runs `f` with the add window's presenter.
pub fn with_adding(f: impl FnOnce(&AddView)) {
    with_presenter(|p| f(&p.adding));
}

/// Asks the interface thread to run `f` with the presenter.
pub fn later(f: impl FnOnce(&Rc<Presenter>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with_presenter(f));
}

#[derive(Default)]
struct ListState {
    items: Vec<Download>,
    /// The records in Deleted, shown instead of `items` while that filter is on.
    deleted: Vec<Download>,
    live: BTreeMap<DownloadId, LiveStats>,
    /// The files going to paired devices now.
    sending: BTreeMap<i64, SendingStats>,
    /// Everything sent to devices, shown among the downloads.
    sends: Vec<Sending>,
    /// Their speeds of the last minutes.
    send_speeds: sends::Speeds,
    #[cfg(feature = "torrent")]
    torrents: saganak_service::torrent::LiveMap,
    #[cfg(feature = "torrent")]
    extra: torrent_list::TorrentList,
    filter: ListFilter,
    counts: list::Counts,
    selection: Selection,
    /// The shown downloads in order.
    order: Vec<DownloadId>,
    /// Row index of each shown download.
    shown: HashMap<DownloadId, usize>,
    /// Downloads a dialog is asking about.
    pending: Vec<DownloadId>,
    asked: asked::Asked,
    refresh_queued: bool,
    /// The networks whose rule holds each waiting download, in words.
    holds: HashMap<DownloadId, String>,
    /// The names of the paired devices by their ids.
    devices: HashMap<String, String>,
    /// Finished downloads whose file is gone from where it was saved.
    missing: BTreeSet<DownloadId>,
    undo: undo::Undo,
    /// The incoming request whose link the refresh dialog gives to a stopped download.
    refresh_request: Option<RequestId>,
    snack: undo::SnackAction,
    type_ahead: crate::type_ahead::TypeAhead,
    /// When a list sorted by a live figure was last put in order.
    sorted_at: Option<Instant>,
}

impl ListState {
    /// What the list shows: the live downloads and what is sent, or the deleted records while that filter is on.
    fn source(&self) -> impl Iterator<Item = &Download> {
        let deleted = self.filter.status == StatusFilter::Deleted;
        let gone = self.deleted.iter().filter(move |_| deleted);
        gone.chain(self.entries().filter(move |_| !deleted))
    }

    /// The device that gives a file; one no longer paired has no name.
    fn sender(&self, d: &Download) -> Option<String> {
        let known = self.devices.get(d.device_id()?);
        Some(known.cloned().unwrap_or_else(|| texts().get("device_unknown", &[])))
    }

    /// Whether the details can show this download: it is still there, also when a filter hides it.
    fn has_details(&self, id: i32) -> bool {
        let id = id_of(id);
        !self.undo.hidden.contains(&id) && self.entries().chain(&self.deleted).any(|d| d.id == id)
    }

    /// The downloads to show, in order.
    fn sorted(&self, sort: (SortOrder, bool)) -> Vec<DownloadId> {
        let figures = |id| table::figures(self, id);
        let shown = list::visible(self.source(), &self.filter, sort.0, sort.1, &figures)
            .into_iter()
            .filter(|d| !self.undo.hidden.contains(&d.id));
        #[cfg(feature = "torrent")]
        let shown = shown.filter(|d| self.extra.shows(d, &self.torrents));
        shown.map(|d| d.id).collect()
    }
}

pub struct Presenter {
    window: slint::Weak<AppWindow>,
    service: DownloadService,
    rt: tokio::runtime::Handle,
    state: RefCell<ListState>,
    rows: Rc<VecModel<DownloadRow>>,
    settings: RefCell<Settings>,
    table: RefCell<TableLayout>,
    /// The download whose connections were last put in order, and when.
    parts_sorted: Cell<Option<(DownloadId, Instant)>>,
    adding: AddView,
    totals: RefCell<totals::Totals>,
    external: RefCell<external_ip::External>,
    #[cfg(feature = "torrent")]
    tabs: RefCell<torrent_tabs::Tabs>,
    #[cfg(feature = "torrent")]
    speeds: RefCell<torrent_figures::Speeds>,
}

/// What the details show for a selection: its only download, all of them (-1) for none; several leave them as they are.
fn detail_of(s: &Selection) -> Option<i32> {
    if s.selected.is_empty() {
        Some(-1)
    } else {
        s.single().map(ui_id)
    }
}

fn list_row_with(d: &Download, s: &ListState, live: Option<&LiveStats>, f: &Formats<'_>) -> DownloadRow {
    let selected = s.selection.selected.contains(&d.id);
    let focused = s.selection.focus == Some(d.id);
    if let Some(x) = s.send(d.id) {
        let mut row = sends::row(x, selected, f);
        row.focused = focused;
        #[cfg(feature = "torrent")]
        torrent_list::fill_send(&mut row, x, s, f);
        return row;
    }
    let mut row = ui_row(d, live, selected, s.missing.contains(&d.id), f);
    row.focused = focused;
    row.hold = s.holds.get(&d.id).map_or_default(|h| h.as_str().into());
    if let Some(sender) = s.sender(d) {
        row.site = sender.into();
        row.device = row.site.clone();
    }
    #[cfg(feature = "torrent")]
    if row.torrent {
        crate::torrent_row::fill(&mut row, d, s.torrents.get(&d.id).map(AsRef::as_ref), f);
    }
    #[cfg(feature = "torrent")]
    torrent_list::fill(&mut row, d, s, f);
    row
}

/// Finds downloads by their id, through a map when there are enough of them to be worth making one.
struct ById<'a> {
    items: Vec<&'a Download>,
    map: Option<HashMap<DownloadId, &'a Download>>,
}

impl<'a> ById<'a> {
    fn new(items: impl IntoIterator<Item = &'a Download>, wanted: usize) -> Self {
        let items: Vec<&Download> = items.into_iter().collect();
        let map = (wanted > 8).then(|| items.iter().map(|d| (d.id, *d)).collect());
        Self { items, map }
    }

    fn get(&self, id: DownloadId) -> Option<&'a Download> {
        match &self.map {
            Some(map) => map.get(&id).copied(),
            None => self.items.iter().find(|d| d.id == id).copied(),
        }
    }
}

fn color(c: Rgb) -> slint::Color {
    slint::Color::from_rgb_u8(c.0, c.1, c.2)
}

fn id_of(i: i32) -> DownloadId {
    DownloadId(i64::from(i))
}

/// A tree node or row as the interface counts them.
#[cfg(feature = "torrent")]
fn int(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(-1)
}

fn ui_id(id: DownloadId) -> i32 {
    i32::try_from(id.0).unwrap_or(-1)
}

/// Rows without parts share the empty model: a new one never equals another, and every refresh would draw them again.
fn segment_bars(parts: Vec<(f32, f32, bool)>) -> ModelRc<SegmentBar> {
    if parts.is_empty() {
        return ModelRc::default();
    }
    let bars: Vec<SegmentBar> = parts
        .into_iter()
        .map(|(start, end, open)| SegmentBar { start, end, open })
        .collect();
    ModelRc::new(VecModel::from(bars))
}

/// Whether the download is whole on the disk; a shared torrent is too.
fn has_file(d: &Download) -> bool {
    matches!(d.status, Status::Completed | Status::Seeding) && d.file_ref.is_some()
}

/// Whether it is whole on the disk and not a folder of files.
fn is_one_file(d: &Download) -> bool {
    has_file(d) && d.torrent.as_ref().is_none_or(|t| t.files == 1)
}

pub fn ui_row(d: &Download, live: Option<&LiveStats>, selected: bool, missing: bool, f: &Formats<'_>) -> DownloadRow {
    let r = list::row(d, live, f);
    let scheduled = d
        .scheduled_at
        .and_then(|at| jiff::Timestamp::from_millisecond(at).ok())
        .map_or_else(String::new, |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d.%m.%Y %H:%M")
                .to_string()
        });
    DownloadRow {
        id: ui_id(r.id),
        name: r.name.into(),
        status: r.status,
        error_kind: r.error_kind,
        sizes: r.sizes.into(),
        total: r.total.into(),
        speed: r.speed.into(),
        eta: r.eta.into(),
        left: r.left.into(),
        connections: r.connections,
        category: r.category,
        selected,
        focused: false,
        progress: r.progress,
        indeterminate: r.indeterminate,
        segments: segment_bars(r.segments),
        single: r.single,
        no_resume: r.no_resume,
        checksum_bad: r.checksum_bad,
        recording: r.recording,
        added: r.added.into(),
        site: r.site.into(),
        file_missing: missing && d.status == Status::Completed && d.deleted_at.is_none(),
        scheduled: scheduled.into(),
        hold: SharedString::new(),
        for_device: d.waits_for_device(),
        deleted: r.deleted.into(),
        file_kept: r.file_kept,
        has_page: r.has_page,
        torrent: d.torrent.is_some(),
        stream: crate::detail::is_stream(d),
        up_speed: SharedString::new(),
        peers: 0,
        seeds: 0,
        wait: -1,
        checking: -1,
        stalled: false,
        ratio: SharedString::new(),
        share_stop: -1,
        ratio_limit: SharedString::new(),
        extras: ModelRc::default(),
        between: if d.from_device() { 2 } else { 0 },
        device: SharedString::new(),
        send_state: 0,
        send_error: SharedString::new(),
        files: 0,
    }
}

/// Colours, shapes and list options from the settings.
/// How `paint-widgets` calls a theme.
pub const fn widget_scheme(theme: ThemeMode) -> i32 {
    match theme {
        ThemeMode::System => 0,
        ThemeMode::Light => 1,
        ThemeMode::Dark | ThemeMode::Amoled => 2,
    }
}

pub fn apply_settings(w: &AppWindow, s: &Settings) {
    crate::os::trash::set_enabled(s.recycle_deleted);
    w.invoke_paint_widgets(widget_scheme(s.theme_mode));
    let scheme = theme::scheme(s.theme_mode, s.accent, w.get_system_dark());
    let t = w.global::<Theme>();
    paint_theme(&t, &scheme, s);
    t.set_reduce_motion(crate::os::motion::reduced());
    w.set_show_map(s.show_segment_map);
    peer_columns::paint(w, s);
}

/// Shows the new rows, taking out and putting in only those between the ones that stay when their number changes.
fn put_rows(model: &VecModel<DownloadRow>, old: &[DownloadId], rows: Vec<DownloadRow>) {
    const MOST: usize = 50;
    let mut fresh = 0..0;
    if rows.len() != model.row_count() {
        let new: Vec<DownloadId> = rows.iter().map(|r| id_of(r.id)).collect();
        let (start, end) = list::kept_ends(old, &new);
        let (gone, came) = (old.len() - start - end, new.len() - start - end);
        if old.len() != model.row_count() || gone > MOST || came > MOST {
            model.set_vec(rows);
            return;
        }
        for _ in 0..gone {
            model.remove(start);
        }
        fresh = start..start + came;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if fresh.contains(&i) {
            model.insert(i, row);
        } else if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

/// Changes the rows in place, so the focus, a menu or a scroll isn't lost; a new model would build every row again.
pub fn keep_rows<T: Clone + PartialEq + 'static>(model: &ModelRc<T>, rows: Vec<T>, set: impl FnOnce(ModelRc<T>)) {
    let Some(kept) = model.as_any().downcast_ref::<VecModel<T>>() else {
        set(ModelRc::new(VecModel::from(rows)));
        return;
    };
    while kept.row_count() > rows.len() {
        kept.remove(kept.row_count() - 1);
    }
    for (i, row) in rows.into_iter().enumerate() {
        match kept.row_data(i) {
            Some(now) if now == row => {}
            Some(_) => kept.set_row_data(i, row),
            None => kept.push(row),
        }
    }
}

/// The colour scheme and shapes, on any window's copy of the theme.
pub fn paint_theme(t: &Theme<'_>, scheme: &theme::Scheme, s: &Settings) {
    t.set_dark(scheme.dark);
    t.set_primary(color(scheme.primary));
    t.set_on_primary(color(scheme.on_primary));
    t.set_primary_container(color(scheme.primary_container));
    t.set_on_primary_container(color(scheme.on_primary_container));
    t.set_secondary(color(scheme.secondary));
    t.set_on_secondary(color(scheme.on_secondary));
    t.set_secondary_container(color(scheme.secondary_container));
    t.set_on_secondary_container(color(scheme.on_secondary_container));
    t.set_tertiary(color(scheme.tertiary));
    t.set_on_tertiary(color(scheme.on_tertiary));
    t.set_tertiary_container(color(scheme.tertiary_container));
    t.set_on_tertiary_container(color(scheme.on_tertiary_container));
    t.set_error(color(scheme.error));
    t.set_on_error(color(scheme.on_error));
    t.set_error_container(color(scheme.error_container));
    t.set_on_error_container(color(scheme.on_error_container));
    t.set_background(color(scheme.background));
    t.set_on_background(color(scheme.on_background));
    t.set_surface(color(scheme.surface));
    t.set_on_surface(color(scheme.on_surface));
    t.set_surface_variant(color(scheme.surface_variant));
    t.set_on_surface_variant(color(scheme.on_surface_variant));
    t.set_surface_container_lowest(color(scheme.surface_container_lowest));
    t.set_surface_container_low(color(scheme.surface_container_low));
    t.set_surface_container(color(scheme.surface_container));
    t.set_surface_container_high(color(scheme.surface_container_high));
    t.set_surface_container_highest(color(scheme.surface_container_highest));
    t.set_outline(color(scheme.outline));
    t.set_outline_variant(color(scheme.outline_variant));
    t.set_inverse_surface(color(scheme.inverse_surface));
    t.set_inverse_on_surface(color(scheme.inverse_on_surface));
    t.set_inverse_primary(color(scheme.inverse_primary));
    t.set_radius(f32::from(s.corner_radius));
    t.set_density(settings_page::density_index(s.density));
}

type On = Rc<dyn Fn(&dyn Fn(&Rc<Presenter>))>;

/// Binds a window callback to a presenter method; the presenter is reached through a weak handle.
macro_rules! bind {
    ($target:expr, $on:expr, $setter:ident, |$p:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
        let on = Rc::clone($on);
        $target.$setter(move |$($arg: $ty),*| on(&|$p: &Rc<Presenter>| { $body; }));
    }};
}

impl Presenter {
    pub fn install(
        window: &AppWindow,
        service: DownloadService,
        rt: tokio::runtime::Handle,
        default_dir: PathBuf,
    ) -> Rc<Self> {
        let rows = Rc::new(VecModel::default());
        window.set_rows(ModelRc::from(Rc::clone(&rows)));
        window.set_drag_data(slint::DataTransfer::from(SharedString::from("saganak-downloads")));
        let settings = service.settings();
        let (service_for_add, rt_for_add) = (service.clone(), rt.clone());
        let p = Rc::new(Self {
            window: window.as_weak(),
            service,
            rt,
            state: RefCell::default(),
            rows,
            settings: RefCell::new(settings),
            table: RefCell::default(),
            parts_sorted: Cell::default(),
            adding: AddView::new(service_for_add, rt_for_add, default_dir),
            totals: RefCell::default(),
            external: RefCell::default(),
            #[cfg(feature = "torrent")]
            tabs: RefCell::default(),
            #[cfg(feature = "torrent")]
            speeds: RefCell::default(),
        });
        PRESENTER.with(|cell| *cell.borrow_mut() = Some(Rc::clone(&p)));
        p.connect(window);
        p.apply_settings();
        p.show_settings();
        {
            let mut s = p.state.borrow_mut();
            s.items = p.service.downloads();
            s.deleted = p.service.deleted();
        }
        p.load_sends();
        p.refresh();
        p.requests_changed();
        p.devices_changed();
        p.listen();
        p.check_missing();
        stats::watch(&p);
        logs::watch(&p);
        desktop::install(&p);
        if p.settings.borrow().check_updates {
            p.check_update(true);
        }
        p.start_extension_watch();
        #[cfg(feature = "torrent")]
        p.ask_to_share(&p.service.share_asks());
        p
    }

    pub fn adding(&self) -> &AddView {
        &self.adding
    }

    fn decimal(&self) -> char {
        self.formats().0
    }

    fn window(&self) -> Option<AppWindow> {
        self.window.upgrade()
    }

    /// Forwards the service's events to the interface thread.
    fn listen(&self) {
        let mut events = self.service.subscribe();
        let mut live = self.service.live();
        let mut settings = self.service.watch_settings();
        let mut sending = self.service.sending();
        self.rt.spawn(async move {
            loop {
                tokio::select! {
                    e = events.recv() => match e {
                        Ok(ServiceEvent::Changed(d)) => later(move |p| p.changed(&d)),
                        Ok(ServiceEvent::Removed(ids)) => later(move |p| p.removed(&ids)),
                        Ok(ServiceEvent::DeleteFailed(paths)) => later(move |p| p.delete_failed(paths.len())),
                        Ok(ServiceEvent::DevicesChanged) => later(|p| p.devices_changed()),
                        Ok(ServiceEvent::RequestsChanged) => later(|p| p.requests_changed()),
                        Ok(ServiceEvent::DeletedChanged) => later(Presenter::deleted_changed),
                        Ok(ServiceEvent::AllDone(action)) => later(move |p| p.all_done(action)),
                        #[cfg(feature = "torrent")]
                        Ok(ServiceEvent::ShareAsk(ids)) => later(move |p| p.ask_to_share(&ids)),
                        #[cfg(not(feature = "torrent"))]
                        Ok(ServiceEvent::ShareAsk(_)) => {}
                        Ok(ServiceEvent::OpenFile(path)) => later(move |_| crate::platform::open_finished(&path)),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => later(Presenter::reload),
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    },
                    r = live.changed() => {
                        if r.is_err() { return; }
                        let map = live.borrow_and_update().clone();
                        later(move |p| p.live(map));
                    }
                    r = sending.changed() => {
                        if r.is_err() { return; }
                        let now = sending.borrow_and_update().clone();
                        later(move |p| p.sending_changed(now));
                    }
                    r = settings.changed() => {
                        if r.is_err() { return; }
                        let s = settings.borrow_and_update().clone();
                        later(move |p| p.settings_changed(s));
                    }
                }
            }
        });
        let mut network = self.service.watch_network();
        self.rt.spawn(async move {
            while network.changed().await.is_ok() {
                later(Presenter::network_changed);
            }
        });
        #[cfg(feature = "torrent")]
        {
            let mut torrents = self.service.torrent_live();
            self.rt.spawn(async move {
                while torrents.changed().await.is_ok() {
                    let map = torrents.borrow_and_update().clone();
                    later(move |p| p.torrent_live(map));
                }
            });
        }
    }

    fn reload(self: &Rc<Self>) {
        {
            let mut s = self.state.borrow_mut();
            s.items = self.service.downloads();
            s.deleted = self.service.deleted();
        }
        self.load_sends();
        self.requests_changed();
        self.queue_refresh();
    }

    fn deleted_changed(self: &Rc<Self>) {
        let keep = self.settings.borrow().keep_deleted;
        let leave = {
            let mut s = self.state.borrow_mut();
            s.deleted = self.service.deleted();
            let ids: BTreeSet<DownloadId> = s.deleted.iter().map(|d| d.id).collect();
            if s.filter.status == StatusFilter::Deleted {
                s.selection.selected.retain(|id| ids.contains(id));
            }
            s.filter.status == StatusFilter::Deleted && s.deleted.is_empty() && !keep
        };
        if leave {
            self.state.borrow_mut().filter.status = StatusFilter::All;
            if let Some(w) = self.window() {
                w.set_status_filter(0);
            }
        }
        self.queue_refresh();
    }

    fn changed(self: &Rc<Self>, d: &Download) {
        let only_progress = {
            let mut s = self.state.borrow_mut();
            if let Some(x) = s.items.iter_mut().find(|x| x.id == d.id) {
                let only_progress = list::only_progress(x, d);
                x.clone_from(d);
                only_progress
            } else {
                s.items.push(d.clone());
                false
            }
        };
        if only_progress {
            self.refresh_row(d);
        } else {
            self.queue_refresh();
        }
    }

    fn refresh_row(&self, d: &Download) {
        if desktop::unseen() {
            return;
        }
        let (row, selected) = {
            let s = self.state.borrow();
            let index = s.shown.get(&d.id).copied();
            let row = index.map(|i| (i, self.with_formats(|f| list_row_with(d, &s, s.live.get(&d.id), f))));
            (row, s.selection.selected.contains(&d.id))
        };
        if let Some((index, row)) = row.filter(|(i, _)| *i < self.rows.row_count()) {
            self.rows.set_row_data(index, row);
        }
        if selected {
            self.show_detail();
            self.paint_summary();
        }
    }

    fn removed(self: &Rc<Self>, ids: &[DownloadId]) {
        {
            let mut s = self.state.borrow_mut();
            s.items.retain(|d| !ids.contains(&d.id));
            s.undo.forget(ids);
            for id in ids {
                s.selection.selected.remove(id);
            }
        }
        self.queue_refresh();
    }

    /// Many changes arrive together; the list is rebuilt once for them.
    fn queue_refresh(self: &Rc<Self>) {
        if std::mem::replace(&mut self.state.borrow_mut().refresh_queued, true) {
            return;
        }
        let weak = Rc::downgrade(self);
        slint::Timer::single_shot(Duration::from_millis(30), move || {
            if let Some(p) = weak.upgrade() {
                p.state.borrow_mut().refresh_queued = false;
                p.refresh();
            }
        });
    }

    fn formats(&self) -> (char, bool, [String; 4]) {
        let units = ["unit_day", "unit_hour", "unit_minute", "unit_second"].map(|k| texts().get(k, &[]));
        let decimal = texts().decimal();
        (decimal, self.settings.borrow().speed_in_bits, units)
    }

    /// Calls `f` with the number and time formats, worked out once for a whole batch of rows.
    fn with_formats<T>(&self, f: impl FnOnce(&Formats<'_>) -> T) -> T {
        let (decimal, bits, u) = self.formats();
        f(&Formats {
            decimal,
            bits,
            units: DurationUnits {
                day: &u[0],
                hour: &u[1],
                minute: &u[2],
                second: &u[3],
            },
        })
    }

    /// Changes the selection and redraws only the rows whose look changed.
    fn select(&self, change: impl FnOnce(&mut Selection, &[DownloadId])) {
        let Some(w) = self.window() else { return };
        let (rows, count, shown, focused) = {
            let mut guard = self.state.borrow_mut();
            let s = &mut *guard;
            let before = s.selection.clone();
            change(&mut s.selection, &s.order);
            let touched = selection::changed(&before, &s.selection);
            let source = ById::new(s.source(), touched.len());
            let rows: Vec<(usize, DownloadRow)> = self.with_formats(|f| {
                touched
                    .into_iter()
                    .filter_map(|id| {
                        let index = *s.shown.get(&id)?;
                        let d = source.get(id)?;
                        Some((index, list_row_with(d, s, s.live.get(&id), f)))
                    })
                    .collect()
            });
            let focused = s.selection.focus.and_then(|id| s.shown.get(&id).copied());
            (rows, s.selection.selected.len(), detail_of(&s.selection), focused)
        };
        for (index, row) in rows {
            if index < self.rows.row_count() {
                self.rows.set_row_data(index, row);
            }
        }
        w.set_focused_row(focused.and_then(|r| i32::try_from(r).ok()).unwrap_or(-1));
        w.set_selected_count(i32::try_from(count).unwrap_or(i32::MAX));
        if let Some(id) = shown {
            w.set_selected_id(id);
        }
        self.paint_summary();
    }

    fn paint_summary(&self) {
        let Some(w) = self.window() else { return };
        let summary = {
            let s = self.state.borrow();
            let deleted = s.filter.status == StatusFilter::Deleted;
            let chosen: Vec<&Download> = s.source().filter(|d| s.selection.selected.contains(&d.id)).collect();
            w.set_selection_can_resume(chosen.iter().any(|d| s.can_resume(d)));
            w.set_selection_can_pause(chosen.iter().any(|d| s.can_pause(d)));
            w.set_selection_held(
                chosen
                    .iter()
                    .any(|d| d.status == Status::WaitingNetwork && s.holds.get(&d.id).is_some_and(|h| !h.is_empty())),
            );
            w.set_selection_can_show(chosen.len() == 1 && (has_file(chosen[0]) || s.send(chosen[0].id).is_some()));
            w.set_selection_all_torrents(!chosen.is_empty() && chosen.iter().all(|d| d.torrent.is_some()));
            let whole = |d: &&Download| is_one_file(d) && !s.missing.contains(&d.id);
            w.set_selection_all_files(!deleted && !chosen.is_empty() && chosen.iter().all(whole));
            w.set_selection_no_links(!chosen.is_empty() && chosen.iter().all(|d| d.from_device()));
            let size: u64 = chosen.iter().map(|d| d.total_bytes.unwrap_or(d.downloaded_bytes)).sum();
            w.set_selected_size(self.bytes(size).into());
            if chosen.len() < 2 {
                SelectionSummary::default()
            } else {
                let count = |f: fn(Status) -> bool| {
                    let counted = chosen.iter().filter(|d| f(d.status) && !is_stopped(d));
                    i32::try_from(counted.count()).unwrap_or(i32::MAX)
                };
                let done: u64 = chosen
                    .iter()
                    .map(|d| s.live.get(&d.id).map_or(d.downloaded_bytes, |l| l.downloaded))
                    .sum();
                let total: u64 = chosen.iter().filter_map(|d| d.total_bytes).sum();
                #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                let progress = if total > 0 {
                    (done as f64 / total as f64).min(1.0) as f32
                } else {
                    0.0
                };
                SelectionSummary {
                    count: i32::try_from(chosen.len()).unwrap_or(i32::MAX),
                    size: if total > 0 {
                        format!("{} / {}", self.bytes(done), self.bytes(total)).into()
                    } else {
                        self.bytes(done).into()
                    },
                    progress,
                    active: count(Status::can_pause),
                    paused: count(|st| st == Status::Paused),
                    done: count(|st| matches!(st, Status::Completed | Status::Seeding)),
                    failed: count(|st| matches!(st, Status::Failed | Status::Review)),
                    deleted,
                }
            }
        };
        w.set_summary(summary);
    }

    /// Rebuilds the shown list, or only what the tray tells while nobody sees the window.
    fn refresh(&self) {
        if desktop::unseen() {
            {
                let mut guard = self.state.borrow_mut();
                let s = &mut *guard;
                s.counts = list::counts(s.entries(), &s.undo.hidden);
            }
            self.update_taskbar();
            self.paint_status_line();
            return;
        }
        self.rebuild();
    }

    /// Rebuilds the shown list from the downloads, the filter and the order.
    fn rebuild(&self) {
        self.show_detail();
        let Some(w) = self.window() else { return };
        let (sort, keep) = {
            let settings = self.settings.borrow();
            ((settings.sort_order, settings.sort_reversed), settings.keep_deleted)
        };
        self.note_holds();
        self.renew_sends();
        #[cfg(feature = "torrent")]
        self.prepare_torrent_rows();
        let (rows, old, selected, focused, deleted, detail) = {
            let mut guard = self.state.borrow_mut();
            let s = &mut *guard;
            let order = s.sorted(sort);
            let chosen = s.selection.selected.len();
            s.selection.prune(&s.order, &order);
            let left = s.selection.selected.len() < chosen;
            let detail = detail_of(&s.selection)
                .filter(|_| left)
                .or_else(|| (!s.has_details(w.get_selected_id())).then(|| detail_of(&s.selection).unwrap_or(-1)));
            s.shown = order.iter().enumerate().map(|(i, &id)| (id, i)).collect();
            let old = std::mem::replace(&mut s.order, order);
            s.sorted_at = Some(Instant::now());
            let source = ById::new(s.source(), s.order.len());
            let rows: Vec<DownloadRow> = self.with_formats(|f| {
                s.order
                    .iter()
                    .filter_map(|&id| Some(list_row_with(source.get(id)?, s, s.live.get(&id), f)))
                    .collect()
            });
            w.set_show_deleted(list::shows_deleted(keep, s.deleted.len(), s.filter.status));
            let focused = s.selection.focus.and_then(|id| s.shown.get(&id).copied());
            (rows, old, s.selection.selected.len(), focused, s.deleted.len(), detail)
        };
        if let Some(id) = detail {
            w.set_selected_id(id);
        }
        put_rows(&self.rows, &old, rows);
        w.set_focused_row(focused.and_then(|r| i32::try_from(r).ok()).unwrap_or(-1));
        w.set_keep_deleted(keep);
        w.set_deleted_count(i32::try_from(deleted).unwrap_or(i32::MAX));
        w.set_selected_count(i32::try_from(selected).unwrap_or(i32::MAX));
        self.paint_summary();
        self.paint_counts(&w);
        self.paint_status_line();
        #[cfg(feature = "torrent")]
        self.paint_torrent_filters();
        sidebar::paint_filter_menu(&w);
    }

    /// Updates only the rows of running downloads.
    fn live(&self, map: BTreeMap<DownloadId, LiveStats>) {
        if desktop::unseen() {
            self.state.borrow_mut().live = map;
            self.update_taskbar();
            self.paint_status_line();
            return;
        }
        let mut updates = Vec::new();
        {
            let mut s = self.state.borrow_mut();
            let old: Vec<DownloadId> = s.live.keys().copied().collect();
            s.live = map;
            let touched: BTreeSet<DownloadId> = old.into_iter().chain(s.live.keys().copied()).collect();
            let items = ById::new(&s.items, touched.len());
            self.with_formats(|f| {
                for id in touched {
                    if let (Some(&index), Some(d)) = (s.shown.get(&id), items.get(id)) {
                        updates.push((index, list_row_with(d, &s, s.live.get(&id), f)));
                    }
                }
            });
        }
        for (index, row) in updates {
            if index < self.rows.row_count() {
                self.rows.set_row_data(index, row);
            }
        }
        self.keep_sorted();
        self.show_detail();
        self.update_taskbar();
        self.paint_status_line();
    }

    fn settings_changed(self: &Rc<Self>, s: Settings) {
        let moved = self.settings.borrow().update_channel != s.update_channel;
        *self.settings.borrow_mut() = s;
        self.follow_language();
        self.apply_settings();
        self.show_settings();
        self.refresh();
        self.refresh_stats();
        if moved {
            self.channel_changed();
        }
    }

    fn apply_settings(&self) {
        if let Some(w) = self.window() {
            apply_settings(&w, &self.settings.borrow());
            self.paint_queues(&w);
            self.paint_columns(&w);
            self.paint_limits(&w);
            self.paint_when_done(&w);
        }
        self.apply_mini();
        self.paint_mini();
        self.repaint_add_window();
        self.dress_windows();
        self.paint_title_bars();
        self.apply_ui_scale();
        self.apply_remote();
    }

    pub(super) fn open_links(&self, text: String) {
        let request = Request {
            text,
            ..Request::default()
        };
        self.adding.open(request, self.decimal());
    }

    // --- Commands ---------------------------------------------------------------------------------------------

    fn download(&self, id: DownloadId) -> Option<Download> {
        self.state.borrow().items.iter().find(|d| d.id == id).cloned()
    }

    fn file_path(d: &Download) -> Option<PathBuf> {
        d.file_ref.as_deref().map(PathBuf::from)
    }

    /// Pauses at once, but first asks about downloads that would lose their progress.
    fn pause(&self, ids: &[DownloadId]) {
        let (sent, ids) = split(ids);
        self.pause_sends(&sent);
        let (lossy, lost): (Vec<DownloadId>, u64) = {
            let s = self.state.borrow();
            let lossy: Vec<&Download> = s
                .items
                .iter()
                .filter(|d| ids.contains(&d.id) && list::loses_progress_on_pause(d, s.live.get(&d.id)))
                .collect();
            let lost = lossy
                .iter()
                .map(|d| s.live.get(&d.id).map_or(d.downloaded_bytes, |l| l.downloaded))
                .sum();
            (lossy.iter().map(|d| d.id).collect(), lost)
        };
        let now: Vec<DownloadId> = ids.iter().copied().filter(|id| !lossy.contains(id)).collect();
        self.service.pause(&now);
        if !lossy.is_empty()
            && let Some(w) = self.window()
        {
            w.set_pause_confirm_count(i32::try_from(lossy.len()).unwrap_or(i32::MAX));
            w.set_pause_confirm_lost(self.bytes(lost).into());
            self.state.borrow_mut().pending = lossy;
            w.set_pause_confirm(true);
        }
    }

    fn bytes(&self, v: u64) -> String {
        format::bytes(v, self.formats().0)
    }

    fn resume(&self, ids: &[DownloadId]) {
        let (sent, ids) = split(ids);
        self.resume_sends(&sent);
        self.service.resume(&ids);
    }

    fn restore(&self, ids: Vec<DownloadId>) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            service.restore(&ids).await;
        });
    }

    fn ask_restart(&self, ids: &[DownloadId]) {
        let Some(w) = self.window() else { return };
        let (sent, mut ids) = split(ids);
        self.repeat_sends(&sent);
        // A device no longer offers what arrived.
        let given = |id| {
            self.download(id)
                .is_some_and(|d| d.from_device() && d.status == Status::Completed)
        };
        ids.retain(|id| !given(*id));
        if ids.is_empty() {
            return;
        }
        let lost: u64 = {
            let s = self.state.borrow();
            s.items
                .iter()
                .filter(|d| ids.contains(&d.id))
                .map(|d| s.live.get(&d.id).map_or(d.downloaded_bytes, |l| l.downloaded))
                .sum()
        };
        w.set_restart_lost(if lost > 0 {
            self.bytes(lost).into()
        } else {
            SharedString::new()
        });
        w.set_restart_count(i32::try_from(ids.len()).unwrap_or(i32::MAX));
        self.state.borrow_mut().pending = ids;
    }

    fn ask_delete(&self, ids: Vec<DownloadId>) {
        self.ask_delete_as(ids, None);
    }

    /// Asks before deleting, with `mode` chosen in the dialog, or the usual one from the settings. What was sent has
    /// only its record to lose, so that alone needs no question.
    fn ask_delete_as(&self, ids: Vec<DownloadId>, mode: Option<DeleteMode>) {
        if all_sent(&ids) {
            self.delete_later(ids);
            return;
        }
        let Some(w) = self.window() else { return };
        let mode = match mode.unwrap_or(self.settings.borrow().delete_mode) {
            DeleteMode::Record => 0,
            DeleteMode::RecordAndFiles => 1,
            DeleteMode::Files => 2,
        };
        w.set_delete_keeps(self.settings.borrow().keep_deleted);
        w.set_delete_sent(!split(&ids).0.is_empty());
        w.invoke_open_delete(i32::try_from(ids.len()).unwrap_or(i32::MAX), mode);
        #[cfg(feature = "torrent")]
        self.show_spared_files(&ids);
        self.state.borrow_mut().pending = ids;
    }

    fn take_pending(&self) -> Vec<DownloadId> {
        std::mem::take(&mut self.state.borrow_mut().pending)
    }

    fn selection(&self) -> Vec<DownloadId> {
        let s = self.state.borrow();
        s.selection.targets(&s.order)
    }

    /// Shows the downloads list with only `id` selected and in view, without the filters that hide it.
    pub(crate) fn show_download(&self, id: DownloadId) {
        let Some(w) = self.window() else { return };
        let hidden = !self.state.borrow().shown.contains_key(&id);
        if hidden && self.download(id).is_some() {
            if self.state.borrow().filter.status == StatusFilter::Deleted {
                w.invoke_set_status(0);
            }
            w.invoke_clear_filters();
            if desktop::unseen() {
                self.rebuild();
            }
        }
        self.select(|s, order| s.pick(order, id, Pick::Only));
        let row = self.state.borrow().shown.get(&id).copied();
        if let Some(row) = row {
            w.invoke_ensure_row_visible(i32::try_from(row).unwrap_or(0));
        }
    }

    fn clear_selection(&self) {
        self.select(|s, _| s.clear());
    }

    fn row_clicked(&self, id: DownloadId, ctrl: bool, shift: bool) {
        self.select(|s, order| s.pick(order, id, Pick::of(ctrl, shift)));
    }

    fn list_step(&self, kind: i32, page: i32, shift: bool, ctrl: bool) {
        let page = usize::try_from(page).unwrap_or(1);
        let to = match kind {
            0 => Move::Up,
            1 => Move::Down,
            2 => Move::PageUp(page),
            3 => Move::PageDown(page),
            4 => Move::Home,
            5 => Move::End,
            _ => {
                self.select(|s, _| s.toggle_focus());
                return;
            }
        };
        self.select(|s, order| {
            s.step(order, to, shift, ctrl);
        });
        let row = {
            let s = self.state.borrow();
            s.selection.focus.and_then(|id| s.shown.get(&id).copied())
        };
        if let (Some(w), Some(row)) = (self.window(), row) {
            w.invoke_ensure_row_visible(i32::try_from(row).unwrap_or(0));
        }
    }

    /// Moves to the next shown download whose name starts with what was typed in the last moment.
    fn list_type(&self, text: &str) -> bool {
        let Some(c) = crate::type_ahead::searchable(text) else {
            return false;
        };
        let target = {
            let mut guard = self.state.borrow_mut();
            let s = &mut *guard;
            let typed = s.type_ahead.push(c, std::time::Instant::now()).to_owned();
            let source = ById::new(s.source(), s.order.len());
            let names: Vec<&str> = s
                .order
                .iter()
                .map(|id| source.get(*id).map_or("", |d| d.file_name.as_str()))
                .collect();
            let current = s.selection.focus.and_then(|id| s.shown.get(&id).copied());
            crate::type_ahead::find(names.iter().copied(), current, &typed).map(|row| (row, s.order[row]))
        };
        let Some((row, id)) = target else { return true };
        self.select(|s, order| s.pick(order, id, Pick::Only));
        if let Some(w) = self.window() {
            w.invoke_ensure_row_visible(i32::try_from(row).unwrap_or(0));
        }
        true
    }

    /// A right click keeps a selection it lands in, and otherwise chooses only that row.
    fn row_right_clicked(&self, id: DownloadId) {
        self.select(|s, order| {
            if s.selected.contains(&id) {
                s.focus = Some(id);
            } else {
                s.pick(order, id, Pick::Only);
            }
        });
    }

    fn copy_links(&self, ids: &[DownloadId]) {
        let s = self.state.borrow();
        let source = ById::new(s.source(), ids.len());
        let links: Vec<&str> = ids
            .iter()
            .filter_map(|id| source.get(*id))
            .filter(|d| !d.from_device())
            .map(|d| d.url.as_str())
            .collect();
        if !links.is_empty() {
            crate::clipboard::set_text(&links.join("\n"));
        }
    }

    fn toggle(&self, id: DownloadId) {
        self.select(|s, order| s.pick(order, id, Pick::Toggle));
    }

    /// Looks again for finished files that were moved or deleted outside the app.
    pub(super) fn check_missing(&self) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            let missing = service.missing_files().await;
            later(move |p| p.set_missing(missing));
        });
    }

    fn set_missing(self: &Rc<Self>, missing: BTreeSet<DownloadId>) {
        if self.state.borrow().missing == missing {
            return;
        }
        self.state.borrow_mut().missing = missing;
        self.queue_refresh();
    }

    pub(super) fn is_missing(&self, id: DownloadId) -> bool {
        self.state.borrow().missing.contains(&id)
    }

    /// Asks where a moved file is now and points the download at it.
    pub(super) fn locate(self: &Rc<Self>, id: DownloadId) {
        let (Some(w), Some(d)) = (self.window(), self.download(id)) else {
            return;
        };
        let mut dialog = AsyncFileDialog::new().set_file_name(&d.file_name);
        if let Some(dir) = Self::file_path(&d)
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .filter(|p| p.is_dir())
        {
            dialog = dialog.set_directory(dir);
        }
        pick::pick(w.window(), dialog, Ask::File, move |p, path| {
            if p.service.relocate(id, &path.to_string_lossy(), None) {
                p.state.borrow_mut().missing.remove(&id);
                p.queue_refresh();
            }
        });
    }

    fn primary_action(self: &Rc<Self>, id: DownloadId) {
        if self.state.borrow().filter.status == StatusFilter::Deleted {
            self.restore(vec![id]);
            return;
        }
        if let Some(sent) = sent_id(id) {
            self.send_primary(sent);
            return;
        }
        let Some(d) = self.download(id) else { return };
        if d.status == Status::Completed && self.is_missing(id) {
            self.locate(id);
        } else if d.status == Status::Completed {
            if let Some(path) = Self::file_path(&d) {
                show_in_folder(&path);
            }
        } else if d.status.can_pause() {
            self.pause(&[id]);
        } else {
            self.resume(&[id]);
        }
    }

    /// A double click: opens a finished file, finds a moved one, brings back a deleted record, or shows the
    /// details of anything else and goes to them when they already show.
    fn row_activated(self: &Rc<Self>, id: DownloadId) {
        if self.state.borrow().filter.status == StatusFilter::Deleted {
            self.restore(vec![id]);
            return;
        }
        if let Some(sent) = sent_id(id) {
            self.send_activated(sent);
            return;
        }
        let Some(d) = self.download(id) else { return };
        if d.status == Status::Completed && self.is_missing(id) {
            self.locate(id);
        } else if has_file(&d)
            && let Some(path) = Self::file_path(&d)
        {
            open_file(&path);
        } else {
            self.open_details_of(id);
        }
    }

    /// Shows the details, or goes to them when they already show.
    fn open_details_of(&self, id: DownloadId) {
        if let Some(w) = self.window() {
            if w.get_details_open() {
                w.global::<DetailState>().set_focus_wanted(true);
            }
            w.invoke_open_details(ui_id(id));
        }
    }

    fn row_menu(self: &Rc<Self>, id: DownloadId, action: &str) {
        if self.state.borrow().filter.status == StatusFilter::Deleted {
            self.deleted_menu(id, action);
            return;
        }
        if let Some(sent) = sent_id(id) {
            self.send_menu(sent, action);
            return;
        }
        let Some(d) = self.download(id) else { return };
        match action {
            "open" => {
                if let Some(path) = Self::file_path(&d) {
                    open_file(&path);
                }
            }
            "folder" => {
                if let Some(path) = Self::file_path(&d) {
                    show_in_folder(&path);
                }
            }
            "pause" => self.pause(&[id]),
            "resume" => self.resume(&[id]),
            "restart" => self.ask_restart(&[id]),
            "locate" => self.locate(id),
            "copy" => crate::clipboard::set_text(&d.url),
            "delete" => self.ask_delete(vec![id]),
            "refresh" | "limits" | "mirrors" | "checksum" | "diagnose" | "stream" | "sources" => {
                if let Some(w) = self.window() {
                    w.set_selected_id(ui_id(id));
                    w.global::<DetailState>().invoke_act(action.into());
                }
            }
            other => {
                self.common_action(&[id], other);
            }
        }
    }

    /// Menu entries that mean the same for one download and for the chosen ones.
    fn common_action(self: &Rc<Self>, ids: &[DownloadId], action: &str) {
        if let Some(q) = action.strip_prefix("queue:").and_then(|q| q.parse().ok()) {
            self.move_to_queue(ids, q);
        } else if let Some(device) = action.strip_prefix("send:") {
            self.send_downloads(ids, device);
        } else if action == "file-several" {
            self.choose_devices(ids);
        } else if let Some(device) = action.strip_prefix("file:") {
            self.send_files_of(ids, device);
        } else if let Some(to) = shortcuts::move_of(action) {
            self.service.move_in_queue(ids, to);
        } else {
            self.rule_action(ids, action);
        }
        #[cfg(feature = "torrent")]
        if let Some(action) = action.strip_prefix("t-") {
            self.torrent_menu(ids, action);
        }
    }

    fn deleted_menu(&self, id: DownloadId, action: &str) {
        let Some(d) = self.state.borrow().deleted.iter().find(|d| d.id == id).cloned() else {
            return;
        };
        match action {
            "restore" => self.restore(vec![id]),
            "again" => {
                let service = self.service.clone();
                self.rt.spawn(async move { service.download_again(&[id]).await });
            }
            "copy" => crate::clipboard::set_text(&d.url),
            "source" => {
                if let Some(page) = &d.options.referer {
                    crate::platform::open_url(page);
                }
            }
            "folder" => {
                if let Some(path) = Self::file_path(&d) {
                    show_in_folder(&path);
                }
            }
            "purge" => self.ask_purge(vec![id]),
            _ => {}
        }
    }

    fn ask_purge(&self, ids: Vec<DownloadId>) {
        let Some(w) = self.window() else { return };
        w.set_purge_count(i32::try_from(ids.len()).unwrap_or(i32::MAX));
        self.state.borrow_mut().pending = ids;
    }

    fn ask_empty(&self) {
        let Some(w) = self.window() else { return };
        let count = self.state.borrow().deleted.len();
        if count > 0 {
            w.set_empty_count(i32::try_from(count).unwrap_or(i32::MAX));
        }
    }

    /// Going into Deleted or out of it clears the selection, since the two lists hold different downloads.
    fn set_status(&self, index: i32) {
        let status = StatusFilter::from_index(index);
        let crossed = {
            let mut state = self.state.borrow_mut();
            let crossed = (state.filter.status == StatusFilter::Deleted) != (status == StatusFilter::Deleted);
            if crossed {
                state.selection = Selection::default();
            }
            state.filter.status = status;
            crossed
        };
        if let Some(w) = self.window() {
            w.set_status_filter(index);
            if crossed {
                w.set_selected_id(-1);
            }
        }
        if status == StatusFilter::Deleted {
            self.leave_sent();
        }
        self.refresh();
    }

    fn connect_list(w: &AppWindow, on: &On) {
        bind!(w, on, on_quit_confirmed, |_p| tray_actions::quit_now());
        bind!(w, on, on_move_to_queue, |p, q: i32| p.move_to_queue(&p.selection(), q));
        bind!(w, on, on_set_queue_filter, |p, q: i32| p.set_queue_filter(q));
        #[cfg(feature = "torrent")]
        {
            bind!(w, on, on_set_torrent_filter, |p, key: SharedString| p
                .torrent_filter_picked(&key));
        }
        bind!(w, on, on_set_between, |p, i: i32| p.set_between(i));
        bind!(w, on, on_toggle_select, |p, id: i32| p.toggle(id_of(id)));
        bind!(w, on, on_list_step, |p,
                                    kind: i32,
                                    page: i32,
                                    shift: bool,
                                    ctrl: bool| p
            .list_step(kind, page, shift, ctrl));
        bind!(w, on, on_row_clicked, |p, id: i32, ctrl: bool, shift: bool| p
            .row_clicked(id_of(id), ctrl, shift));
        bind!(w, on, on_select_all, |p| p.select(Selection::all));
        bind!(w, on, on_row_activated, |p, id: i32| p.row_activated(id_of(id)));
        bind!(w, on, on_row_right_clicked, |p, id: i32| p.row_right_clicked(id_of(id)));
        bind!(w, on, on_snack_clicked, |p| p.undo_snack());
        bind!(w, on, on_list_key, |p, action: SharedString| p.list_key(&action));
        let typing = Rc::clone(on);
        w.on_list_type(move |text| {
            let moved = std::cell::Cell::new(false);
            typing(&|p| moved.set(p.list_type(&text)));
            moved.get()
        });
        bind!(w, on, on_window_key, |p, action: SharedString| p.window_key(&action));
        bind!(w, on, on_clear_selection, |p| p.clear_selection());
    }

    /// What the callbacks of a window reach the presenter through.
    fn on(self: &Rc<Self>) -> On {
        let weak = Rc::downgrade(self);
        Rc::new(move |f: &dyn Fn(&Rc<Self>)| {
            if let Some(p) = weak.upgrade() {
                f(&p);
            }
        })
    }

    pub(crate) fn connect_add_window(self: &Rc<Self>, w: &AddWindow) {
        let on = &self.on();
        let a = w.global::<AddState>();
        bind!(a, on, on_schedule_picked, |p| p.adding.schedule_picked());
        bind!(a, on, on_schedule_cleared, |p| p.adding.schedule_cleared());
        bind!(a, on, on_schedule_month_shift, |p, by: i32| p.schedule_month_shift(by));
        bind!(a, on, on_schedule_day_picked, |p, i: i32| p.schedule_day_picked(i));
        Self::connect_add(&a, on);
        widths::install(&w.global());
        #[cfg(feature = "torrent")]
        Self::connect_torrents(w, on);
        bind!(w.global::<crate::DiagnoseState>(), on, on_again, |p| p.run_diagnose());
        let c = w.global::<crate::CollectorState>();
        bind!(c, on, on_search, |p| p.collect_links());
        bind!(c, on, on_toggle, |p, i: i32, v: bool, shift: bool| p.collector_toggle(
            usize::try_from(i).unwrap_or(0),
            v,
            shift
        ));
        bind!(c, on, on_all, |p, v: bool| p.collector_all(v));
        bind!(c, on, on_pick_category, |p, i: i32| p.collector_category(i));
        bind!(c, on, on_filter_edited, |p, t: SharedString| p.collector_filter(&t));
        bind!(c, on, on_add, |p| p.collector_add());
    }

    fn connect(self: &Rc<Self>, w: &AppWindow) {
        let on = self.on();
        crate::menu_keys::install(&w.global());
        widths::install(&w.global());
        Self::connect_list(w, &on);
        let ds = w.global::<crate::DevicesState>();
        bind!(ds, &on, on_blocked_later, |p| p.put_off_blocked());
        bind!(ds, &on, on_blocked_allow, |p| p.allow_blocked());
        bind!(w, &on, on_open_sending, |p| p.open_sending());
        bind!(w, &on, on_primary_action, |p, id: i32| p.primary_action(id_of(id)));
        bind!(w, &on, on_row_menu, |p, id: i32, action: SharedString| p
            .row_menu(id_of(id), &action));
        bind!(w, &on, on_selection_action, |p, action: SharedString| {
            let ids = p.selection();
            match action.as_str() {
                "resume" => p.resume(&ids),
                "pause" => p.pause(&ids),
                "copy" => p.copy_links(&ids),
                "restart" => p.ask_restart(&ids),
                "delete" => p.ask_delete(ids),
                "restore" => {
                    p.restore(ids);
                    p.clear_selection();
                }
                "purge" => p.ask_purge(ids),
                other => {
                    p.common_action(&ids, other);
                }
            }
        });
        bind!(w, &on, on_set_category, |p, c: i32| {
            if c >= 0 {
                p.leave_sent();
            }
            p.state.borrow_mut().filter.category = list::category_at(c);
            if let Some(w) = p.window() {
                w.set_category_filter(c);
            }
            p.refresh();
        });
        bind!(w, &on, on_set_status, |p, s: i32| p.set_status(s));
        bind!(w, &on, on_sort_header, |p, column: i32| p.sort_by_column(column));
        bind!(w, &on, on_column_resized, |p, column: i32, width: f32, name: f32| p
            .resize_column(column, width, name));
        bind!(w, &on, on_reset_column, |p, column: i32| p.reset_column(column));
        bind!(w, &on, on_column_picked, |p, id: SharedString| p.column_picked(&id));
        bind!(w, &on, on_column_carried, |p, kind: i32, x: f32, dropped: bool| p
            .drag_column(kind, x, dropped));
        bind!(w, &on, on_column_menu_opens, |p| {
            if let Some(w) = p.window() {
                p.paint_columns(&w);
            }
        });
        bind!(w, &on, on_set_sort, |p, s: i32| {
            p.service.update_settings(|x| {
                x.sort_order = list::sort_at(s);
                x.sort_reversed = false;
            });
        });
        bind!(w, &on, on_query_edited, |p, q: SharedString| {
            p.state.borrow_mut().filter.query = q.to_string();
            p.refresh();
        });
        bind!(
            w,
            &on,
            on_more_action,
            |p, action: SharedString| match action.as_str() {
                done if done.starts_with("done-") => {
                    let i: usize = done[5..].parse().unwrap_or(0);
                    let action = WhenDone::ALL.get(i).copied().unwrap_or(WhenDone::Nothing);
                    p.service.set_when_done(action);
                    if let Some(w) = p.window() {
                        p.paint_when_done(&w);
                    }
                }
                "resume-all" => p.service.resume_all(),
                "pause-all" => p.service.pause_all(false),
                "collect" => p.open_collector(None),
                "clear-completed" => {
                    let ids: Vec<DownloadId> = p
                        .state
                        .borrow()
                        .entries()
                        .filter(|d| d.status == Status::Completed)
                        .map(|d| d.id)
                        .collect();
                    p.delete_later(ids);
                }
                _ => {}
            }
        );
        bind!(w, &on, on_set_limit, |p, kb: i32| p
            .tray_command(Command::Limit(u64::try_from(kb).unwrap_or(0))));
        bind!(w, &on, on_filter_picked, |p, id: SharedString| p.filter_picked(&id));
        Self::connect_dialogs(w, &on);
        bind!(w, &on, on_ending_cancel, |p| p.end_action(false));
        bind!(w, &on, on_ending_now, |p| p.end_action(true));
    }

    fn connect_requests(st: &crate::RequestsState<'_>, on: &On) {
        bind!(st, on, on_clicked, |p, id: i32, c: bool, s: bool| p.request_clicked(
            requests::id_of(id),
            c,
            s
        ));
        bind!(st, on, on_sort_by, |p, column: i32| p.sort_requests(column));
        bind!(st, on, on_act, |p, what: SharedString| p.request_act(&what));
        bind!(st, on, on_retry_sent, |p, id: i32| p.retry_sent(id));
        bind!(st, on, on_cancel_sent, |p, id: i32| p.cancel_sent(id));
        bind!(st, on, on_send_files, |p| p.choose_files_to_send());
        bind!(st, on, on_restore, |p, id: i32| p
            .service
            .restore_request(requests::id_of(id)));
        bind!(st, on, on_accept_all, |p, how: SharedString| p
            .accept_listed(p.waiting_requests(), &how));
        bind!(st, on, on_reject_all, |p| p.reject(p.waiting_requests()));
        bind!(st, on, on_expand, |p, id: i32| p.unfold_request(requests::id_of(id)));
        bind!(st, on, on_key, |p, key: SharedString| p.request_key(&key));
        bind!(st, on, on_options_pick_folder, |p| p.pick_offer_folder());
        bind!(st, on, on_options_accept, |p| p.accept_offer());
        bind!(st, on, on_notice_clicked, |p| p.undo_notice());
    }

    fn connect_send_files(st: &crate::SendFilesState<'_>, on: &On) {
        bind!(st, on, on_add_files, |p| p.add_files_to_send());
        bind!(st, on, on_remove, |p, index: i32| p.remove_file_to_send(index));
        bind!(st, on, on_toggle, |p, id: SharedString| p.toggle_send_device(&id));
        bind!(st, on, on_send, |p| p.send_box_files());
        bind!(st, on, on_add_device, |p| p.add_device_to_share());
        bind!(st, on, on_show_sent, |p| p.show_shared());
        bind!(st, on, on_all_settings, |p| p
            .open_settings(Some(settings_page::cat::REMOTE)));
        bind!(st, on, on_set_bool, |p, key: SharedString, v: bool| p
            .setting_bool(&key, v));
        bind!(st, on, on_set_text, |p, key: SharedString, v: SharedString| p
            .setting_text(&key, &v));
    }

    fn connect_dialogs(w: &AppWindow, on: &On) {
        bind!(w, on, on_delete_confirmed, |p, mode: i32| {
            let ids = p.take_pending();
            let mode = match mode {
                1 => DeleteMode::RecordAndFiles,
                2 => DeleteMode::Files,
                _ => DeleteMode::Record,
            };
            if mode == DeleteMode::Record {
                p.delete_later(ids);
            } else {
                let (sent, downloads) = split(&ids);
                if mode == DeleteMode::RecordAndFiles {
                    p.choose_after(&ids);
                    p.remove_sends(&sent);
                }
                let service = p.service.clone();
                p.rt.spawn(async move { service.delete(&downloads, mode).await });
            }
        });
        bind!(w, on, on_system_theme_changed, |p| p.apply_settings());
        bind!(w, on, on_restart_confirmed, |p| {
            let ids = p.take_pending();
            let service = p.service.clone();
            p.rt.spawn(async move { service.restart(&ids).await });
        });
        bind!(w, on, on_purge_confirmed, |p| {
            let ids = p.take_pending();
            p.clear_selection();
            p.service.purge(&ids);
        });
        bind!(w, on, on_empty_confirmed, |p| {
            p.clear_selection();
            p.service.empty_deleted();
        });
        bind!(w, on, on_empty_deleted, |p| p.ask_empty());
        bind!(w, on, on_pause_confirmed, |p| {
            let ids = p.take_pending();
            p.service.pause(&ids);
        });
        bind!(w, on, on_dialog_dismissed, |p| drop(p.take_pending()));
        bind!(w, on, on_add, |p, text: SharedString| p.open_links(text.to_string()));
        bind!(w, on, on_paste_shortcut, |p| {
            let text = crate::clipboard::text().unwrap_or_default();
            p.adding.open(
                Request {
                    text: crate::adding::waiting::pasted(&text),
                    ..Request::default()
                },
                p.decimal(),
            );
        });
        bind!(w, on, on_clipboard_download, |p| p.clipboard_download());
        bind!(w, on, on_clipboard_ignore, |p| p.clipboard_ignore());
        Self::connect_update(&w.global(), on);
        #[cfg(feature = "torrent")]
        Self::connect_torrent_tabs(w, on);
        #[cfg(feature = "torrent")]
        bind!(w.global::<crate::ShareAskState>(), on, on_answer, |p, i: i32| p
            .answer_share(i));
        bind!(w.global::<crate::DiagnoseState>(), on, on_again, |p| p.run_diagnose());
        Self::connect_extension(&w.global(), on);
        Self::connect_detail(w, &w.global::<DetailState>(), on);
    }

    fn connect_update(u: &crate::UpdateState<'_>, on: &On) {
        bind!(u, on, on_install, |p| p.update_install());
        bind!(u, on, on_later, |p| p.update_later());
        bind!(u, on, on_page, |_p| Presenter::update_page());
        bind!(u, on, on_open, |p| p.open_update());
        bind!(u, on, on_ignore, |p| p.update_ignore());
    }

    fn connect_extension(ext: &crate::ExtensionState<'_>, on: &On) {
        bind!(ext, on, on_act, |p, i: i32| p.extension_act(i));
        bind!(ext, on, on_manual, |_p, _i: i32| Presenter::extension_manual());
        bind!(ext, on, on_not_now, |p| p.extension_not_now());
        bind!(ext, on, on_copy, |_p, t: slint::SharedString| {
            crate::clipboard::set_text(&t);
        });
        bind!(ext, on, on_open_folder, |_p| Presenter::extension_open_folder());
    }

    #[cfg(feature = "torrent")]
    fn connect_torrent_tabs(w: &AppWindow, on: &On) {
        let t = w.global::<crate::TorrentDetailState>();
        bind!(t, on, on_tab_picked, |p, _i: i32| p.torrent_tab_picked());
        bind!(t, on, on_file_sort_by, |p, column: i32| p.sort_torrent_files(column));
        bind!(t, on, on_file_search_edited, |p| p.torrent_files_search());
        bind!(t, on, on_file_search_type, |p, k: SharedString| p
            .torrent_files_type(&k));
        bind!(t, on, on_file_toggle, |p, n: i32, v: bool| p.torrent_file_toggle(n, v));
        bind!(t, on, on_file_expand, |p, n: i32, v: bool| p.torrent_file_expand(n, v));
        bind!(t, on, on_file_clicked, |p, n: i32, c: bool, s: bool| p
            .torrent_file_clicked(n, c, s));
        bind!(t, on, on_file_menu, |p, n: i32| p.torrent_file_menu(n));
        bind!(t, on, on_file_activated, |p, n: i32| p.torrent_file_activated(n));
        bind!(t, on, on_file_priority, |p, v: i32| p.torrent_file_priority(v));
        bind!(t, on, on_file_action, |p, a: SharedString| p.torrent_file_action(&a));
        bind!(t, on, on_file_rename, |p, n: i32, name: SharedString| p
            .torrent_file_rename(n, &name));
        bind!(t, on, on_file_key, |p, k: i32, c: bool, s: bool| p
            .torrent_file_key(k, c, s));
        let t = w.global::<crate::TorrentTabsState>();
        bind!(t, on, on_sort_trackers, |p, column: i32| p
            .sort_torrent_trackers(column));
        bind!(t, on, on_sort_peers, |p, column: i32| p.sort_torrent_peers(column));
        bind!(
            t,
            on,
            on_peer_columns_asked,
            |p, titles: ModelRc<crate::TableColumn>, asked: i32| p.peer_columns_asked(&titles, asked)
        );
        bind!(t, on, on_peer_column_picked, |p, id: SharedString| p
            .peer_column_picked(&id));
        bind!(t, on, on_pieces_room_changed, |_p| later(|p| p.redraw_pieces()));
        bind!(t, on, on_announce, |p| p.torrent_announce());
        bind!(t, on, on_edit_trackers, |p| p.torrent_edit_trackers());
        bind!(t, on, on_add_trackers, |p| p.torrent_add_trackers());
        bind!(t, on, on_tracker_action, |p, i: i32, a: SharedString| p
            .torrent_tracker_action(i, &a));
        bind!(t, on, on_add_peers, |p| p.torrent_add_peers());
        bind!(t, on, on_peer_action, |p, i: i32, a: SharedString| p
            .torrent_peer_action(i, &a));
        bind!(t, on, on_choice_picked, |p, i: i32| p.torrent_choice_picked(i));
        bind!(t, on, on_apply, |p| p.torrent_apply());
        bind!(t, on, on_tracker_chosen, |p, i: i32| p.torrent_tracker_chosen(i));
        bind!(t, on, on_peer_chosen, |p, i: i32| p.torrent_peer_chosen(i));
        bind!(t, on, on_stop_picked, |p, v: bool| p.torrent_stop_picked(v));
        bind!(t, on, on_dialog_closed, |p| p.close_torrent_limits());
        let t = w.global::<crate::TorrentDialogState>();
        bind!(t, on, on_apply, |p| p.torrent_dialog_apply());
    }

    #[cfg(feature = "torrent")]
    fn connect_torrents(w: &AddWindow, on: &On) {
        let t = w.global::<crate::TorrentAddState>();
        bind!(t, on, on_toggle, |p, n: i32, v: bool| p.adding.torrent_toggle(n, v));
        bind!(t, on, on_expand, |p, n: i32, v: bool| p.adding.torrent_expand(n, v));
        bind!(t, on, on_file_priority, |p, v: i32| p.adding.torrent_priority(v));
        bind!(t, on, on_file_menu, |p, n: i32| p.adding.torrent_file_menu(n));
        bind!(t, on, on_file_clicked, |p, n: i32, c: bool, s: bool| p
            .adding
            .torrent_file_clicked(n, c, s));
        bind!(t, on, on_file_key, |p, k: i32, c: bool, s: bool| p
            .adding
            .torrent_file_key(k, c, s));
        bind!(t, on, on_search_edited, |p| p.adding.torrent_search());
        bind!(t, on, on_search_type, |p, k: SharedString| p
            .adding
            .torrent_search_type(&k));
        bind!(t, on, on_file_sort_by, |p, column: i32| p.adding.torrent_sort(column));
        bind!(t, on, on_select_shown, |p, v: bool| p.adding.torrent_select_shown(v));
        bind!(t, on, on_invert, |p| p.adding.torrent_invert());
        bind!(t, on, on_stop_lookup, |p| p.adding.torrent_stop_lookup());
        bind!(t, on, on_add_without_waiting, |p| p.adding.torrent_without_waiting());
        bind!(t, on, on_use_existing, |p| p.adding.torrent_use_existing());
        bind!(t, on, on_create_folder, |p| p.adding.torrent_create_folder());
        bind!(t, on, on_show_duplicate, |p| p.adding.torrent_show_duplicate());
        bind!(t, on, on_layout_picked, |p| p.adding.torrent_refresh_view());
        bind!(t, on, on_root_edited, |p| p.adding.torrent_refresh_view());
        bind!(t, on, on_rename_node, |p, n: i32, s: SharedString| p
            .adding
            .torrent_rename(n, &s));
        bind!(t, on, on_shorten, |p| p.adding.torrent_shorten());
        bind!(w.global::<AddState>(), on, on_submit_all, |p| p
            .adding
            .torrent_submit_all());
        bind!(t, on, on_pick_recent, |p, i: i32| p.adding.torrent_pick_recent(i));
    }

    fn connect_add(a: &AddState<'_>, on: &On) {
        bind!(a, on, on_text_edited, |p| p.adding.text_edited(p.decimal()));
        bind!(a, on, on_name_edited, |p| p.adding.name_edited());
        bind!(a, on, on_options_edited, |p| p.adding.options_edited(p.decimal()));
        bind!(a, on, on_network_edited, |p| p.adding.network_edited());
        bind!(a, on, on_checksum_edited, |p| p.adding.checksum_edited());
        bind!(a, on, on_paste, |p| p.adding.paste(p.decimal()));
        bind!(a, on, on_retry, |p| p.adding.options_edited(p.decimal()));
        bind!(a, on, on_video_quality_picked, |p| p.adding.video_quality_picked());
        bind!(a, on, on_install_ytdlp, |p| p.adding.install_ytdlp(p.decimal()));
        bind!(a, on, on_list_toggle, |p, i: i32, v: bool, shift: bool| p
            .adding
            .list_toggle(usize::try_from(i).unwrap_or(0), v, shift));
        bind!(a, on, on_list_all, |p, v: bool| p.adding.list_all(v));
        bind!(a, on, on_list_template_edited, |p| p.adding.list_template_edited());
        bind!(a, on, on_list_page_checked, |p, v: bool| p.adding.list_page_checked(v));
        bind!(a, on, on_list_go, |p, i: i32| p
            .adding
            .list_go(usize::try_from(i).unwrap_or(0)));
        bind!(a, on, on_list_filter_edited, |p| p.adding.list_filter_edited());
        bind!(a, on, on_list_hide_edited, |p| p.adding.list_hide_edited());
        bind!(a, on, on_list_range_applied, |p| p.adding.list_range_applied());
        bind!(a, on, on_list_load_more, |p| p.adding.list_load_more());
        bind!(a, on, on_list_confirm_yes, |p| p.adding.list_confirm(true));
        bind!(a, on, on_list_confirm_no, |p| p.adding.list_confirm(false));
        bind!(a, on, on_diagnose, |p| {
            if let Some((url, options)) = p.adding.probe_target() {
                p.open_diagnose(url, options, true);
            }
        });
        bind!(a, on, on_verify, |p| {
            p.adding.verify();
        });
        bind!(a, on, on_change_location, |p| p.adding.change_location());
        bind!(a, on, on_pick_schedule, |p| p.schedule_open());
        bind!(a, on, on_toggle_audio, |p, i: i32, on: bool| p.adding.toggle_audio(
            usize::try_from(i).unwrap_or(0),
            on,
            p.decimal()
        ));
        bind!(a, on, on_toggle_subtitle, |p, i: i32, on: bool| p
            .adding
            .toggle_subtitle(usize::try_from(i).unwrap_or(0), on));
        bind!(a, on, on_submit, |p| p.adding.submit());
        bind!(a, on, on_send, |p, target: SharedString| p.send_form(&target));
        bind!(a, on, on_cancel, |p| p.adding.close());
        bind!(a, on, on_refresh_existing, |p| p.refresh_existing());
        bind!(a, on, on_format_picked, |p| p.adding.format_picked());
        bind!(a, on, on_clip_edited, |p| p.adding.clip_edited());
        bind!(a, on, on_quality_picked, |p| p.adding.quality_picked(p.decimal()));
        bind!(a, on, on_search_page, |p| p.adding.search_page(p.decimal()));
        bind!(a, on, on_page_link_picked, |p| p.adding.page_link_picked(p.decimal()));
        bind!(a, on, on_list_zip, |p| p.adding.list_zip(p.decimal()));
        bind!(a, on, on_toggle_zip, |p, i: i32, v: bool, shift: bool| p
            .adding
            .toggle_zip(usize::try_from(i).unwrap_or(0), v, shift, p.decimal()));
        bind!(a, on, on_zip_all, |p, v: bool| p.adding.zip_all(v, p.decimal()));
    }

    fn connect_languages(la: &crate::LanguageState<'_>, on: &On) {
        bind!(la, on, on_show, |p| p.open_languages());
        bind!(la, on, on_search, |p, t: SharedString| p.search_languages(&t));
        bind!(la, on, on_pick, |p, c: SharedString| p.pick_language(&c));
        bind!(la, on, on_mark, |p, v: bool| p.mark_untranslated(v));
        bind!(la, on, on_reload, |p| p.reload_translations());
        bind!(la, on, on_help, |_p| Presenter::open_translation_guide());
    }

    fn connect_settings_tools(se: &crate::SettingsState<'_>, on: &On) {
        bind!(se, on, on_queue_toggle, |p, i: i32, v: bool| p.queue_toggle(i, v));
        bind!(se, on, on_queue_delete, |p, i: i32| p.queue_delete(i));
        bind!(se, on, on_queue_edit, |p, i: i32| p.queue_edit(i));
        bind!(se, on, on_queue_name_edited, |p| p.queue_name_edited());
        bind!(se, on, on_queue_save, |p| p.queue_save());
        bind!(se, on, on_queue_delete_confirmed, |p| p.queue_delete_confirmed());
        bind!(se, on, on_rescan_browsers, |p| p.rescan_browsers());
        bind!(se, on, on_category_opened, |p, c: i32| p.settings_category_opened(c));
        bind!(se, on, on_servers_refresh, |p| p.servers_refresh());
        bind!(se, on, on_server_forget, |p, host: SharedString| p
            .server_forget(Some(host.as_str())));
        bind!(se, on, on_servers_forget_all, |p| p.server_forget(None));
        bind!(
            se,
            on,
            on_search,
            |p, text: SharedString, entries: ModelRc<crate::SearchEntry>, pages: ModelRc<SharedString>| p
                .settings_search(&text, &entries, &pages)
        );
        bind!(se, on, on_test_connection, |p| p.test_connection());
        bind!(se, on, on_proxy_from_system, |p| p.proxy_from_system());
    }

    fn connect_devices(ds: &crate::DevicesState<'_>, on: &On) {
        bind!(ds, on, on_save_name, |p| p.save_device_name());
        bind!(ds, on, on_be_findable, |p| p.be_findable(true));
        bind!(ds, on, on_find, |p| p.find_devices());
        bind!(ds, on, on_pair, |p, address: SharedString| p.pair_device(&address));
        bind!(ds, on, on_answer, |p, same: bool| p.answer_pairing(same));
        bind!(ds, on, on_close, |p| p.close_device_dialog());
        bind!(ds, on, on_rename, |p, id: SharedString| p.rename_device(&id));
        bind!(ds, on, on_rename_confirmed, |p| p.device_renamed());
        bind!(ds, on, on_remove, |p, id: SharedString| p.remove_device(&id));
        bind!(ds, on, on_remove_confirmed, |p| p.device_removed());
    }

    /// The questions the main window asks on its own.
    #[cfg_attr(not(any(windows, feature = "torrent")), allow(unused_variables))]
    fn connect_questions(w: &AppWindow, on: &On) {
        #[cfg(windows)]
        bind!(w, on, on_firewall_answer, |p, allow: bool| p.answer_firewall(allow));
        #[cfg(feature = "torrent")]
        bind!(w, on, on_links_answer, |p, open: bool| if open {
            p.set_torrent_links(true);
        } else if let Some(w) = p.window() {
            w.set_links_ask(false);
        });
    }

    fn connect_settings(se: &crate::SettingsState<'_>, on: &On) {
        bind!(se, on, on_set_bool, |p, k: SharedString, v: bool| p.setting_bool(&k, v));
        bind!(se, on, on_set_cell, |p, kind: i32, column: i32, v: bool| p
            .set_rule_cell(kind, column, v));
        bind!(se, on, on_reset_places, |_p| later(|p| p.reset_window_places()));
        bind!(se, on, on_stats_clear, |p| p.stats_clear());
        bind!(se, on, on_set_int, |p, k: SharedString, v: i32| p.setting_int(&k, v));
        bind!(se, on, on_set_text, |p, k: SharedString, v: SharedString| p
            .setting_text(&k, &v));
        bind!(se, on, on_ytdlp_action, |p, a: SharedString| p.ytdlp_action(&a));
        bind!(se, on, on_ytdlp_pin, |p, i: i32| p.ytdlp_pin(i));
        bind!(se, on, on_change_location, |p| p.settings_change_location());
        bind!(se, on, on_default_location, |p| p.settings_default_location());
        bind!(se, on, on_torrent_change_dir, |p| p.torrent_change_dir());
        bind!(se, on, on_torrent_default_dir, |p| p.torrent_default_dir());
        bind!(se, on, on_torrent_incomplete_dir, |p, pick: bool| p
            .torrent_incomplete_dir(pick));
        bind!(se, on, on_torrent_random_port, |p| p.torrent_random_port());
        bind!(se, on, on_torrent_filter_file, |p, pick: bool| p
            .torrent_filter_file(pick));
        #[cfg(windows)]
        bind!(se, on, on_firewall_change, |p, add: bool| p.change_firewall_rule(add));
        #[cfg(feature = "torrent")]
        {
            bind!(se, on, on_torrent_refresh, |p| p.refresh_torrent_network());
            bind!(se, on, on_torrent_list_update, |p, trackers: bool| p
                .torrent_list_update(trackers));
            bind!(se, on, on_torrent_links_change, |p, open: bool| p
                .set_torrent_links(open));
        }
        bind!(se, on, on_torrent_unban, |p, ip: slint::SharedString| p
            .torrent_unban(&ip));
        bind!(se, on, on_reset, |p| p.settings_reset());
        bind!(se, on, on_agent_select, |p, i: i32| p.agent_select(i));
        bind!(se, on, on_agent_edit, |p, i: i32| p.agent_edit(i));
        bind!(se, on, on_agent_delete, |p, i: i32| p.agent_delete(i));
        bind!(se, on, on_agent_name_edited, |p| p.agent_name_edited());
        bind!(se, on, on_agent_save, |p| p.agent_save());
        bind!(se, on, on_rule_edit, |p, i: i32| p.rule_edit(i));
        bind!(se, on, on_rule_delete, |p, i: i32| p.rule_delete(i));
        bind!(se, on, on_rule_toggle, |p, i: i32, v: bool| p.rule_toggle(i, v));
        bind!(se, on, on_rule_site_edited, |p| p.rule_site_edited());
        bind!(se, on, on_rule_pick_folder, |p| p.rule_pick_folder());
        bind!(se, on, on_rule_clear_folder, |p| p.rule_clear_folder());
        bind!(se, on, on_rule_save, |p| p.rule_save());
        bind!(se, on, on_backup_export, |p| p.backup_export());
        bind!(se, on, on_update_check, |p| p.check_update(false));
        bind!(se, on, on_remote_new_code, |p| p.remote_new_code());
        bind!(se, on, on_backup_import, |p| p.backup_import());
        bind!(se, on, on_open_url, |_p, url: SharedString| crate::platform::open_url(
            &url
        ));
        bind!(se, on, on_repair_firefox, |p| p.repair_firefox());
        bind!(se, on, on_show_libraries, |p| {
            if let Some(w) = p.settings_window() {
                w.global::<crate::SettingsState>().set_showing_libraries(true);
            }
        });
    }

    fn connect_stats(ss: &crate::StatsState<'_>, on: &On) {
        bind!(ss, on, on_period_picked, |p, i: i32| p.stats_period_picked(i));
        bind!(ss, on, on_pick_dates, |p| p.stats_pick_dates());
        bind!(ss, on, on_month_shift, |p, by: i32| p.stats_month_shift(by));
        bind!(ss, on, on_day_picked, |p, i: i32| p.stats_day_picked(i));
        bind!(ss, on, on_move_cursor, |p, days: i32| p.stats_move_cursor(days));
        bind!(ss, on, on_show_days, |p| p.stats_show_days());
        bind!(ss, on, on_ask_remove, |p, i: i32| p.stats_ask_remove(i));
        bind!(ss, on, on_remove, |p| p.stats_remove());
        bind!(ss, on, on_clear, |p| p.stats_clear());
    }

    fn connect_logs(ls: &crate::LogState<'_>, on: &On) {
        bind!(ls, on, on_level_picked, |p, i: i32| p.log_level_picked(i));
        bind!(ls, on, on_search_edited, |p, t: SharedString| p
            .log_search_edited(t.to_string()));
        bind!(ls, on, on_toggle, |p, id: i32| p.log_toggled(id));
        bind!(ls, on, on_copy, |p, id: i32, detailed: bool| p.log_copy(id, detailed));
        bind!(ls, on, on_show_download, |p, id: i32| p.log_show_download(id));
        bind!(ls, on, on_only_download, |p, id: i32| p.log_only_download(id));
        bind!(ls, on, on_key, |p, key: SharedString| p.log_key(&key));
        bind!(ls, on, on_export, |p| p.log_export());
        bind!(ls, on, on_clear, |p| p.log_clear());
        bind!(ls, on, on_clear_download, |p| p.log_clear_download());
        bind!(ls, on, on_clear_filters, |p| p.log_clear_filters());
        bind!(ls, on, on_verbose_toggled, |p| {
            p.service.update_settings(|s| s.verbose_log = !s.verbose_log);
        });
    }

    fn connect_detail(w: &AppWindow, d: &DetailState<'_>, on: &On) {
        let sending = w.global::<crate::SendState>();
        bind!(sending, on, on_tab_picked, |p| p.show_detail());
        bind!(sending, on, on_copy, |_p, value: SharedString| {
            crate::clipboard::set_text(&value);
        });
        bind!(d, on, on_act, |p, action: SharedString| p.detail_action(&action));
        bind!(d, on, on_tab_picked, |p| p.show_detail());
        bind!(d, on, on_sort_parts, |p, column: i32| p.sort_parts(column));
        bind!(d, on, on_sort_sources, |p, column: i32| p.sort_sources(column));
        bind!(d, on, on_copy, |_p, value: SharedString| crate::clipboard::set_text(
            &value
        ));
        bind!(w, on, on_selected_changed, |p| p.selected_changed());
        bind!(w, on, on_settings_asked, |p, category: i32| p
            .open_settings(Some(category).filter(|c| *c >= 0)));
        bind!(w, on, on_share_asked, |p| p.show_share());
        Self::connect_questions(w, on);
        let ls = w.global::<crate::LogState>();
        bind!(ls, on, on_toggle, |p, id: i32| p.log_toggled(id));
        bind!(ls, on, on_copy, |p, id: i32, detailed: bool| p.log_copy(id, detailed));
        bind!(ls, on, on_only_download, |p, id: i32| p.log_only_of_panel(id));
        bind!(w.global::<crate::DetailState>(), on, on_show_all_logs, |p| p
            .show_all_logs());
        let st = w.global::<crate::StreamState>();
        bind!(st, on, on_track_picked, |p, i: i32| p.stream_track_picked(i));
        bind!(st, on, on_filter_picked, |p, i: i32| p.stream_filter_picked(i));
        bind!(st, on, on_timeline_picked, |p, f: f32| p.stream_timeline_picked(f));
        bind!(st, on, on_retry_all, |p| p.stream_retry_all());
        bind!(st, on, on_retry_one, |p, i: i32| p.stream_retry_one(i));
        bind!(st, on, on_merge, |p| p.stream_merge());
        bind!(w, on, on_refresh_apply, |p, force: bool| p.apply_refresh(force));
        bind!(w, on, on_limits_apply, |p| p.apply_limits());
        bind!(w, on, on_mirrors_apply, |p| p.apply_mirrors());
        bind!(w, on, on_checksum_calculate, |p| p.calculate_checksum());
        bind!(w, on, on_checksum_expected_edited, |p| p.checksum_edited());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unchanged_download_makes_an_equal_row() {
        let f = Formats {
            decimal: '.',
            bits: false,
            units: DurationUnits {
                day: "d",
                hour: "h",
                minute: "m",
                second: "s",
            },
        };
        let mut d = Download::new("https://example.com/a.zip", "a.zip", 1);
        d.status = Status::Completed;
        d.total_bytes = Some(10);
        assert_eq!(ui_row(&d, None, false, false, &f), ui_row(&d, None, false, false, &f));
        let mut list = ListState::default();
        assert_eq!(list_row_with(&d, &list, None, &f).hold, "");
        list.holds.insert(d.id, "public network".into());
        assert_eq!(list_row_with(&d, &list, None, &f).hold, "public network");
    }

    fn ids(list: &[i32]) -> Vec<DownloadId> {
        list.iter().copied().map(id_of).collect()
    }

    fn rows(list: &[i32]) -> Vec<DownloadRow> {
        let row = |&id: &i32| DownloadRow {
            id,
            ..DownloadRow::default()
        };
        list.iter().map(row).collect()
    }

    #[test]
    fn the_details_follow_a_single_choice() {
        let order = ids(&[1, 2]);
        let mut s = Selection::default();
        assert_eq!(detail_of(&s), Some(-1));
        s.pick(&order, DownloadId(2), Pick::Only);
        assert_eq!(detail_of(&s), Some(2));
        s.pick(&order, DownloadId(1), Pick::Toggle);
        assert_eq!(detail_of(&s), None, "several leave the details as they are");
    }

    #[test]
    fn only_downloads_that_are_still_there_have_details() {
        let named = |id| {
            let mut d = Download::new("https://example.com/a.zip", "a.zip", 1);
            d.id = DownloadId(id);
            d
        };
        let mut s = ListState {
            items: vec![named(1), named(2)],
            deleted: vec![named(3)],
            ..ListState::default()
        };
        s.undo.hidden.insert(DownloadId(2));
        assert_eq!([1, 2, 3, 4].map(|id| s.has_details(id)), [true, false, true, false]);
    }

    #[test]
    fn a_shared_torrent_has_its_file_too() {
        let mut d = Download::new("https://example.com/a.zip", "a.zip", 1);
        for (status, expected) in [
            (Status::Completed, true),
            (Status::Seeding, true),
            (Status::Paused, false),
        ] {
            d.status = status;
            d.file_ref = Some("a.zip".into());
            assert_eq!(has_file(&d), expected, "{status:?}");
            d.file_ref = None;
            assert!(!has_file(&d), "{status:?} without a file");
        }
    }

    #[test]
    fn the_shown_rows_become_the_new_ones() {
        let model = VecModel::from(rows(&[1, 2, 3]));
        let mut before = vec![1, 2, 3];
        let lists = [
            vec![1, 2, 3, 4],
            vec![0, 1, 2, 3, 4],
            vec![0, 1, 9, 3, 4],
            vec![0, 3, 4],
            vec![0, 5, 6, 7, 4],
            vec![],
            vec![5],
            (0..200).collect(),
            vec![199],
        ];
        for after in lists {
            put_rows(&model, &ids(&before), rows(&after));
            assert_eq!(model.iter().map(|r| r.id).collect::<Vec<_>>(), after);
            before = after;
        }
    }
}
