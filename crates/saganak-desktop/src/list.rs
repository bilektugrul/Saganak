//! What the download list shows: filtering, sorting and one row's figures. Kept free of the interface so it can be
//! tested on its own.

use std::collections::BTreeSet;

use saganak_domain::download::{Download, DownloadId, ErrorKind, ResumeSupport, Status};
use saganak_domain::files::FileCategory;
use saganak_domain::format::{self, DurationUnits};
use saganak_domain::segments::{self, SegmentState};
use saganak_domain::settings::SortOrder;
use saganak_service::LiveStats;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusFilter {
    #[default]
    All,
    Active,
    Completed,
    Paused,
    Failed,
    /// The records kept after deleting; the list then shows those instead of the live downloads.
    Deleted,
}

impl StatusFilter {
    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Active,
            2 => Self::Completed,
            3 => Self::Paused,
            4 => Self::Failed,
            5 => Self::Deleted,
            _ => Self::All,
        }
    }

    fn matches(self, status: Status) -> bool {
        match self {
            Self::All | Self::Deleted => true,
            Self::Active => status.is_running() || status.is_pending(),
            Self::Completed => status == Status::Completed,
            Self::Paused => status == Status::Paused,
            Self::Failed => status == Status::Failed,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListFilter {
    pub query: String,
    pub category: Option<FileCategory>,
    pub status: StatusFilter,
}

pub const CATEGORIES: [FileCategory; 7] = [
    FileCategory::Video,
    FileCategory::Music,
    FileCategory::Document,
    FileCategory::Archive,
    FileCategory::App,
    FileCategory::Image,
    FileCategory::Other,
];

pub fn category_index(c: FileCategory) -> i32 {
    CATEGORIES
        .iter()
        .position(|x| *x == c)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(6)
}

pub fn category_at(i: i32) -> Option<FileCategory> {
    usize::try_from(i).ok().and_then(|i| CATEGORIES.get(i).copied())
}

pub const SORTS: [SortOrder; 5] = [
    SortOrder::DateDesc,
    SortOrder::DateAsc,
    SortOrder::Name,
    SortOrder::Size,
    SortOrder::Progress,
];

pub fn sort_index(s: SortOrder) -> i32 {
    SORTS
        .iter()
        .position(|x| *x == s)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(0)
}

pub fn sort_at(i: i32) -> SortOrder {
    usize::try_from(i)
        .ok()
        .and_then(|i| SORTS.get(i).copied())
        .unwrap_or(SortOrder::DateDesc)
}

/// Whether the Deleted filter is offered: while deleted downloads are kept, while any are left, or while chosen.
pub fn shows_deleted(keep: bool, count: usize, filter: StatusFilter) -> bool {
    keep || count > 0 || filter == StatusFilter::Deleted
}

/// The categories that appear in the list, plus the chosen one, in the fixed order.
pub fn categories_present(items: &[Download], chosen: Option<FileCategory>) -> Vec<FileCategory> {
    let present: BTreeSet<i32> = items.iter().map(|d| category_index(d.category())).collect();
    CATEGORIES
        .iter()
        .copied()
        .filter(|c| present.contains(&category_index(*c)) || Some(*c) == chosen)
        .collect()
}

/// The downloads to show, filtered and in the chosen order.
pub fn visible(items: &[Download], filter: &ListFilter, sort: SortOrder) -> Vec<Download> {
    let query = filter.query.trim().to_lowercase();
    let mut shown: Vec<Download> = items
        .iter()
        .filter(|d| filter.category.is_none_or(|c| d.category() == c))
        .filter(|d| filter.status.matches(d.status))
        .filter(|d| {
            query.is_empty() || d.file_name.to_lowercase().contains(&query) || d.url.to_lowercase().contains(&query)
        })
        .cloned()
        .collect();
    let when = |d: &Download| d.deleted_at.unwrap_or(d.created_at);
    match sort {
        SortOrder::DateDesc => shown.sort_by_key(|d| std::cmp::Reverse((when(d), d.id))),
        SortOrder::DateAsc => shown.sort_by_key(|d| (when(d), d.id)),
        SortOrder::Name => shown.sort_by_cached_key(|d| d.file_name.to_lowercase()),
        SortOrder::Size => shown.sort_by_key(|d| std::cmp::Reverse(d.total_bytes.unwrap_or(0))),
        SortOrder::Progress => shown.sort_by(|a, b| b.fraction_done().total_cmp(&a.fraction_done())),
    }
    shown
}

pub const fn status_index(s: Status) -> i32 {
    match s {
        Status::Queued => 0,
        Status::Scheduled => 1,
        Status::Connecting => 2,
        Status::Downloading => 3,
        Status::WaitingNetwork => 4,
        Status::Verifying => 5,
        Status::Merging => 6,
        Status::Paused => 7,
        Status::Completed => 8,
        Status::Failed => 9,
        Status::Review => 10,
    }
}

pub const fn error_index(kind: ErrorKind) -> i32 {
    match kind {
        ErrorKind::Network => 0,
        ErrorKind::LinkExpired => 1,
        ErrorKind::Http => 2,
        ErrorKind::Challenge => 3,
        ErrorKind::FileChanged => 4,
        ErrorKind::ResumeUnsupported => 5,
        ErrorKind::Storage => 6,
        ErrorKind::ChecksumMismatch => 7,
        ErrorKind::SystemTimeout => 8,
        ErrorKind::BackgroundRestricted => 9,
        ErrorKind::Unknown => 10,
    }
}

/// How numbers are written in the interface language.
pub struct Formats<'a> {
    pub decimal: char,
    pub bits: bool,
    pub units: DurationUnits<'a>,
}

/// One row of the list, before it becomes an interface value.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: DownloadId,
    pub name: String,
    pub status: i32,
    pub error_kind: i32,
    pub sizes: String,
    pub speed: String,
    pub eta: String,
    pub connections: i32,
    pub category: i32,
    pub progress: f32,
    pub indeterminate: bool,
    /// Each connection's part as fractions of the file: start, reached, still open.
    pub segments: Vec<(f32, f32, bool)>,
    pub single: bool,
    pub no_resume: bool,
    pub checksum_bad: bool,
    pub recording: bool,
    pub added: String,
    pub site: String,
    /// When it was deleted, for a record in Deleted; empty otherwise.
    pub deleted: String,
    pub file_kept: bool,
    pub has_page: bool,
}

fn added_date(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| String::new(),
        |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d.%m.%Y")
                .to_string()
        },
    )
}

fn site_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

/// A recorded length as a clock: 4:05, 1:02:03.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn fraction(v: u64, total: u64) -> f32 {
    (v as f64 / total as f64).clamp(0.0, 1.0) as f32
}

pub fn row(d: &Download, live: Option<&LiveStats>, f: &Formats<'_>) -> Row {
    let downloaded = live.map_or(d.downloaded_bytes, |l| l.downloaded);
    let total = live
        .and_then(|l| l.total)
        .filter(|t| *t > 0)
        .or(d.total_bytes)
        .unwrap_or(0);
    let sizes = if d.deleted_at.is_some() {
        d.total_bytes.map_or_else(String::new, |t| format::bytes(t, f.decimal))
    } else if d.status == Status::Completed {
        format::bytes(d.total_bytes.unwrap_or(downloaded), f.decimal)
    } else if total > 0 {
        format!(
            "{} / {}",
            format::bytes(downloaded, f.decimal),
            format::bytes(total, f.decimal)
        )
    } else {
        format::bytes(downloaded, f.decimal)
    };
    let states: Vec<SegmentState> = live.map_or_else(
        || d.progress_state.as_deref().map_or_else(Vec::new, segments::decode_all),
        |l| l.segments.clone(),
    );
    let finished = d.status == Status::Completed;
    let single =
        d.probed && !finished && (d.resume_support != ResumeSupport::Supported || d.total_bytes.unwrap_or(0) == 0);
    Row {
        id: d.id,
        name: if d.file_name.trim().is_empty() {
            d.url.clone()
        } else {
            d.file_name.clone()
        },
        status: status_index(d.status),
        error_kind: d.failure.as_ref().map_or(-1, |e| error_index(e.kind)),
        sizes,
        speed: live
            .filter(|_| d.status == Status::Downloading)
            .map_or_else(String::new, |l| format::speed(l.speed, f.bits, f.decimal)),
        eta: live.and_then(|l| l.recording_ms).map_or_else(
            || {
                live.and_then(|l| l.eta)
                    .map_or_else(String::new, |s| format::duration(s, f.units))
            },
            clock,
        ),
        connections: live.map_or(0, |l| i32::try_from(l.connections).unwrap_or(i32::MAX)),
        category: category_index(d.category()),
        progress: if total > 0 { fraction(downloaded, total) } else { 0.0 },
        indeterminate: total == 0 && d.status.is_running(),
        segments: if total > 0 && states.len() > 1 {
            states
                .iter()
                .map(|s| {
                    (
                        fraction(s.start, total),
                        fraction(s.position.min(total), total),
                        !s.is_done() && s.end.is_some(),
                    )
                })
                .collect()
        } else {
            Vec::new()
        },
        single,
        no_resume: d.resume_support == ResumeSupport::NotSupported && !finished,
        checksum_bad: d
            .failure
            .as_ref()
            .is_some_and(|e| e.kind == ErrorKind::ChecksumMismatch),
        recording: live.is_some_and(|l| l.recording_ms.is_some()) && d.status.is_running(),
        added: added_date(d.created_at),
        site: site_of(&d.url),
        deleted: d.deleted_at.map_or_else(String::new, added_date),
        file_kept: d.deleted_at.is_some() && d.file_ref.is_some(),
        has_page: d.options.referer.is_some(),
    }
}

/// Downloads that can't resume and would lose what they have downloaded if paused now.
pub fn loses_progress_on_pause(d: &Download, live: Option<&LiveStats>) -> bool {
    d.status.is_running()
        && d.resume_support == ResumeSupport::NotSupported
        && live.map_or(d.downloaded_bytes, |l| l.downloaded) > 0
}

/// Drops the chosen downloads a filter, a search or another program has taken off the list, so actions only reach
/// what is shown; says whether any went.
pub fn keep_shown(selection: &mut BTreeSet<DownloadId>, shown: &std::collections::HashMap<DownloadId, usize>) -> bool {
    let before = selection.len();
    selection.retain(|id| shown.contains_key(id));
    selection.len() != before
}

/// How a click changes the selection: Ctrl adds or removes one download, Shift chooses everything between the
/// anchor and the clicked one (keeping the rest with Ctrl too). Returns the new anchor.
pub fn pick(
    selection: &mut BTreeSet<DownloadId>,
    anchor: Option<DownloadId>,
    order: &[DownloadId],
    id: DownloadId,
    ctrl: bool,
    shift: bool,
) -> DownloadId {
    let at = |x: DownloadId| order.iter().position(|&o| o == x);
    if shift && let (Some(from), Some(to)) = (anchor.and_then(at), at(id)) {
        if !ctrl {
            selection.clear();
        }
        let (lo, hi) = (from.min(to), from.max(to));
        selection.extend(&order[lo..=hi]);
        return anchor.unwrap_or(id);
    }
    if shift && !ctrl {
        selection.clear();
    }
    if !selection.remove(&id) || shift {
        selection.insert(id);
    }
    id
}

#[cfg(test)]
mod tests {
    use super::pick;
    use saganak_domain::download::DownloadId;
    use std::collections::BTreeSet;

    fn ids(set: &BTreeSet<DownloadId>) -> Vec<i64> {
        set.iter().map(|d| d.0).collect()
    }

    #[test]
    fn ctrl_toggles_and_shift_takes_the_range_from_the_anchor() {
        let order: Vec<DownloadId> = [5, 1, 4, 2, 3].map(DownloadId).into();
        let mut sel = BTreeSet::new();
        let anchor = pick(&mut sel, None, &order, DownloadId(1), true, false);
        assert_eq!(ids(&sel), [1]);
        let anchor = pick(&mut sel, Some(anchor), &order, DownloadId(2), false, true);
        assert_eq!(ids(&sel), [1, 2, 4], "1, 4 and 2 sit between the anchor and the click");
        assert_eq!(anchor, DownloadId(1));
        let anchor = pick(&mut sel, Some(anchor), &order, DownloadId(5), false, true);
        assert_eq!(
            ids(&sel),
            [1, 5],
            "a new Shift range replaces the old one and can go upwards"
        );
        let anchor = pick(&mut sel, Some(anchor), &order, DownloadId(3), true, false);
        assert_eq!((ids(&sel), anchor), (vec![1, 3, 5], DownloadId(3)));
        pick(&mut sel, Some(anchor), &order, DownloadId(4), true, true);
        assert_eq!(
            ids(&sel),
            [1, 2, 3, 4, 5],
            "Ctrl+Shift adds the range to what is chosen"
        );
        pick(&mut sel, Some(DownloadId(4)), &order, DownloadId(4), true, false);
        assert_eq!(ids(&sel), [1, 2, 3, 5]);
    }

    #[test]
    fn shift_without_a_shown_anchor_chooses_only_the_clicked_download() {
        let order: Vec<DownloadId> = [1, 2, 3].map(DownloadId).into();
        let mut sel: BTreeSet<DownloadId> = [DownloadId(2)].into();
        let anchor = pick(&mut sel, Some(DownloadId(9)), &order, DownloadId(3), false, true);
        assert_eq!((ids(&sel), anchor), (vec![3], DownloadId(3)));
    }

    #[test]
    fn the_selection_keeps_only_shown_downloads() {
        use saganak_domain::download::DownloadId;
        let mut selection: std::collections::BTreeSet<DownloadId> = [1, 2, 3].map(DownloadId).into();
        let shown: std::collections::HashMap<DownloadId, usize> = [(DownloadId(2), 0)].into();
        assert!(super::keep_shown(&mut selection, &shown));
        assert_eq!(selection.into_iter().collect::<Vec<_>>(), vec![DownloadId(2)]);
    }

    use super::*;

    fn item(id: i64, name: &str, status: Status, created: i64, total: u64) -> Download {
        let mut d = Download::new(format!("https://example.com/{name}"), name, created);
        d.id = DownloadId(id);
        d.status = status;
        d.total_bytes = Some(total);
        d
    }

    fn units() -> Formats<'static> {
        Formats {
            decimal: '.',
            bits: false,
            units: DurationUnits {
                day: "d",
                hour: "h",
                minute: "m",
                second: "s",
            },
        }
    }

    #[test]
    fn filters_and_sorts() {
        let items = vec![
            item(1, "film.mp4", Status::Completed, 10, 300),
            item(2, "Song.mp3", Status::Downloading, 20, 100),
            item(3, "notes.pdf", Status::Paused, 30, 200),
            item(4, "broken.zip", Status::Failed, 40, 400),
        ];
        let ids = |v: Vec<Download>| v.iter().map(|d| d.id.0).collect::<Vec<_>>();
        assert_eq!(
            ids(visible(&items, &ListFilter::default(), SortOrder::DateDesc)),
            [4, 3, 2, 1]
        );
        assert_eq!(
            ids(visible(&items, &ListFilter::default(), SortOrder::Name)),
            [4, 1, 3, 2]
        );
        assert_eq!(
            ids(visible(&items, &ListFilter::default(), SortOrder::Size)),
            [4, 1, 3, 2]
        );
        let active = ListFilter {
            status: StatusFilter::Active,
            ..ListFilter::default()
        };
        assert_eq!(ids(visible(&items, &active, SortOrder::DateAsc)), [2]);
        let video = ListFilter {
            category: Some(FileCategory::Video),
            ..ListFilter::default()
        };
        assert_eq!(ids(visible(&items, &video, SortOrder::DateAsc)), [1]);
        let search = ListFilter {
            query: " SONG ".into(),
            ..ListFilter::default()
        };
        assert_eq!(ids(visible(&items, &search, SortOrder::DateAsc)), [2]);
        let present = categories_present(&items, None);
        assert_eq!(
            present,
            [
                FileCategory::Video,
                FileCategory::Music,
                FileCategory::Document,
                FileCategory::Archive
            ]
        );
    }

    #[test]
    fn deleted_records_sort_by_when_they_were_deleted() {
        let mut first = item(1, "a.zip", Status::Completed, 10, 100);
        first.deleted_at = Some(50);
        first.file_ref = Some("a.zip".into());
        let mut second = item(2, "b.zip", Status::Paused, 20, 100);
        second.deleted_at = Some(40);
        let deleted = ListFilter {
            status: StatusFilter::Deleted,
            ..ListFilter::default()
        };
        let shown = visible(&[first.clone(), second.clone()], &deleted, SortOrder::DateDesc);
        assert_eq!(shown.iter().map(|d| d.id.0).collect::<Vec<_>>(), [1, 2]);
        let gone = row(&first, None, &units());
        assert!(gone.deleted.len() == 10 && gone.file_kept);
        let live = row(&item(3, "c.zip", Status::Completed, 0, 1), None, &units());
        assert_eq!((live.deleted.as_str(), live.file_kept), ("", false));
        assert!(shows_deleted(false, 0, StatusFilter::Deleted) && shows_deleted(true, 0, StatusFilter::All));
        assert!(!shows_deleted(false, 0, StatusFilter::All));
    }

    #[test]
    fn a_row_shows_live_figures_and_parts() {
        let mut d = item(7, "big.iso", Status::Downloading, 0, 1000);
        d.probed = true;
        d.resume_support = ResumeSupport::Supported;
        let live = LiveStats {
            downloaded: 500,
            total: Some(1000),
            speed: 2048,
            eta: Some(65),
            connections: 2,
            segments: vec![
                SegmentState {
                    start: 0,
                    end: Some(499),
                    position: 300,
                },
                SegmentState {
                    start: 500,
                    end: Some(999),
                    position: 700,
                },
            ],
            ..LiveStats::default()
        };
        let r = row(&d, Some(&live), &units());
        assert_eq!(r.sizes, "500 B / 1000 B");
        assert_eq!(r.speed, "2.00 KB/s");
        assert_eq!(r.eta, "1 m 5 s");
        assert_eq!(r.connections, 2);
        assert!((r.progress - 0.5).abs() < 1e-6);
        assert_eq!(r.segments.len(), 2);
        assert!(r.segments[0].2 && (r.segments[1].0 - 0.5).abs() < 1e-6);
        assert!(!r.single);

        let mut paused = item(8, "x.bin", Status::Paused, 0, 0);
        paused.probed = true;
        paused.resume_support = ResumeSupport::NotSupported;
        paused.total_bytes = None;
        let r = row(&paused, None, &units());
        assert!(r.single && r.no_resume && !r.indeterminate);
        assert_eq!(r.error_kind, -1);
    }
}
