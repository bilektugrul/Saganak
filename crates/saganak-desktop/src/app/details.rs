//! The details pane: fills it from the selected download and runs its actions and dialogs.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use saganak_domain::checksum::ChecksumType;
use saganak_domain::download::{Download, DownloadId, Status, StorageKind};
use saganak_domain::format;
use saganak_i18n::texts;
use saganak_service::{LiveStats, RefreshResult};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::table::RESORT_EVERY;
use super::{Presenter, id_of, keep_rows, later};
use crate::detail::{self, Part, PartSort, Parts, SourceLine};
use crate::list::{self, Formats};
use crate::order::Order;
use crate::platform::{open_file, show_in_folder};
use crate::{DetailState, PartRow, SegmentBar, SourceRow};

/// The tabs of a download that isn't a torrent, as `DetailState.tab` counts them.
const CONNECTIONS: i32 = 1;
const SOURCES: i32 = 2;
pub const LOG: i32 = 4;
const SEGMENTS: i32 = 5;

fn part_row(p: &Part) -> PartRow {
    PartRow {
        index: i32::try_from(p.index).unwrap_or(0),
        fraction: p.fraction,
        known: p.known,
        state: p.state,
        value: p.value.as_str().into(),
        worker: p.worker,
        bytes: p.bytes.as_str().into(),
        track: p.track,
        of_track: p.of_track,
        audio: p.audio,
        segment: p.segment,
        segments: p.segments,
        conns: p.conns,
        parts: p.parts,
        source: p.source.as_str().into(),
    }
}

fn source_row(s: &SourceLine) -> SourceRow {
    SourceRow {
        host: text(&s.host),
        speed: text(&s.speed),
        downloaded: text(&s.downloaded),
        connections: s.connections,
        limit: s.limit,
        unused: s.unused,
        error: text(&s.error),
    }
}

/// The only server of a download that has no other sources.
fn one_source(d: &Download, live: Option<&LiveStats>, speed: &str, f: &Formats<'_>) -> SourceRow {
    SourceRow {
        host: list::site_of(&d.url).into(),
        speed: text(speed),
        downloaded: format::bytes(live.map_or(d.downloaded_bytes, |l| l.downloaded), f.decimal).into(),
        connections: live.map_or(-1, |l| i32::try_from(l.connections).unwrap_or(i32::MAX)),
        ..SourceRow::default()
    }
}

fn text(s: &str) -> SharedString {
    s.into()
}

impl Presenter {
    pub(super) fn selected(&self) -> Option<DownloadId> {
        self.window()
            .map(|w| w.get_selected_id())
            .filter(|id| *id >= 0)
            .map(id_of)
    }

    /// Refills the pane for the selected download; called on selection, changes and live updates.
    pub(super) fn show_detail(&self) {
        let Some(window) = self.window() else { return };
        let state = window.global::<DetailState>();
        let id = self.selected().filter(|_| window.get_details_open());
        let download = id.and_then(|id| self.download(id).or_else(|| self.deleted_record(id)));
        let Some(download) = download else {
            state.set_found(false);
            clear_preview(&state);
            self.leave_detail_tab();
            if window.get_details_open() && id.is_none() {
                self.show_totals(&window);
            }
            return;
        };
        let id = download.id;
        let live = self.state.borrow().live.get(&id).cloned();
        let (decimal, bits, units) = self.formats();
        let formats = Formats {
            decimal,
            bits,
            units: format::DurationUnits {
                day: &units[0],
                hour: &units[1],
                minute: &units[2],
                second: &units[3],
            },
        };
        let live_order = if state.get_tab() == SOURCES {
            state.get_sources_sort() > 0
        } else {
            PartSort::of(state.get_parts_sort()).is_some_and(PartSort::is_live)
        };
        state.set_parts_hold(self.holds_rows(id, live_order));
        fill(&state, &download, live.as_ref(), &formats, &self.location_of(&download));
        let missing = download.status == Status::Completed && self.is_missing(id);
        state.set_file_missing(missing);
        show_preview(&state, &download, missing);
        self.show_hold(&state, &download);
        self.show_torrent_general(&window, &download, &formats);
        self.refresh_detail_logs(false);
        let watched = detail::is_stream(&download) && matches!(state.get_tab(), SOURCES | SEGMENTS);
        self.follow_stream(watched.then_some(id));
    }

    /// Whether the connections or sources keep their places: ones sorted by a live figure move only every so often.
    fn holds_rows(&self, id: DownloadId, live_order: bool) -> bool {
        let now = Instant::now();
        let holds = live_order
            && self
                .parts_sorted
                .get()
                .is_some_and(|(sorted, at)| sorted == id && now.duration_since(at) < RESORT_EVERY);
        if !holds {
            self.parts_sorted.set(Some((id, now)));
        }
        holds
    }

    /// A click on a title of the connections: the same one turns the order around.
    pub(super) fn sort_parts(&self, column: i32) {
        let (Some(by), Some(w)) = (PartSort::of(column), self.window()) else {
            return;
        };
        let state = w.global::<DetailState>();
        let same = state.get_parts_sort() == column;
        state.set_parts_descending(if same {
            !state.get_parts_descending()
        } else {
            by.is_live()
        });
        state.set_parts_sort(column);
        self.parts_sorted.set(None);
        self.show_detail();
    }

    /// A click on a title of the sources.
    pub(super) fn sort_sources(&self, column: i32) {
        let Some(w) = self.window() else { return };
        let state = w.global::<DetailState>();
        let order = sources_order(&state).clicked(column, column > 0);
        state.set_sources_sort(order.column);
        state.set_sources_descending(order.descending);
        self.parts_sorted.set(None);
        self.show_detail();
    }

    fn deleted_record(&self, id: DownloadId) -> Option<Download> {
        self.state.borrow().deleted.iter().find(|d| d.id == id).cloned()
    }

    /// Nothing the open tab showed is asked for any more.
    fn leave_detail_tab(&self) {
        self.follow_stream(None);
        #[cfg(feature = "torrent")]
        self.leave_torrent_tab();
    }

    /// Another download is chosen or the panel opened; a stream waiting for an answer shows its segments first.
    pub(super) fn selected_changed(&self) {
        let review = self
            .selected()
            .and_then(|id| self.download(id))
            .is_some_and(|d| d.status == Status::Review && detail::is_stream(&d));
        if let Some(w) = self.window().filter(|_| review) {
            w.global::<DetailState>().set_tab(SEGMENTS);
        }
        self.show_detail();
    }

    #[cfg_attr(not(feature = "torrent"), allow(clippy::unused_self))]
    fn show_torrent_general(&self, window: &crate::AppWindow, d: &Download, f: &Formats<'_>) {
        let t = window.global::<crate::TorrentDetailState>();
        let Some(spec) = d.torrent.as_ref() else {
            t.set_torrent(false);
            #[cfg(feature = "torrent")]
            self.leave_torrent_tab();
            return;
        };
        t.set_torrent(true);
        let hash = spec
            .hash
            .as_ref()
            .map_or_default(saganak_domain::torrent::InfoHash::key);
        t.set_hash(hash.into());
        t.set_files(spec.files.to_string().into());
        t.set_pieces(
            format!(
                "{} × {}",
                spec.pieces,
                format::bytes(u64::from(spec.piece_length), f.decimal)
            )
            .into(),
        );
        t.set_private(spec.private);
        t.set_magnet(
            spec.hash
                .as_ref()
                .map_or_default(|h| saganak_domain::torrent::magnet::bare(h, Some(&spec.name)))
                .into(),
        );
        #[cfg(feature = "torrent")]
        {
            let s = self.state.borrow();
            let live = s.torrents.get(&d.id);
            t.set_peers(
                live.map_or_default(|l| texts().get("torrent_peers_seeds", &[&l.peers, &l.seeds]))
                    .into(),
            );
            self.fill_torrent_card(window, d, live.map(AsRef::as_ref), f);
            drop(s);
            self.show_torrent_tab(d);
        }
    }

    pub(super) fn location_of(&self, d: &Download) -> String {
        let dir = match (d.storage.kind, &d.storage.dir_ref) {
            (StorageKind::Path, Some(dir)) => dir.clone(),
            _ => self.adding.default_dir().display().to_string(),
        };
        folder_in(dir, d.storage.sub_dir.as_deref())
    }

    pub(super) fn detail_action(self: &Rc<Self>, action: &str) {
        let Some(id) = self.selected() else { return };
        let Some(d) = self.download(id) else { return };
        let Some(w) = self.window() else { return };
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
            "restart" => self.ask_restart(vec![id]),
            "locate" => self.locate(id),
            "delete" => self.ask_delete(vec![id]),
            "copy" => crate::clipboard::set_text(&d.url),
            "verify" => crate::platform::open_url(&d.url),
            "stream" | "sources" => {
                let tab = if action == "stream" { SEGMENTS } else { SOURCES };
                w.global::<DetailState>().set_tab(tab);
                w.invoke_open_details(super::ui_id(id));
                self.show_detail();
            }
            "run-anyway" | "follow-rule" | "network-rules" => self.rule_action(&[id], action),
            "diagnose" => self.open_diagnose(d.url.clone(), d.options.clone(), false),
            "refresh" => {
                self.ask_about(vec![id]);
                self.state.borrow_mut().refresh_request = None;
                w.set_refresh_url(SharedString::new());
                w.set_refresh_message(SharedString::new());
                w.set_refresh_mismatch(false);
                w.set_refresh_confirming(false);
                w.set_refresh_busy(false);
                w.set_refreshing(true);
            }
            "mirrors" => {
                self.ask_about(vec![id]);
                w.set_mirrors_text(d.mirrors.join("\n").into());
                w.set_editing_mirrors(true);
            }
            "limits" => {
                self.ask_about(vec![id]);
                w.set_limits_value(
                    if d.speed_limit > 0 {
                        (d.speed_limit / 1024).to_string()
                    } else {
                        String::new()
                    }
                    .into(),
                );
                w.set_limits_connections(i32::from(d.connections));
                w.set_limiting(true);
            }
            "checksum" => {
                self.ask_about(vec![id]);
                let kind = d.checksum.as_ref().map_or(ChecksumType::Sha256, |c| c.kind);
                w.set_checksum_kinds(ModelRc::new(VecModel::from(
                    ChecksumType::ALL
                        .iter()
                        .map(|k| SharedString::from(k.as_str()))
                        .collect::<Vec<_>>(),
                )));
                w.set_checksum_kind(
                    i32::try_from(ChecksumType::ALL.iter().position(|k| *k == kind).unwrap_or(0)).unwrap_or(0),
                );
                w.set_checksum_expected(text(d.checksum.as_ref().map_or("", |c| c.expected.as_str())));
                w.set_checksum_actual(SharedString::new());
                w.set_checksum_verdict(-1);
                w.set_checksum_busy(false);
                w.set_checking(true);
            }
            _ => {}
        }
    }

    /// Gives the add window's link to the stopped download it belongs to, through the usual refresh dialog.
    pub(super) fn refresh_existing(self: &Rc<Self>) {
        let (Some((id, url, request)), Some(w)) = (self.adding.take_refresh(), self.window()) else {
            return;
        };
        w.set_selected_id(super::ui_id(id));
        self.ask_about(vec![id]);
        w.set_refresh_url(url.into());
        w.set_refresh_message(SharedString::new());
        w.set_refresh_mismatch(false);
        w.set_refreshing(true);
        self.state.borrow_mut().refresh_request = request;
        self.apply_refresh(false);
    }

    pub(super) fn apply_refresh(self: &Rc<Self>, force: bool) {
        let (Some((id, turn)), Some(w)) = (self.asked(), self.window()) else {
            return;
        };
        let url = w.get_refresh_url().trim().to_owned();
        w.set_refresh_busy(true);
        w.set_refresh_confirming(false);
        let service = self.service.clone();
        let decimal = self.formats().0;
        let request = self.state.borrow().refresh_request;
        self.rt.spawn(async move {
            let result = service.refresh_link(id, &url, force).await;
            if let (RefreshResult::Ok, Some(request)) = (&result, request) {
                service.finish_request(request);
            }
            later(move |p| {
                let Some(w) = p.window().filter(|_| p.still_asked(turn)) else {
                    return;
                };
                w.set_refresh_busy(false);
                match result {
                    RefreshResult::Ok => w.set_refreshing(false),
                    RefreshResult::SizeMismatch { expected, actual } => {
                        w.set_refresh_mismatch(true);
                        w.set_refresh_message(
                            texts()
                                .get(
                                    "refresh_size_mismatch",
                                    &[&format::bytes(expected, decimal), &format::bytes(actual, decimal)],
                                )
                                .into(),
                        );
                    }
                    RefreshResult::FileChanged => {
                        w.set_refresh_mismatch(true);
                        w.set_refresh_message(texts().get("refresh_file_changed", &[]).into());
                    }
                    RefreshResult::Error(message) => w.set_refresh_message(message.into()),
                }
            });
        });
    }

    pub(super) fn apply_mirrors(&self) {
        let (Some((id, _)), Some(w)) = (self.asked(), self.window()) else {
            return;
        };
        let Some(d) = self.download(id) else { return };
        let mirrors = d.parse_mirrors(&w.get_mirrors_text());
        w.set_editing_mirrors(false);
        let service = self.service.clone();
        self.rt.spawn(async move { service.set_mirrors(id, mirrors) });
    }

    pub(super) fn apply_limits(&self) {
        let (Some((id, _)), Some(w)) = (self.asked(), self.window()) else {
            return;
        };
        let kb: u64 = w.get_limits_value().trim().parse().unwrap_or(0);
        self.service.set_speed_limit(id, kb * 1024);
        self.service
            .set_connections(id, u16::try_from(w.get_limits_connections()).unwrap_or(8));
        w.set_limiting(false);
    }

    pub(super) fn checksum_edited(&self) {
        let Some(w) = self.window() else { return };
        if let Some(kind) = ChecksumType::guess(&w.get_checksum_expected()) {
            let i = ChecksumType::ALL.iter().position(|k| *k == kind).unwrap_or(0);
            w.set_checksum_kind(i32::try_from(i).unwrap_or(0));
        }
    }

    pub(super) fn calculate_checksum(&self) {
        let (Some((id, turn)), Some(w)) = (self.asked(), self.window()) else {
            return;
        };
        let kind = ChecksumType::ALL
            .get(usize::try_from(w.get_checksum_kind()).unwrap_or(0))
            .copied()
            .unwrap_or(ChecksumType::Sha256);
        let expected = w.get_checksum_expected().trim().to_owned();
        w.set_checksum_busy(true);
        let service = self.service.clone();
        self.rt.spawn(async move {
            let given = (!expected.is_empty()).then_some(expected.as_str());
            let actual = service.verify_checksum(id, kind, given).await;
            later(move |p| {
                let Some(w) = p.window().filter(|_| p.still_asked(turn)) else {
                    return;
                };
                w.set_checksum_busy(false);
                let actual = actual.unwrap_or_else(|| "—".to_owned());
                w.set_checksum_verdict(if expected.is_empty() {
                    -1
                } else {
                    i32::from(expected.eq_ignore_ascii_case(&actual))
                });
                w.set_checksum_actual(actual.into());
            });
        });
    }
}

/// The connections in the order picked with the table's titles: a stream's tracks first, waiting parts last.
fn fill_parts(s: &DetailState<'_>, p: &mut Parts) {
    let by = PartSort::of(s.get_parts_sort()).unwrap_or_default();
    let shown: Vec<(i32, i32)> = if s.get_parts_hold() {
        s.get_parts_rows().iter().map(|r| (r.track, r.index)).collect()
    } else {
        Vec::new()
    };
    for rows in [&mut p.working, &mut p.waiting] {
        detail::sort_parts(rows, by, s.get_parts_descending());
        if !shown.is_empty() {
            rows.sort_by_key(|r| {
                let row = (r.track, i32::try_from(r.index).unwrap_or(0));
                shown.iter().position(|x| *x == row).unwrap_or(usize::MAX)
            });
        }
    }
    let parts = p.tracks.iter().chain(&p.working).chain(&p.waiting);
    keep_rows(&s.get_parts_rows(), parts.map(part_row).collect(), |m| {
        s.set_parts_rows(m);
    });
}

fn sources_order(s: &DetailState<'_>) -> Order {
    Order {
        column: s.get_sources_sort(),
        descending: s.get_sources_descending(),
    }
}

/// The servers in the order picked with the table's titles.
fn fill_sources(s: &DetailState<'_>, mut sources: Vec<SourceLine>) {
    detail::sort_sources(&mut sources, sources_order(s));
    if s.get_parts_hold() {
        let shown: Vec<SharedString> = s.get_parts_sources().iter().map(|r| r.host).collect();
        sources.sort_by_key(|x| shown.iter().position(|h| *h == x.host).unwrap_or(usize::MAX));
    }
    keep_rows(&s.get_parts_sources(), sources.iter().map(source_row).collect(), |m| {
        s.set_parts_sources(m);
    });
}

/// Puts a download's details into the pane's properties.
pub fn fill(s: &DetailState<'_>, d: &Download, live: Option<&LiveStats>, f: &Formats<'_>, location: &str) {
    let mut x = detail::build(d, live, f, Instant::now());
    let retrying = d.status == Status::Connecting && d.failure.is_some();
    s.set_found(true);
    s.set_name(text(&d.file_name));
    s.set_category(list::category_index(d.category()));
    s.set_status(list::status_index(d.status));
    s.set_error_kind(if d.status == Status::Failed || !retrying {
        d.failure.as_ref().map_or(-1, |e| list::error_index(e.kind))
    } else {
        -1
    });
    s.set_completed(d.status == Status::Completed);
    s.set_can_pause(d.status.can_pause());
    s.set_is_stream(crate::detail::is_stream(d));
    s.set_review(d.status == Status::Review);
    s.set_retrying(retrying);

    s.set_percent(text(&x.percent));
    s.set_sizes(text(&x.sizes));
    let bars = x.segments.iter();
    let bars = bars.map(|&(start, end, open)| SegmentBar { start, end, open });
    keep_rows(&s.get_segments(), bars.collect(), |m| s.set_segments(m));
    s.set_running(x.running);
    s.set_speed(text(&x.speed));
    s.set_average_speed(text(&x.average));
    s.set_eta(text(&x.eta));
    s.set_recording(x.recording);
    s.set_connections(text(&x.connections));
    s.set_history_path(text(&detail::graph_path(&x.history)));
    s.set_history_width(i32::try_from(x.history.len()).unwrap_or(0));

    s.set_merging(x.merge.is_some());
    if let Some(m) = &x.merge {
        s.set_merge_stage(m.stage);
        s.set_merge_stages(ModelRc::new(VecModel::from(m.stages.clone())));
        s.set_merge_step(m.step);
        s.set_merge_fraction(m.fraction);
        s.set_merge_percent(text(&m.percent));
        s.set_merge_amount(text(&m.amount));
        s.set_merge_speed(text(&m.speed));
        s.set_merge_eta(text(&m.eta));
        s.set_merge_elapsed(text(&m.elapsed));
        s.set_merge_factor(text(&m.factor));
        s.set_merge_output(text(&m.output));
        s.set_merge_audio(m.audio_tracks);
        s.set_merge_subtitles(m.subtitles);
    }

    s.set_has_parts(x.parts.is_some());
    if let Some(p) = &mut x.parts {
        s.set_parts_connections_view(p.connections_view);
        if s.get_tab() == CONNECTIONS {
            fill_parts(s, p);
        }
        s.set_parts_waiting_total(i32::try_from(p.waiting_total).unwrap_or(0));
        s.set_parts_retry_in(text(&p.retry_in));
        s.set_parts_reply(text(&p.reply));
        s.set_parts_done(i32::try_from(p.done).unwrap_or(0));
        s.set_parts_done_bytes(text(&p.done_bytes));
        s.set_parts_receiving(i32::try_from(p.receiving).unwrap_or(0));
        s.set_parts_connections(i32::try_from(p.connections).unwrap_or(0));
    }
    if s.get_tab() == SOURCES {
        let several = x.parts.take().map_or_default(|p| p.sources);
        if several.is_empty() {
            let row = vec![one_source(d, live, &x.speed, f)];
            keep_rows(&s.get_parts_sources(), row, |m| s.set_parts_sources(m));
        } else {
            fill_sources(s, several);
        }
    }
    s.set_server_limit(x.server_limit);
    s.set_range_throttled(x.range_throttled);
    s.set_http_code(x.http_code);
    s.set_reply(text(&x.reply));

    s.set_url(text(&d.url));
    s.set_mirrors(d.mirrors.join("\n").into());
    s.set_final_url(text(d.final_url.as_deref().filter(|u| *u != d.url).unwrap_or_default()));
    s.set_size(text(&x.size));
    s.set_mime(text(d.mime_type.as_deref().unwrap_or_default()));
    s.set_resume(x.resume);
    s.set_single(x.single);
    s.set_connection_count(i32::from(d.connections));
    s.set_speed_limit(text(&x.speed_limit));
    s.set_location(text(location));
    s.set_etag(text(d.etag.as_deref().unwrap_or_default()));
    s.set_last_modified(text(d.last_modified.as_deref().unwrap_or_default()));
    s.set_created(text(&x.created));
    s.set_finished(text(&x.finished));
    s.set_deleted(d.deleted_at.map_or_default(detail::date).into());
    s.set_hash_name(text(&x.hash_name));
    s.set_hash(text(&x.hash));
    s.set_checksum_ok(x.checksum_ok);
}

/// Pictures larger than this aren't previewed.
const PREVIEW_LIMIT: u64 = 40 << 20;

/// Pictures with a side at least twice this long are shown smaller.
const PREVIEW_SIDE: u32 = 1600;

thread_local! {
    static PREVIEW: std::cell::RefCell<Option<(DownloadId, slint::Image)>> = const { std::cell::RefCell::new(None) };
}

/// Takes the picture away and frees it.
pub(super) fn clear_preview(state: &DetailState<'_>) {
    if PREVIEW.with_borrow_mut(Option::take).is_some() {
        state.set_preview(slint::Image::default());
    }
    state.set_has_preview(false);
}

/// A big picture made smaller by a whole number of times, each pixel the average of the ones it stands for.
fn shrunk(image: slint::Image) -> slint::Image {
    let size = image.size();
    let step = size.width.max(size.height) / PREVIEW_SIDE;
    let (width, height) = (size.width / step.max(1), size.height / step.max(1));
    if step < 2 || width == 0 || height == 0 {
        return image;
    }
    let Some(full) = image.to_rgba8() else { return image };
    let count = step * step;
    let (from, row, step) = (full.as_slice(), full.width() as usize, step as usize);
    let mut small = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(width, height);
    for (at, pixel) in small.make_mut_slice().iter_mut().enumerate() {
        let (left, top) = (at % width as usize * step, at / width as usize * step);
        let mut sum = [0_u32; 3];
        let mut alpha = 0_u32;
        for line in top..top + step {
            for p in &from[line * row + left..][..step] {
                let weight = u32::from(p.a);
                for (total, part) in sum.iter_mut().zip([p.r, p.g, p.b]) {
                    *total += u32::from(part) * weight;
                }
                alpha += weight;
            }
        }
        let [red, green, blue] = sum.map(|total| u8::try_from(total / alpha.max(1)).unwrap_or(u8::MAX));
        let alpha = u8::try_from(alpha / count).unwrap_or(u8::MAX);
        *pixel = slint::Rgba8Pixel::new(red, green, blue, alpha);
    }
    slint::Image::from_rgba8(small)
}

/// Shows a finished picture while the window can be seen; it is decoded once and kept while the same download stays
/// selected.
fn show_preview(state: &DetailState<'_>, d: &Download, missing: bool) {
    let path = d.file_ref.as_deref().map(std::path::Path::new).filter(|p| {
        !missing
            && super::desktop::visible()
            && d.status == Status::Completed
            && d.category() == saganak_domain::files::FileCategory::Image
            && p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"].contains(&e.to_ascii_lowercase().as_str())
            })
            && std::fs::metadata(p).is_ok_and(|m| m.len() <= PREVIEW_LIMIT)
    });
    let Some(path) = path else {
        return clear_preview(state);
    };
    let image = PREVIEW.with_borrow_mut(|cached| {
        if let Some((_, image)) = cached.as_ref().filter(|(id, _)| *id == d.id) {
            return Some(image.clone());
        }
        let image = slint::Image::load_from_path(path).ok()?;
        let vector = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let image = if vector { image } else { shrunk(image) };
        *cached = Some((d.id, image.clone()));
        Some(image)
    });
    match image {
        Some(image) => {
            state.set_preview(image);
            state.set_has_preview(true);
        }
        None => clear_preview(state),
    }
}

/// A folder's own folder; its name may have been kept with the separators of another system.
fn folder_in(dir: String, sub: Option<&str>) -> String {
    let Some(sub) = sub else { return dir };
    let mut folder = PathBuf::from(dir);
    folder.extend(sub.split(['/', '\\']).filter(|part| !part.is_empty()));
    folder.display().to_string()
}

#[cfg(test)]
mod tests {
    use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

    use super::{folder_in, shrunk};

    fn picture(width: u32, height: u32, colors: [Rgba8Pixel; 2]) -> Image {
        let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
        for (at, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
            *pixel = colors[at % 2];
        }
        Image::from_rgba8(pixels)
    }

    #[test]
    fn only_big_pictures_are_shown_smaller() {
        let color = Rgba8Pixel::new(200, 100, 50, 255);
        let small = shrunk(picture(6400, 3200, [color; 2]));
        assert_eq!((small.size().width, small.size().height), (1600, 800));
        let pixels = small.to_rgba8().unwrap();
        assert!(pixels.as_slice().iter().all(|p| *p == color));
        assert_eq!(shrunk(picture(1920, 1080, [color; 2])).size().width, 1920);
        assert_eq!(
            shrunk(picture(9600, 2, [color; 2])).size().width,
            9600,
            "nothing would be left of it"
        );
    }

    #[test]
    fn a_smaller_picture_mixes_the_pixels_but_not_the_color_of_clear_ones() {
        let (white, black) = (Rgba8Pixel::new(255, 255, 255, 255), Rgba8Pixel::new(0, 0, 0, 255));
        let mixed = shrunk(picture(3200, 4, [white, black])).to_rgba8().unwrap();
        assert!(
            mixed
                .as_slice()
                .iter()
                .all(|p| *p == Rgba8Pixel::new(127, 127, 127, 255))
        );
        let clear = Rgba8Pixel::new(0, 0, 0, 0);
        let edge = shrunk(picture(3200, 4, [white, clear])).to_rgba8().unwrap();
        assert!(
            edge.as_slice()
                .iter()
                .all(|p| *p == Rgba8Pixel::new(255, 255, 255, 127))
        );
    }

    #[test]
    fn a_folder_within_a_folder_uses_the_separators_of_this_system() {
        let expected = ["base", "a", "b"].join(std::path::MAIN_SEPARATOR_STR);
        for sub in ["a/b", "a\\b", "/a/b/"] {
            assert_eq!(folder_in("base".into(), Some(sub)), expected, "{sub}");
        }
        assert_eq!(folder_in("base".into(), None), "base");
    }
}
