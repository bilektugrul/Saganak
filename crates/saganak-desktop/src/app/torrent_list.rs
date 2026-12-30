//! What torrents add to the list: the sidebar's filters, extra columns and the engine's line under it.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::format;
use saganak_domain::settings::{ListColumn, SortOrder};
use saganak_domain::torrent::ShareLimits;
use saganak_i18n::texts;
use saganak_service::torrent::SharingState;
use saganak_torrent::status::{EngineStatus, StartError};
use slint::{ModelRc, SharedString, VecModel};

use super::{ListState, Presenter, later};
use crate::detail::up_to_date;
use crate::list::columns::{self, Facts};
use crate::list::sends::Sending;
use crate::list::torrent_filters::{self, Hosts, TorrentFilter};
use crate::list::{Figures, Formats};
use crate::{AppWindow, DownloadRow, SideFilter};

/// How long the engine runs before nobody reaching it means something.
const INCOMING_AFTER: Duration = Duration::from_secs(300);
const SPACE_EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct TorrentList {
    pub filter: Option<TorrentFilter>,
    hosts: Hosts,
    /// Which trackers `hosts` was read for.
    read_for: HashMap<DownloadId, u64>,
    reading: bool,
    columns: Vec<ListColumn>,
    sort_by_ratio: bool,
    limits: ShareLimits,
    /// Counters of torrents that don't run; those only change together with the download.
    sharing: HashMap<DownloadId, (Status, u64, SharingState)>,
    places: HashMap<DownloadId, usize>,
    yes: String,
    space: Option<(Instant, Option<u64>)>,
    running_since: Option<Instant>,
}

impl TorrentList {
    fn needs_sharing(&self) -> bool {
        self.sort_by_ratio || columns::needs_sharing(&self.columns)
    }

    pub fn shows(&self, d: &Download, live: &saganak_service::torrent::LiveMap) -> bool {
        self.filter
            .as_ref()
            .is_none_or(|f| torrent_filters::matches(f, d, live.get(&d.id).map(AsRef::as_ref), self.hosts.get(&d.id)))
    }
}

fn tracker_key(d: &Download) -> Option<u64> {
    let spec = d.torrent.as_ref()?;
    let mut h = DefaultHasher::new();
    (&spec.extra_trackers, &spec.removed_trackers, spec.pieces).hash(&mut h);
    Some(h.finish())
}

fn places(items: &[Download]) -> HashMap<DownloadId, usize> {
    let mut waiting: Vec<&Download> = items.iter().filter(|d| d.status == Status::Queued).collect();
    waiting.sort_unstable_by_key(|d| (d.queue_pos.is_none(), d.queue_pos, d.created_at, d.id));
    let mut lines: HashMap<(bool, Option<&str>), usize> = HashMap::new();
    waiting
        .into_iter()
        .map(|d| {
            let torrent = d.torrent.is_some();
            let line = (torrent, d.queue.as_deref().filter(|_| !torrent));
            let at = lines.entry(line).or_default();
            *at += 1;
            (d.id, *at)
        })
        .collect()
}

/// The torrents' speeds, down and up.
pub fn totals(s: &ListState) -> (u64, u64) {
    s.torrents.values().fold((0, 0), |(d, u), l| (d + l.down, u + l.up))
}

/// Adds what is known of a torrent to what it is sorted by.
pub fn figures(s: &ListState, id: DownloadId, own: Figures) -> Figures {
    let some = |n: u64| (n > 0).then_some(n);
    let ratio = s.extra.sharing.get(&id).map(|(_, _, x)| u64::from(x.ratio_percent));
    let Some(live) = s.torrents.get(&id) else {
        return Figures { ratio, ..own };
    };
    Figures {
        speed: some(live.down).or(own.speed),
        up: some(live.up),
        ratio,
        seeds: Some(u64::from(live.seeds)),
        peers: Some(u64::from(live.peers)),
        ..own
    }
}

/// Adds the row's extra columns and what its sharing does.
pub fn fill(row: &mut DownloadRow, d: &Download, s: &ListState, f: &Formats<'_>) {
    let x = Facts {
        live: s.torrents.get(&d.id).map(AsRef::as_ref),
        sharing: s.extra.sharing.get(&d.id).map(|(_, _, s)| s),
        hosts: s.extra.hosts.get(&d.id),
        place: s.extra.places.get(&d.id).copied(),
        limits: s.extra.limits,
        yes: &s.extra.yes,
    };
    if d.torrent.is_some() {
        row.share_stop = crate::torrent_row::stop_index(d);
        row.ratio_limit = columns::ratio_limit(d, &s.extra.limits)
            .filter(|_| d.status == Status::Seeding)
            .map_or_default(|r| columns::ratio(r, f.decimal).into());
    }
    if !s.extra.columns.is_empty() {
        let d = up_to_date(d, s.live.get(&d.id));
        let texts: Vec<SharedString> = s
            .extra
            .columns
            .iter()
            .map(|c| columns::text(*c, &d, &x, f).into())
            .collect();
        row.extras = ModelRc::new(VecModel::from(texts));
    }
}

/// The extra columns of something sent to a device, which have most of a torrent's upload.
pub fn fill_send(row: &mut DownloadRow, x: &Sending, s: &ListState, f: &Formats<'_>) {
    if s.extra.columns.is_empty() {
        return;
    }
    let bytes = |n: u64| format::bytes(n, f.decimal);
    let left = x
        .entry
        .total_bytes
        .unwrap_or(0)
        .saturating_sub(x.entry.downloaded_bytes);
    let texts: Vec<SharedString> = s
        .extra
        .columns
        .iter()
        .map(|c| match c {
            ListColumn::Upload => row.up_speed.clone(),
            ListColumn::Uploaded => bytes(x.entry.downloaded_bytes).into(),
            ListColumn::Remaining if left > 0 => bytes(left).into(),
            _ => SharedString::new(),
        })
        .collect();
    row.extras = ModelRc::new(VecModel::from(texts));
}

impl Presenter {
    /// Reads what the rows need before they are built.
    pub(super) fn prepare_torrent_rows(&self) {
        let settings = self.settings.borrow();
        let mut guard = self.state.borrow_mut();
        let s = &mut *guard;
        let extra = &mut s.extra;
        extra.columns = columns::chosen(&settings.list_columns).map(|c| c.0).collect();
        extra.sort_by_ratio = settings.sort_order == SortOrder::Ratio;
        extra.limits = settings.torrent_share_limits;
        if extra.yes.is_empty() {
            extra.yes = texts().get("column_yes", &[]);
        }
        extra.places = if extra.columns.contains(&ListColumn::QueuePos) {
            places(&s.items)
        } else {
            HashMap::new()
        };
        if extra.needs_sharing() {
            for d in s.items.iter().filter(|d| d.torrent.is_some()) {
                self.read_sharing(extra, d);
            }
        } else {
            extra.sharing.clear();
        }
    }

    fn read_sharing(&self, extra: &mut TorrentList, d: &Download) {
        let runs = d.status.is_running() || d.status.is_seeding();
        let known = extra.sharing.get(&d.id);
        if !runs && known.is_some_and(|(status, bytes, _)| (*status, *bytes) == (d.status, d.downloaded_bytes)) {
            return;
        }
        if let Some(now) = self.service.torrent_sharing(d.id) {
            extra.sharing.insert(d.id, (d.status, d.downloaded_bytes, now));
        }
    }

    /// The counters of torrents whose figures just changed.
    pub(super) fn renew_sharing(&self, ids: &[DownloadId]) {
        let mut guard = self.state.borrow_mut();
        let s = &mut *guard;
        if s.extra.needs_sharing() {
            for d in s.items.iter().filter(|d| ids.contains(&d.id)) {
                self.read_sharing(&mut s.extra, d);
            }
        }
    }

    /// Reads the tracker hosts of torrents that are new or whose trackers were edited.
    fn read_hosts(&self) {
        let missing: Vec<(DownloadId, u64)> = {
            let mut s = self.state.borrow_mut();
            if s.extra.reading {
                return;
            }
            let ids: HashSet<DownloadId> = s.items.iter().map(|d| d.id).collect();
            s.extra.hosts.retain(|id, _| ids.contains(id));
            s.extra.read_for.retain(|id, _| ids.contains(id));
            let missing: Vec<_> = s
                .items
                .iter()
                .filter_map(|d| Some((d.id, tracker_key(d)?)))
                .filter(|(id, key)| s.extra.read_for.get(id) != Some(key))
                .collect();
            s.extra.reading = !missing.is_empty();
            missing
        };
        if missing.is_empty() {
            return;
        }
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let read: Vec<_> = missing
                .into_iter()
                .map(|(id, key)| (id, key, service.torrent_hosts(id)))
                .collect();
            later(move |p| {
                {
                    let mut s = p.state.borrow_mut();
                    s.extra.reading = false;
                    for (id, key, hosts) in read {
                        s.extra.read_for.insert(id, key);
                        if let Some(hosts) = hosts {
                            s.extra.hosts.insert(id, hosts);
                        }
                    }
                }
                p.queue_refresh();
            });
        });
    }

    pub(super) fn paint_torrent_filters(&self) {
        self.read_hosts();
        let Some(w) = self.window() else { return };
        let (states, trackers, chosen) = {
            let s = self.state.borrow();
            let chosen = s.extra.filter.as_ref();
            let (states, trackers) = torrent_filters::counts(&s.items, &s.torrents, &s.extra.hosts, chosen);
            (states, trackers, chosen.map_or_default(TorrentFilter::key))
        };
        let shown = |list: Vec<(TorrentFilter, usize)>| {
            let rows: Vec<SideFilter> = list
                .into_iter()
                .map(|(filter, count)| {
                    let key = filter.key();
                    let text = match &filter {
                        TorrentFilter::Tracker(host) => host.clone(),
                        _ => texts().get(&format!("torrent_filter_{}", key.replace('-', "_")), &[]),
                    };
                    SideFilter {
                        key: key.into(),
                        text: text.into(),
                        count: i32::try_from(count).unwrap_or(i32::MAX),
                    }
                })
                .collect();
            rows
        };
        super::keep_rows(&w.get_torrent_filters(), shown(states), |m| w.set_torrent_filters(m));
        super::keep_rows(&w.get_tracker_filters(), shown(trackers), |m| w.set_tracker_filters(m));
        w.set_torrent_filter(chosen.into());
    }

    pub(super) fn torrent_filter_picked(&self, key: &str) {
        self.leave_sent();
        {
            let mut s = self.state.borrow_mut();
            let picked = TorrentFilter::from_key(key);
            s.extra.filter = picked.filter(|f| s.extra.filter.as_ref() != Some(f));
        }
        self.refresh();
    }

    /// Whether a live update moved a torrent into the chosen filter or out of it.
    pub(super) fn torrent_filter_moved(&self, ids: &[DownloadId]) -> bool {
        let s = self.state.borrow();
        s.extra.filter.is_some()
            && s.items
                .iter()
                .filter(|d| ids.contains(&d.id))
                .any(|d| s.extra.shows(d, &s.torrents) != s.shown.contains_key(&d.id))
    }

    pub(super) fn paint_engine_line(&self, w: &AppWindow) {
        let status = self
            .service
            .torrent_status()
            .filter(|s| s.running || s.start_error.is_some());
        let Some(status) = status else {
            self.state.borrow_mut().extra.running_since = None;
            w.set_engine_line(SharedString::new());
            w.set_external_ip(SharedString::new());
            w.set_external_ips(SharedString::new());
            return;
        };
        #[cfg(windows)]
        self.maybe_ask_firewall();
        let space = self.torrent_space().map(|b| format::bytes(b, self.decimal()));
        let running = *self
            .state
            .borrow_mut()
            .extra
            .running_since
            .get_or_insert_with(Instant::now);
        let unreached = !status.incoming_seen && running.elapsed() >= INCOMING_AFTER;
        let (line, warns) = engine_line(&texts(), &status, unreached, space.as_deref());
        w.set_engine_line(line.into());
        w.set_engine_warns(warns);
        let external: Vec<String> = self
            .service
            .torrent_external_ips()
            .iter()
            .map(ToString::to_string)
            .collect();
        let say = |key: &str, ips: &[String]| match ips {
            [] => SharedString::new(),
            ips => texts().get(key, &[&ips.join(", ")]).into(),
        };
        w.set_engine_tip(say("engine_external_ip", &external));
        w.set_external_ip(say("status_external_ip", &external[..external.len().min(1)]));
        w.set_external_ips(say("status_external_ip", &external));
    }

    /// The free space of the torrents folder, asked in the background every half minute.
    fn torrent_space(&self) -> Option<u64> {
        let mut s = self.state.borrow_mut();
        let (at, known) = s.extra.space.unzip();
        if at.is_none_or(|t: Instant| t.elapsed() >= SPACE_EVERY) {
            s.extra.space = Some((Instant::now(), known.flatten()));
            let service = self.service.clone();
            self.rt.spawn_blocking(move || {
                let free = service.torrent_free_space();
                later(move |p| p.state.borrow_mut().extra.space = Some((Instant::now(), free)));
            });
        }
        known.flatten()
    }
}

/// The engine's port, DHT and free space; `true` when it says something is wrong.
fn engine_line(t: &saganak_i18n::Texts, status: &EngineStatus, unreached: bool, space: Option<&str>) -> (String, bool) {
    let mut parts = Vec::new();
    let mut warns = false;
    match (&status.start_error, status.listen) {
        (Some(StartError::PortBusy(port)), _) => {
            warns = true;
            parts.push(t.get("engine_port_busy", &[port]));
        }
        (Some(e), _) => {
            warns = true;
            parts.push(t.get("engine_error", &[&format!("{e:?}")]));
        }
        (None, Some(addr)) => {
            parts.push(t.get("engine_port", &[&addr.port()]));
            if unreached {
                parts.push(t.get("engine_no_incoming", &[]));
            }
        }
        (None, None) => {}
    }
    if status.dht_nodes > 0 {
        parts.push(t.get("engine_dht", &[&status.dht_nodes]));
    }
    if let Some(space) = space {
        parts.push(t.get("engine_space", &[&space]));
    }
    (parts.join(" · "), warns)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_line_tells_what_matters() {
        let t = saganak_i18n::Texts::new("en");
        let mut status = EngineStatus {
            running: true,
            listen: Some("0.0.0.0:51413".parse().unwrap()),
            dht_nodes: 212,
            ..EngineStatus::default()
        };
        let (line, warns) = engine_line(&t, &status, false, Some("80.0 GB"));
        assert_eq!((line.as_str(), warns), ("Port 51413 · DHT 212 · 80.0 GB free", false));
        assert!(
            engine_line(&t, &status, true, None)
                .0
                .contains("no incoming connections")
        );
        status.start_error = Some(StartError::PortBusy(51413));
        let (line, warns) = engine_line(&t, &status, false, None);
        assert!(warns && line.starts_with("Port 51413 is in use"), "{line}");
    }

    #[test]
    fn waiting_downloads_are_counted_in_their_line() {
        let item = |id, queue: Option<&str>, pos| {
            let mut d = Download::new("https://x", "x", 0);
            d.id = DownloadId(id);
            d.status = Status::Queued;
            d.queue = queue.map(str::to_owned);
            d.queue_pos = pos;
            d
        };
        let items = [
            item(1, None, None),
            item(2, None, Some(0)),
            item(3, Some("Night"), None),
        ];
        let at = places(&items);
        assert_eq!((at[&DownloadId(2)], at[&DownloadId(1)], at[&DownloadId(3)]), (1, 2, 1));
    }
}
