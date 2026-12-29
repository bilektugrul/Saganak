//! The Trackers, Peers, Pieces, Sharing and Speed tabs of a torrent's details.

use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::format;
use saganak_domain::torrent::trackers::masked;
use saganak_domain::torrent::{LimitAction, SeedStop, ShareChoice, ShareLimits, StopCondition};
use saganak_i18n::texts;
use saganak_service::torrent::{LiveMap, SharingState, TorrentCallError, TorrentLive, TrackerRow, TrackerState};
use saganak_torrent::details::{PeerRow, PieceMap};
use saganak_torrent::relay::DropReason;
use slint::{ComponentHandle, Model, ModelRc, SharedString};

use super::piece_image::{self, Colors};
use super::torrent_settings::{ratio_from, ratio_shown};
use super::torrent_tabs::{GENERAL, PEERS, PIECES, SPEED, TRACKERS};
use super::{Presenter, keep_rows, later};
use crate::adding::now_ms;
use crate::list::Formats;
use crate::order::{Order, compare};
use crate::{AppWindow, PeerItem, SourceState, Theme, TorrentDialogState, TorrentTabsState, TrackerItem};

/// How often the open tab asks for new figures.
const EVERY: Duration = Duration::from_secs(2);
const SAMPLES: usize = 120;
const ACTIONS: [LimitAction; 3] = [
    LimitAction::StopSeeding,
    LimitAction::Remove,
    LimitAction::RemoveWithFiles,
];

/// What the dialogs over the window ask, as their `kind`.
mod ask {
    pub const NOTHING: i32 = 0;
    pub const EDIT_TRACKERS: i32 = 1;
    pub const ADD_TRACKERS: i32 = 2;
    pub const ADD_PEERS: i32 = 3;
    pub const REMOVE_TRACKER: i32 = 4;
    pub const BAN_PEER: i32 = 5;
    pub const CHECK_AGAIN: i32 = 6;
    pub const RENAME: i32 = 7;
    pub const MOVE: i32 = 8;
}

pub enum Figures {
    Trackers(Option<Vec<TrackerRow>>),
    Peers(Vec<PeerRow>),
    Pieces(Option<PieceMap>),
    Sharing(Option<SharingState>),
}

/// Asking for figures, and what the rows on screen stand for.
#[derive(Default)]
pub struct Asking {
    at: Option<Instant>,
    pending: bool,
    filled: bool,
    /// The figures on screen, to show them again in another order.
    last: Option<Figures>,
    trackers: Vec<String>,
    peers: Vec<String>,
    /// The address of the row chosen in the open tab.
    chosen: String,
}

impl Asking {
    pub(super) fn refill(&mut self) {
        self.filled = false;
        self.at = None;
    }
}

/// The last speeds of each running torrent, down and up.
pub type Speeds = HashMap<DownloadId, VecDeque<(u64, u64)>>;

fn dropped_text(reason: DropReason) -> &'static str {
    match reason {
        DropReason::LocalHost | DropReason::LocalAddress => "torrent_tracker_local",
        DropReason::BlockedAddress => "torrent_tracker_blocked",
        DropReason::UdpBehindProxy => "torrent_tracker_udp_proxy",
        DropReason::Unsupported => "torrent_tracker_unsupported",
    }
}

const fn stop_text(stop: SeedStop) -> &'static str {
    match stop {
        SeedStop::AwaitingConsent => "torrent_stop_consent",
        SeedStop::Declined => "torrent_stop_declined",
        SeedStop::User | SeedStop::PauseAll | SeedStop::FilesChanged => "torrent_stop_user",
        SeedStop::Limit(_) => "torrent_stop_limit",
        SeedStop::Metered => "torrent_stop_metered",
        SeedStop::Background => "torrent_stop_background",
        SeedStop::Waiting => "torrent_stop_waiting",
    }
}

fn number(text: &str) -> Option<u32> {
    text.trim().parse().ok()
}

fn shown<T: ToString>(value: Option<T>) -> SharedString {
    value.map_or_default(|v| v.to_string().into())
}

fn peers_order(st: &TorrentTabsState<'_>) -> Order {
    Order {
        column: st.get_peers_sort(),
        descending: st.get_peers_descending(),
    }
}

fn trackers_order(st: &TorrentTabsState<'_>) -> Order {
    Order {
        column: st.get_trackers_sort(),
        descending: st.get_trackers_descending(),
    }
}

/// The peers by a column of their table; those alike stay in the order of their addresses.
fn sorted_peers(rows: &[PeerRow], order: Order) -> Vec<&PeerRow> {
    fn address(r: &PeerRow) -> Option<std::net::SocketAddr> {
        r.addr.parse().ok()
    }
    fn name(text: Option<&String>) -> Option<String> {
        text.filter(|t| !t.is_empty()).map(|t| t.to_lowercase())
    }
    let mut list: Vec<&PeerRow> = rows.iter().collect();
    let down = order.descending;
    let figure = |a: u64, b: u64| compare(Some(a), Some(b), down);
    let by = |a: &PeerRow, b: &PeerRow| match order.column {
        0 => compare(address(a), address(b), down),
        1 => compare(name(a.client.as_ref()), name(b.client.as_ref()), down),
        2 => compare(name(a.kind.as_ref()), name(b.kind.as_ref()), down),
        3 => compare(Some(a.incoming), Some(b.incoming), down),
        4 => compare(
            Some(a.pieces).filter(|p| *p > 0),
            Some(b.pieces).filter(|p| *p > 0),
            down,
        ),
        5 => figure(a.down_bps, b.down_bps),
        6 => figure(a.up_bps, b.up_bps),
        7 => figure(a.downloaded, b.downloaded),
        _ => figure(a.uploaded, b.uploaded),
    };
    if order.column >= 0 {
        list.sort_by(|a, b| by(a, b).then_with(|| compare(address(a), address(b), false)));
    }
    list
}

/// The trackers by a column of their table; those alike stay in the torrent's order.
fn sorted_trackers(rows: &[TrackerRow], order: Order) -> Vec<&TrackerRow> {
    fn rank(r: &TrackerRow) -> u8 {
        match r.state {
            TrackerState::Working => 0,
            TrackerState::Udp => 1,
            TrackerState::NotContacted => 2,
            TrackerState::Failed(_) => 3,
            TrackerState::Dropped(_) => 4,
        }
    }
    let mut list: Vec<&TrackerRow> = rows.iter().collect();
    let down = order.descending;
    list.sort_by(|a, b| match order.column {
        0 => compare(Some(a.url.to_lowercase()), Some(b.url.to_lowercase()), down),
        1 => compare(Some(rank(a)), Some(rank(b)), down),
        2 => compare(a.seeds, b.seeds, down),
        3 => compare(a.leechers, b.leechers, down),
        _ => Ordering::Equal,
    });
    list
}

/// Where the chosen address is among the rows; -1 when it is gone.
fn place<'a>(mut rows: impl Iterator<Item = &'a str>, chosen: &str) -> i32 {
    rows.position(|r| r == chosen)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(-1)
}

/// Marks one row as the chosen one and the others as not.
fn mark_row<T: Clone + 'static>(rows: &ModelRc<T>, chosen: i32, mark: impl Fn(&mut T) -> &mut bool) {
    for i in 0..rows.row_count() {
        let Some(mut row) = rows.row_data(i) else { continue };
        let on = i32::try_from(i) == Ok(chosen);
        if *mark(&mut row) != on {
            *mark(&mut row) = on;
            rows.set_row_data(i, row);
        }
    }
}

fn line_path(values: impl Iterator<Item = u64>, top: u64) -> SharedString {
    use std::fmt::Write;
    let mut out = String::new();
    for (i, v) in values.enumerate() {
        let start = if i == 0 { "M" } else { " L" };
        // In thousandths, so no float is needed.
        let y = 1050 - (u128::from(v) * 1000 / u128::from(top.max(1))).min(1000);
        let _ = write!(out, "{start} {i} {}.{:03}", y / 1000, y % 1000);
    }
    out.into()
}

impl Presenter {
    pub(super) fn keep_torrent_speeds(&self, map: &LiveMap) {
        let mut speeds = self.speeds.borrow_mut();
        speeds.retain(|id, _| map.contains_key(id));
        for (id, live) in map {
            let list = speeds.entry(*id).or_default();
            list.push_back((live.down, live.up));
            if list.len() > SAMPLES {
                list.pop_front();
            }
        }
    }

    /// The speeds and peers on the progress card, which come from the torrent engine.
    pub(super) fn fill_torrent_card(&self, w: &AppWindow, d: &Download, live: Option<&TorrentLive>, f: &Formats<'_>) {
        let st = w.global::<crate::DetailState>();
        let card = w.global::<crate::TorrentDetailState>();
        let Some(live) = live.filter(|_| matches!(d.status, Status::Downloading | Status::Seeding)) else {
            return;
        };
        let done = {
            let s = self.state.borrow();
            s.live.get(&d.id).map_or(d.downloaded_bytes, |l| l.downloaded)
        };
        let left = d.total_bytes.unwrap_or(0).saturating_sub(done);
        let seconds = match d.status {
            Status::Downloading => left.checked_div(live.down),
            _ => None,
        };
        st.set_running(true);
        st.set_speed(format::speed(live.down, f.bits, f.decimal).into());
        card.set_up_speed(format::speed(live.up, f.bits, f.decimal).into());
        st.set_eta(seconds.map_or_else(|| "—".into(), |s| format::duration(s, f.units).into()));
        st.set_connections(live.peers.to_string().into());
        let speeds = self.speeds.borrow();
        let list = speeds.get(&d.id);
        let top = list.and_then(|l| l.iter().map(|s| s.0).max()).unwrap_or(0).max(1);
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let history: Vec<f32> = list
            .into_iter()
            .flatten()
            .map(|s| (s.0 as f64 / top as f64) as f32)
            .collect();
        st.set_history_path(crate::detail::graph_path(&history).into());
        st.set_history_width(i32::try_from(history.len()).unwrap_or(0));
    }

    /// Asks for the open tab's figures again unless that was just done.
    pub(super) fn update_torrent_figures(&self, w: &AppWindow, d: &Download, tab: i32) {
        if tab == SPEED {
            self.show_torrent_speed(w, d.id);
            return;
        }
        {
            let mut tabs = self.tabs.borrow_mut();
            let asking = &mut tabs.asking;
            if !asking.filled {
                asking.filled = true;
                clear(w);
                fill_choices(w, d, self.decimal());
            }
            if asking.pending || asking.at.is_some_and(|t| t.elapsed() < EVERY) {
                return;
            }
            asking.pending = true;
            asking.at = Some(Instant::now());
        }
        let (service, id) = (self.service.clone(), d.id);
        self.rt.spawn(async move {
            let figures = match tab {
                TRACKERS => Figures::Trackers(service.torrent_trackers(id).ok()),
                PEERS => Figures::Peers(service.torrent_peers(id).await),
                PIECES => Figures::Pieces(service.torrent_pieces(id).await),
                _ => Figures::Sharing(service.torrent_sharing(id)),
            };
            later(move |p| p.torrent_figures(id, tab, figures));
        });
    }

    fn torrent_figures(&self, id: DownloadId, tab: i32, figures: Figures) {
        let Some(w) = self.window() else { return };
        {
            let mut tabs = self.tabs.borrow_mut();
            if !tabs.is_open(id, tab) {
                return;
            }
            tabs.asking.pending = false;
        }
        let st = w.global::<TorrentTabsState>();
        match &figures {
            Figures::Trackers(rows) => self.show_trackers(&st, id, rows.as_deref()),
            Figures::Peers(rows) => self.show_peers(&st, rows),
            Figures::Pieces(map) => self.show_pieces(&w, id, map.as_ref()),
            Figures::Sharing(s) if tab == GENERAL => self.show_general_sharing(&w, id, s.as_ref()),
            Figures::Sharing(s) => self.show_sharing(&st, s.as_ref()),
        }
        self.tabs.borrow_mut().asking.last = Some(figures);
    }

    /// Shows the trackers or peers on screen again; asking for new ones so soon would upset their speeds.
    fn show_figures_again(&self) {
        let Some(w) = self.window() else { return };
        let (id, last) = {
            let mut tabs = self.tabs.borrow_mut();
            (tabs.torrent(), tabs.asking.last.take())
        };
        let st = w.global::<TorrentTabsState>();
        match (id, &last) {
            (Some(id), Some(Figures::Trackers(rows))) => self.show_trackers(&st, id, rows.as_deref()),
            (_, Some(Figures::Peers(rows))) => self.show_peers(&st, rows),
            _ => {}
        }
        self.tabs.borrow_mut().asking.last = last;
    }

    /// A click on a title of the peers.
    pub(super) fn sort_torrent_peers(&self, column: i32) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentTabsState>();
        let order = peers_order(&st).clicked(column, column >= 4);
        st.set_peers_sort(order.column);
        st.set_peers_descending(order.descending);
        self.show_figures_again();
    }

    /// A click on a title of the trackers.
    pub(super) fn sort_torrent_trackers(&self, column: i32) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentTabsState>();
        let order = trackers_order(&st).clicked(column, column >= 2);
        st.set_trackers_sort(order.column);
        st.set_trackers_descending(order.descending);
        self.show_figures_again();
    }

    /// The user changed something the open tab shows.
    fn ask_figures_again(&self) {
        {
            let mut tabs = self.tabs.borrow_mut();
            tabs.asking.at = None;
            tabs.asking.pending = false;
        }
        self.show_detail();
    }

    fn show_trackers(&self, st: &TorrentTabsState<'_>, id: DownloadId, rows: Option<&[TrackerRow]>) {
        let t = &texts();
        let now = now_ms();
        st.set_trackers_known(rows.is_some());
        let rows = sorted_trackers(rows.unwrap_or_default(), trackers_order(st));
        let chosen = self.tabs.borrow().asking.chosen.clone();
        st.set_tracker_row(place(rows.iter().map(|r| r.url.as_str()), &chosen));
        let items: Vec<TrackerItem> = rows
            .iter()
            .map(|r| {
                let (key, tone, failure) = match &r.state {
                    TrackerState::NotContacted => ("torrent_tracker_waiting", 0, None),
                    TrackerState::Working => ("torrent_tracker_works", 1, None),
                    TrackerState::Failed(e) => ("torrent_tracker_failed", 2, Some(e)),
                    TrackerState::Udp => ("torrent_tracker_udp", 0, None),
                    TrackerState::Dropped(reason) => (dropped_text(*reason), 3, None),
                };
                let mut state = t.get(key, &[]);
                if let Some(at) = r.heard_at {
                    let seconds = u64::try_from(now.saturating_sub(at) / 1000).unwrap_or(0);
                    let ago = self.with_formats(|f| format::duration(seconds, f.units));
                    state = t.get("torrent_tracker_ago", &[&state, &ago]);
                }
                let url = masked(&r.url);
                TrackerItem {
                    secret: url != r.url,
                    url: url.into(),
                    tier: t.get("torrent_tier", &[&(r.tier + 1)]).into(),
                    state: state.into(),
                    tone,
                    message: failure.or(r.warning.as_ref()).map_or_default(|m| m.as_str().into()),
                    seeds: shown(r.seeds),
                    leechers: shown(r.leechers),
                    downloaded: shown(r.downloaded),
                    selected: r.url == chosen,
                }
            })
            .collect();
        keep_rows(&st.get_trackers(), items, |m| st.set_trackers(m));
        self.tabs.borrow_mut().asking.trackers = rows.iter().map(|r| r.url.clone()).collect();
        let private = self
            .download(id)
            .is_some_and(|d| d.torrent.is_some_and(|spec| spec.private));
        let s = self.settings.borrow();
        let source = |name: &str, on: bool| SourceState {
            name: t.get(name, &[]).into(),
            state: t
                .get(
                    match (private, on) {
                        (true, _) => "torrent_source_private",
                        (false, true) => "torrent_source_on",
                        (false, false) => "torrent_source_off",
                    },
                    &[],
                )
                .into(),
        };
        let sources = vec![
            source("torrent_source_dht", s.torrent_dht),
            source("torrent_source_pex", true),
            source("torrent_source_lsd", s.torrent_lsd),
        ];
        keep_rows(&st.get_other_sources(), sources, |m| st.set_other_sources(m));
    }

    fn show_peers(&self, st: &TorrentTabsState<'_>, rows: &[PeerRow]) {
        let rows = sorted_peers(rows, peers_order(st));
        let chosen = self.tabs.borrow().asking.chosen.clone();
        st.set_peer_row(place(rows.iter().map(|r| r.addr.as_str()), &chosen));
        let items: Vec<PeerItem> = self.with_formats(|f| {
            let speed = |v| format::speed(v, f.bits, f.decimal).into();
            rows.iter()
                .map(|r| PeerItem {
                    addr: r.addr.as_str().into(),
                    client: r.client.as_deref().unwrap_or_default().into(),
                    kind: r.kind.as_deref().unwrap_or_default().to_uppercase().into(),
                    incoming: r.incoming,
                    selected: r.addr == chosen,
                    pieces: shown((r.pieces > 0).then_some(r.pieces)),
                    down: speed(r.down_bps),
                    up: speed(r.up_bps),
                    downloaded: format::bytes(r.downloaded, f.decimal).into(),
                    uploaded: format::bytes(r.uploaded, f.decimal).into(),
                })
                .collect()
        });
        st.set_peers_line(texts().get("torrent_peers_line", &[&rows.len()]).into());
        keep_rows(&st.get_peers(), items, |m| st.set_peers(m));
        self.tabs.borrow_mut().asking.peers = rows.iter().map(|r| r.addr.clone()).collect();
    }

    fn show_pieces(&self, w: &AppWindow, id: DownloadId, map: Option<&PieceMap>) {
        let Some(d) = self.download(id) else { return };
        let Some(spec) = &d.torrent else { return };
        let whole;
        let map = if let Some(map) = map {
            map
        } else {
            // Not running: a finished one has them all, of the others only the amount is known.
            let all = d.status == Status::Completed;
            let bytes = (spec.pieces as usize).div_ceil(8);
            whole = PieceMap {
                have: vec![if all { 0xff } else { 0 }; bytes].into(),
                total: spec.pieces,
                arriving: [].into(),
            };
            &whole
        };
        show_piece_map(w, map);
        let st = w.global::<TorrentTabsState>();
        let size = format::bytes(u64::from(spec.piece_length), self.decimal());
        let line = texts().get("torrent_pieces_line", &[&piece_image::count(map), &map.total, &size]);
        st.set_pieces_line(line.into());
    }

    fn show_sharing(&self, st: &TorrentTabsState<'_>, s: Option<&SharingState>) {
        let Some(s) = s else { return };
        let decimal = self.decimal();
        let time = |ms: u64| self.with_formats(|f| format::duration(ms / 1000, f.units));
        st.set_uploaded(format::bytes(s.uploaded, decimal).into());
        st.set_ratio(ratio_shown(s.ratio_percent, decimal).into());
        st.set_seeding_time(time(s.seeding_ms).into());
        st.set_time_left(s.time_left_ms.map_or_default(|ms| time(ms).into()));
        st.set_stopped(s.stopped.map_or_default(|r| texts().get(stop_text(r), &[]).into()));
    }

    /// How long it ran in all, and its ratio for each of those days.
    fn show_general_sharing(&self, w: &AppWindow, id: DownloadId, s: Option<&SharingState>) {
        const DAY_MS: u64 = 86_400_000;
        let (Some(s), Some(d)) = (s, self.download(id)) else {
            return;
        };
        let decimal = self.decimal();
        let t = w.global::<crate::TorrentDetailState>();
        let active = d.active_ms + s.seeding_ms;
        let time = self.with_formats(|f| format::duration(active / 1000, f.units));
        t.set_active(if active >= 1000 {
            time.into()
        } else {
            SharedString::new()
        });
        t.set_upload(format::bytes(s.uploaded, decimal).into());
        t.set_ratio(ratio_shown(s.ratio_percent, decimal).into());
        // Less than an hour tells nothing about a day.
        let popularity = (active >= DAY_MS / 24)
            .then(|| u128::from(s.ratio_percent) * u128::from(DAY_MS) / u128::from(active))
            .and_then(|p| u32::try_from(p).ok());
        t.set_popularity(popularity.map_or_default(|p| ratio_shown(p, decimal).into()));
    }

    fn show_torrent_speed(&self, w: &AppWindow, id: DownloadId) {
        let speeds = self.speeds.borrow();
        let empty = VecDeque::new();
        let list = speeds.get(&id).unwrap_or(&empty);
        let top = list.iter().map(|(d, u)| (*d).max(*u)).max().unwrap_or(0);
        let (down, up) = list.back().copied().unwrap_or_default();
        let st = w.global::<TorrentTabsState>();
        st.set_down_path(line_path(list.iter().map(|s| s.0), top));
        st.set_up_path(line_path(list.iter().map(|s| s.1), top));
        st.set_speed_points(i32::try_from(list.len()).unwrap_or(0));
        self.with_formats(|f| {
            let speed = |v| SharedString::from(format::speed(v, f.bits, f.decimal));
            st.set_down_now(speed(down));
            st.set_up_now(speed(up));
            st.set_speed_top(texts().get("torrent_speed_top", &[&speed(top)]).into());
        });
    }

    pub(super) fn torrent_announce(&self) {
        let Some(id) = self.selected() else { return };
        let service = self.service.clone();
        self.rt.spawn(async move { service.reannounce(&[id]).await });
    }

    fn open_torrent_dialog(&self, ids: Vec<DownloadId>, kind: i32, text: &str) {
        let Some(w) = self.window() else { return };
        self.ask_about(ids);
        let st = w.global::<TorrentDialogState>();
        st.set_text(text.into());
        st.set_detail(SharedString::new());
        st.set_message(SharedString::new());
        st.set_kind(kind);
    }

    /// One of the dialogs of the torrent whose details are shown.
    fn open_tab_dialog(&self, kind: i32, text: &str) {
        self.open_torrent_dialog(self.selected().into_iter().collect(), kind, text);
    }

    /// Asks about one of its trackers or peers.
    fn open_target_dialog(&self, kind: i32, target: &str) {
        self.open_tab_dialog(kind, "");
        target.clone_into(&mut self.state.borrow_mut().asked.target);
        if let Some(w) = self.window() {
            w.global::<TorrentDialogState>().set_detail(masked(target).into());
        }
    }

    pub(super) fn open_recheck_dialog(&self, ids: Vec<DownloadId>, names: &str) {
        self.open_torrent_dialog(ids, ask::CHECK_AGAIN, "");
        if let Some(w) = self.window() {
            w.global::<TorrentDialogState>().set_detail(names.into());
        }
    }

    pub(super) fn open_rename_dialog(&self, id: DownloadId, name: &str) {
        self.open_torrent_dialog(vec![id], ask::RENAME, name);
    }

    /// `dir` is where the torrents called `names` go.
    pub(super) fn open_move_dialog(&self, ids: Vec<DownloadId>, names: &str, dir: &str) {
        self.open_torrent_dialog(ids, ask::MOVE, dir);
        if let Some(w) = self.window() {
            w.global::<TorrentDialogState>().set_detail(names.into());
        }
    }

    pub(super) fn torrent_edit_trackers(&self) {
        let Some(id) = self.selected() else { return };
        if let Ok(text) = self.service.tracker_text(id) {
            self.open_tab_dialog(ask::EDIT_TRACKERS, &text);
        }
    }

    pub(super) fn torrent_add_trackers(&self) {
        self.open_tab_dialog(ask::ADD_TRACKERS, "");
    }

    pub(super) fn torrent_add_peers(&self) {
        self.open_tab_dialog(ask::ADD_PEERS, "");
    }

    pub(super) fn torrent_tracker_action(&self, row: i32, action: &str) {
        let url = usize::try_from(row)
            .ok()
            .and_then(|i| self.tabs.borrow().asking.trackers.get(i).cloned());
        let Some(url) = url else { return };
        match action {
            "copy" => crate::clipboard::set_text(&url),
            "edit" => self.torrent_edit_trackers(),
            "remove" => self.open_target_dialog(ask::REMOVE_TRACKER, &url),
            _ => {}
        }
    }

    pub(super) fn torrent_tracker_chosen(&self, row: i32) {
        let Some(w) = self.window() else { return };
        self.choose_row(row, |asking| &asking.trackers);
        let st = w.global::<TorrentTabsState>();
        st.set_tracker_row(row);
        mark_row(&st.get_trackers(), row, |r| &mut r.selected);
    }

    pub(super) fn torrent_peer_chosen(&self, row: i32) {
        let Some(w) = self.window() else { return };
        self.choose_row(row, |asking| &asking.peers);
        let st = w.global::<TorrentTabsState>();
        st.set_peer_row(row);
        mark_row(&st.get_peers(), row, |r| &mut r.selected);
    }

    fn choose_row(&self, row: i32, of: impl Fn(&Asking) -> &Vec<String>) {
        let asking = &mut self.tabs.borrow_mut().asking;
        let address = usize::try_from(row).ok().and_then(|i| of(asking).get(i).cloned());
        asking.chosen = address.unwrap_or_default();
    }

    pub(super) fn torrent_peer_action(&self, row: i32, action: &str) {
        let addr = usize::try_from(row)
            .ok()
            .and_then(|i| self.tabs.borrow().asking.peers.get(i).cloned());
        let Some(addr) = addr else { return };
        match action {
            "copy" => crate::clipboard::set_text(&addr),
            "ban" => self.open_target_dialog(ask::BAN_PEER, &addr),
            _ => {}
        }
    }

    pub(super) fn torrent_dialog_apply(&self) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentDialogState>();
        match st.get_kind() {
            ask::CHECK_AGAIN => return self.recheck_asked(),
            ask::RENAME => return self.rename_asked(st.get_text().into()),
            ask::MOVE => return self.move_asked(&st.get_text()),
            _ => {}
        }
        let Some((id, turn)) = self.asked() else { return };
        let target = self.state.borrow().asked.target.clone();
        let text = st.get_text().to_string();
        let list = |id| self.service.tracker_text(id).unwrap_or_default();
        match st.get_kind() {
            ask::EDIT_TRACKERS => self.save_trackers(id, turn, text),
            ask::ADD_TRACKERS => self.save_trackers(id, turn, format!("{}\n\n{text}", list(id))),
            ask::REMOVE_TRACKER => {
                let all = list(id);
                let kept: Vec<&str> = all.lines().filter(|l| l.trim() != target).collect();
                self.save_trackers(id, turn, kept.join("\n"));
            }
            ask::ADD_PEERS => self.save_peers(id, turn, &text),
            ask::BAN_PEER => {
                if let Ok(addr) = target.parse::<std::net::SocketAddr>() {
                    let service = self.service.clone();
                    self.rt.spawn(async move { service.ban_peers(&[addr.ip()]) });
                }
                st.set_kind(ask::NOTHING);
            }
            _ => {}
        }
    }

    fn save_trackers(&self, id: DownloadId, turn: u64, text: String) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            let saved = service.set_trackers(id, &text).await;
            later(move |p| p.trackers_saved(turn, &saved));
        });
    }

    fn trackers_saved(&self, turn: u64, saved: &Result<(), TorrentCallError>) {
        if saved.is_ok() {
            self.ask_figures_again();
        }
        let Some(w) = self.window().filter(|_| self.still_asked(turn)) else {
            return;
        };
        let st = w.global::<TorrentDialogState>();
        match saved {
            Ok(()) => st.set_kind(ask::NOTHING),
            Err(TorrentCallError::BadTrackers(lines)) => {
                let first = lines.first().map_or("", |l| l.text.as_str());
                st.set_message(texts().get("torrent_bad_tracker", &[&first]).into());
            }
            Err(e) => st.set_message(e.to_string().into()),
        }
    }

    fn save_peers(&self, id: DownloadId, turn: u64, text: &str) {
        let peers: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
        let service = self.service.clone();
        self.rt.spawn(async move {
            let report = service.add_peers(id, &peers).await;
            later(move |p| {
                let all = report.as_ref().is_ok_and(|r| r.bad.is_empty() && r.refused.is_empty());
                if all {
                    p.ask_figures_again();
                }
                let Some(w) = p.window().filter(|_| p.still_asked(turn)) else {
                    return;
                };
                let st = w.global::<TorrentDialogState>();
                match report {
                    Ok(_) if all => st.set_kind(ask::NOTHING),
                    Ok(r) if r.bad.is_empty() => {
                        st.set_message(texts().get("torrent_refused_peer", &[&r.refused.join(", ")]).into());
                    }
                    Ok(r) => st.set_message(texts().get("torrent_bad_peer", &[&r.bad.join(", ")]).into()),
                    Err(e) => st.set_message(e.to_string().into()),
                }
            });
        });
    }

    pub(super) fn torrent_choice_picked(&self, index: i32) {
        let choice = match index {
            0 => ShareChoice::Global,
            1 => ShareChoice::Unlimited,
            _ => return,
        };
        self.service.set_share(&self.limited_torrents(), choice);
        self.ask_figures_again();
    }

    /// Applies the speed limits and the own sharing limits of the open torrent or the chosen ones.
    pub(super) fn torrent_apply(&self) {
        self.torrent_apply_limits();
        if self
            .window()
            .is_some_and(|w| w.global::<TorrentTabsState>().get_choice() == 2)
        {
            self.torrent_apply_share();
        }
    }

    fn torrent_apply_share(&self) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentTabsState>();
        let action = usize::try_from(st.get_limit_action()).ok().and_then(|i| ACTIONS.get(i));
        let limits = ShareLimits {
            ratio_percent: ratio_from(&st.get_limit_ratio()),
            seeding_minutes: number(&st.get_limit_minutes()),
            inactive_minutes: number(&st.get_limit_idle()),
            other_seeds: number(&st.get_limit_seeds()),
            action: action.copied().unwrap_or_default(),
            match_all: st.get_limit_all(),
        };
        self.service
            .set_share(&self.limited_torrents(), ShareChoice::Own(limits));
        self.ask_figures_again();
    }

    pub(super) fn torrent_stop_picked(&self, on: bool) {
        let stop = if on {
            StopCondition::Checked
        } else {
            StopCondition::Nothing
        };
        for id in self.limited_torrents() {
            self.service.set_stop_condition(id, stop);
        }
    }

    fn torrent_apply_limits(&self) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentTabsState>();
        let bytes = |text: &str| number(text).map_or(0, |kib| u64::from(kib) * 1024);
        let peers = number(&st.get_max_peers()).map_or(0, |n| u16::try_from(n).unwrap_or(u16::MAX));
        let (down, up) = (bytes(&st.get_max_down()), bytes(&st.get_max_up()));
        for id in self.limited_torrents() {
            self.service.set_torrent_limits(id, down, up, peers);
        }
    }
}

pub fn show_piece_map(w: &AppWindow, map: &PieceMap) {
    let theme = w.global::<Theme>();
    let rgb = |c: slint::Color| slint::Rgb8Pixel::new(c.red(), c.green(), c.blue());
    let image = piece_image::draw(
        map,
        Colors {
            have: rgb(theme.get_primary()),
            none: rgb(theme.get_surface_container_highest()),
            gap: rgb(theme.get_surface_container_low()),
        },
    );
    let st = w.global::<TorrentTabsState>();
    #[allow(clippy::cast_precision_loss)]
    st.set_pieces_aspect(image.height() as f32 / image.width().max(1) as f32);
    st.set_pieces(slint::Image::from_rgb8(image));
}

/// The figures of the torrent shown before don't belong to this one.
fn clear(w: &AppWindow) {
    let st = w.global::<TorrentTabsState>();
    st.set_trackers(ModelRc::default());
    st.set_peers(ModelRc::default());
    st.set_peers_line(SharedString::new());
    st.set_tracker_row(-1);
    st.set_peer_row(-1);
    let t = w.global::<crate::TorrentDetailState>();
    t.set_active(SharedString::new());
    t.set_popularity(SharedString::new());
}

/// Puts the torrent's own choices into the fields once, so typing isn't overwritten later.
pub(super) fn fill_choices(w: &AppWindow, d: &Download, decimal: char) {
    let Some(spec) = &d.torrent else { return };
    let st = w.global::<TorrentTabsState>();
    let (index, limits) = match spec.share {
        ShareChoice::Global => (0, ShareLimits::default()),
        ShareChoice::Unlimited => (1, ShareLimits::default()),
        ShareChoice::Own(limits) => (2, limits),
    };
    st.set_choice(index);
    st.set_limit_ratio(limits.ratio_percent.map_or_default(|p| ratio_shown(p, decimal).into()));
    st.set_limit_minutes(shown(limits.seeding_minutes));
    st.set_limit_idle(shown(limits.inactive_minutes));
    st.set_limit_seeds(shown(limits.other_seeds));
    st.set_limit_all(limits.match_all);
    let action = ACTIONS.iter().position(|a| *a == limits.action).unwrap_or(0);
    st.set_limit_action(i32::try_from(action).unwrap_or(0));
    st.set_stop_checked(spec.stop_after == StopCondition::Checked);
    let kib = |bytes: u64| shown(Some(bytes / 1024).filter(|k| *k > 0));
    st.set_max_down(kib(d.speed_limit));
    st.set_max_up(kib(spec.upload_limit));
    st.set_max_peers(shown(Some(spec.peer_limit).filter(|p| *p > 0)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratios_are_typed_with_either_mark() {
        assert_eq!(ratio_from("1.5"), Some(150));
        assert_eq!(ratio_from("2"), Some(200));
        assert_eq!(ratio_from(" 0,75 "), Some(75));
        assert_eq!(ratio_from("1.256"), Some(125));
        assert_eq!(ratio_from(""), None);
        assert_eq!(ratio_from(".5"), Some(50));
        assert_eq!(ratio_from("x"), None);
    }

    #[test]
    fn peers_are_sorted_by_what_they_show() {
        let peer = |addr: &str, client: Option<&str>, pieces, down_bps| PeerRow {
            addr: addr.into(),
            client: client.map(Into::into),
            pieces,
            down_bps,
            ..PeerRow::default()
        };
        let rows = [
            peer("10.0.0.20:1", Some("qBittorrent"), 0, 50),
            peer("10.0.0.3:1", None, 7, 0),
            peer("[::1]:1", Some("aria2"), 9, 0),
        ];
        let order = |column, descending| {
            let sorted = sorted_peers(&rows, Order { column, descending });
            let place = |p: &&PeerRow| rows.iter().position(|r| r.addr == p.addr).unwrap();
            sorted.iter().map(place).collect::<Vec<_>>()
        };
        assert_eq!(order(crate::order::OWN, false), [0, 1, 2]);
        assert_eq!(order(0, false), [1, 0, 2], "by number, not by letter");
        assert_eq!(order(1, false), [2, 0, 1]);
        assert_eq!(order(1, true), [0, 2, 1], "an unknown client stays last");
        assert_eq!(order(4, true), [2, 1, 0]);
        assert_eq!(order(5, true), [0, 1, 2]);
        assert_eq!(order(5, false), [1, 2, 0]);
    }

    #[test]
    fn trackers_are_sorted_by_what_they_show() {
        let tracker = |url: &str, state, seeds| TrackerRow {
            tier: 0,
            url: url.into(),
            state,
            warning: None,
            seeds,
            leechers: None,
            downloaded: None,
            heard_at: None,
        };
        let rows = [
            tracker("http://c/", TrackerState::Failed("no".into()), None),
            tracker("http://A/", TrackerState::Working, Some(5)),
            tracker("http://b/", TrackerState::Working, Some(9)),
        ];
        let order = |column, descending| {
            let sorted = sorted_trackers(&rows, Order { column, descending });
            sorted.iter().map(|t| &t.url[7..8]).collect::<String>()
        };
        assert_eq!(order(crate::order::OWN, false), "cAb");
        assert_eq!((order(0, false), order(0, true)), ("Abc".into(), "cbA".into()));
        assert_eq!((order(1, false), order(1, true)), ("Abc".into(), "cAb".into()));
        assert_eq!((order(2, true), order(2, false)), ("bAc".into(), "Abc".into()));
        assert_eq!(order(3, true), "cAb");
    }

    #[test]
    fn speeds_become_a_line() {
        let path = line_path([0, 50, 100].into_iter(), 100);
        assert_eq!(path, "M 0 1.050 L 1 0.550 L 2 0.050");
    }
}
