//! What the download list shows: filtering, sorting and one row's figures. Kept free of the interface so it can be
//! tested on its own.

#[cfg(feature = "torrent")]
pub mod columns;
pub mod sends;
pub mod table;
#[cfg(feature = "torrent")]
pub mod torrent_filters;

use std::collections::{BTreeMap, BTreeSet};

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

    fn shows(self, d: &Download) -> bool {
        self.matches(d.status) && (matches!(self, Self::All | Self::Deleted) || !sends::is_stopped(d))
    }

    fn matches(self, status: Status) -> bool {
        match self {
            Self::All | Self::Deleted => true,
            Self::Active => status.is_running() || status.is_pending() || status.is_seeding(),
            Self::Completed => matches!(status, Status::Completed | Status::Seeding),
            Self::Paused => status == Status::Paused,
            Self::Failed => matches!(status, Status::Failed | Status::Review),
        }
    }
}

/// What goes between this device and another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Between {
    Sent,
    Received,
}

impl Between {
    /// The filter at an index of the sidebar's group; anything else is none.
    pub const fn from_index(i: i32) -> Option<Self> {
        match i {
            0 => Some(Self::Sent),
            1 => Some(Self::Received),
            _ => None,
        }
    }

    /// Which of the two an entry of the list is, if any.
    pub fn of(d: &Download) -> Option<Self> {
        if sends::sent_id(d.id).is_some() {
            Some(Self::Sent)
        } else {
            d.from_device().then_some(Self::Received)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListFilter {
    pub query: String,
    pub category: Option<FileCategory>,
    pub status: StatusFilter,
    /// Only one queue's downloads.
    pub queue: Option<Queue>,
    pub between: Option<Between>,
}

impl ListFilter {
    /// What is sent has no category and waits in no queue.
    fn shows(&self, d: &Download) -> bool {
        let sent = sends::sent_id(d.id).is_some();
        self.status.shows(d)
            && self.between.is_none_or(|b| Between::of(d) == Some(b))
            && self.category.is_none_or(|c| !sent && d.category() == c)
            && self
                .queue
                .as_ref()
                .is_none_or(|q| !sent && d.queue.as_deref() == q.name())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Queue {
    Main,
    Named(String),
}

impl Queue {
    /// The name downloads store, `None` for the main queue.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Main => None,
            Self::Named(n) => Some(n),
        }
    }
}

/// The queue at a filter index: 0 the main queue, then the named queues in order; anything else is none.
pub fn queue_at(index: i32, names: &[String]) -> Option<Queue> {
    match index {
        ..0 => None,
        0 => Some(Queue::Main),
        i => names.get(usize::try_from(i - 1).ok()?).map(|n| Queue::Named(n.clone())),
    }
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

/// The orders as the interface numbers them.
pub const SORTS: [SortOrder; 14] = [
    SortOrder::DateDesc,
    SortOrder::DateAsc,
    SortOrder::Name,
    SortOrder::Size,
    SortOrder::Progress,
    SortOrder::Status,
    SortOrder::Speed,
    SortOrder::TimeLeft,
    SortOrder::Site,
    SortOrder::Upload,
    SortOrder::Ratio,
    SortOrder::Seeds,
    SortOrder::Peers,
    SortOrder::Completed,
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

/// How many downloads each filter of the sidebar shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// By [`StatusFilter`], without the deleted ones.
    pub status: [usize; 5],
    /// By [`category_index`].
    pub categories: [usize; CATEGORIES.len()],
    /// By the queue's name; the main one has none.
    pub queues: BTreeMap<Option<String>, usize>,
    /// Finished torrents being shared; Active counts them too.
    pub sharing: usize,
    pub sent: usize,
    /// The ones of them that aren't over; Active counts them too.
    pub sending: usize,
    pub received: usize,
}

/// Counts the downloads for the sidebar, leaving out those whose delete can still be undone.
pub fn counts<'a>(items: impl IntoIterator<Item = &'a Download>, hidden: &BTreeSet<DownloadId>) -> Counts {
    let mut c = Counts::default();
    for d in items.into_iter().filter(|d| !hidden.contains(&d.id)) {
        for (i, n) in c.status.iter_mut().enumerate() {
            *n += usize::from(i32::try_from(i).is_ok_and(|i| StatusFilter::from_index(i).shows(d)));
        }
        match Between::of(d) {
            Some(Between::Sent) => {
                c.sent += 1;
                c.sending += usize::from(StatusFilter::Active.shows(d));
                continue;
            }
            Some(Between::Received) => c.received += 1,
            None => {}
        }
        let category = CATEGORIES.iter().position(|x| *x == d.category());
        if let Some(n) = category.and_then(|i| c.categories.get_mut(i)) {
            *n += 1;
        }
        if let Some(n) = c.queues.get_mut(&d.queue) {
            *n += 1;
        } else {
            c.queues.insert(d.queue.clone(), 1);
        }
        c.sharing += usize::from(d.status.is_seeding());
    }
    c
}

/// The categories that appear in the list, plus the chosen one, in the fixed order.
pub fn categories_present(counts: &Counts, chosen: Option<FileCategory>) -> Vec<FileCategory> {
    CATEGORIES
        .iter()
        .zip(counts.categories)
        .filter(|(c, n)| *n > 0 || Some(**c) == chosen)
        .map(|(c, _)| *c)
        .collect()
}

/// The order after a click on a column's title: the same column turns its order around, Added flips between newest and
/// oldest first, another column starts in its usual direction.
pub fn header_sort(now: SortOrder, reversed: bool, column: SortOrder) -> (SortOrder, bool) {
    match column {
        SortOrder::DateDesc if now == SortOrder::DateDesc => (SortOrder::DateAsc, false),
        SortOrder::DateDesc => (SortOrder::DateDesc, false),
        order => (order, now == order && !reversed),
    }
}

/// Whether the largest comes first: that is the usual direction of sizes and speeds, not of names.
fn descending(order: SortOrder, reversed: bool) -> bool {
    match order {
        SortOrder::DateDesc => true,
        SortOrder::DateAsc => false,
        SortOrder::Name | SortOrder::Status | SortOrder::TimeLeft | SortOrder::Site => reversed,
        _ => !reversed,
    }
}

/// How a column's title shows the order: 0 when the list isn't sorted by it, 1 for smallest first, 2 for largest first.
pub fn sorted_by(column: Option<SortOrder>, now: SortOrder, reversed: bool) -> i32 {
    let same = column.is_some_and(|c| c == now || (c == SortOrder::DateDesc && now == SortOrder::DateAsc));
    match (same, descending(now, reversed)) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    }
}

/// Whether only how far it has come differs, as in the records saved every few seconds while it runs.
pub fn only_progress(old: &Download, new: &Download) -> bool {
    let mut same = old.clone();
    same.downloaded_bytes = new.downloaded_bytes;
    same.progress_state.clone_from(&new.progress_state);
    same.active_ms = new.active_ms;
    same == *new
}

/// How many rows stay as they are at the start and at the end.
pub fn kept_ends(old: &[DownloadId], new: &[DownloadId]) -> (usize, usize) {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (start, end)
}

/// Whether the order changes while downloads run.
pub const fn is_live(order: SortOrder) -> bool {
    matches!(
        order,
        SortOrder::Speed
            | SortOrder::Progress
            | SortOrder::TimeLeft
            | SortOrder::Upload
            | SortOrder::Ratio
            | SortOrder::Seeds
            | SortOrder::Peers
    )
}

/// What a download is sorted by when it isn't stored with it; nothing where there is no such figure.
#[derive(Clone, Copy, Debug, Default)]
pub struct Figures {
    pub speed: Option<u64>,
    pub up: Option<u64>,
    pub eta: Option<u64>,
    pub ratio: Option<u64>,
    pub seeds: Option<u64>,
    pub peers: Option<u64>,
}

const fn status_rank(s: Status) -> u8 {
    match s {
        Status::Failed | Status::Review => 0,
        Status::Queued | Status::Scheduled => 2,
        Status::Paused => 3,
        Status::Seeding => 4,
        Status::Completed => 5,
        _ => 1,
    }
}

fn added(d: &Download) -> (i64, DownloadId) {
    (d.deleted_at.unwrap_or(d.created_at), d.id)
}

/// Sorts by a figure. A download without one comes last in both directions, equal ones the newest first.
fn sort_by<K: Ord>(shown: &mut Vec<&Download>, descending: bool, key: impl Fn(&Download) -> Option<K>) {
    let mut keyed: Vec<(Option<K>, &Download)> = shown.iter().map(|d| (key(d), *d)).collect();
    keyed.sort_by(|(a, x), (b, y)| {
        match (a, b) {
            (Some(a), Some(b)) if descending => b.cmp(a),
            (Some(a), Some(b)) => a.cmp(b),
            (a, b) => a.is_none().cmp(&b.is_none()),
        }
        .then_with(|| added(y).cmp(&added(x)))
    });
    *shown = keyed.into_iter().map(|(_, d)| d).collect();
}

fn in_order(shown: &mut Vec<&Download>, order: SortOrder, reversed: bool, figures: &dyn Fn(DownloadId) -> Figures) {
    let down = descending(order, reversed);
    match order {
        SortOrder::DateDesc => shown.sort_by_key(|d| std::cmp::Reverse(added(d))),
        SortOrder::DateAsc => shown.sort_by_key(|d| added(d)),
        SortOrder::Name => sort_by(shown, down, |d| Some(d.file_name.to_lowercase())),
        SortOrder::Size => sort_by(shown, down, |d| d.total_bytes),
        SortOrder::Progress => sort_by(shown, down, |d| {
            let total = d.total_bytes.filter(|t| *t > 0)?;
            Some(u128::from(d.downloaded_bytes.min(total)) * 1_000_000 / u128::from(total))
        }),
        SortOrder::Status => sort_by(shown, down, |d| Some(status_rank(d.status))),
        SortOrder::Site => sort_by(shown, down, |d| Some(site_of(&d.url)).filter(|s| !s.is_empty())),
        SortOrder::Completed => sort_by(shown, down, |d| d.finished_at),
        SortOrder::Speed => sort_by(shown, down, |d| figures(d.id).speed),
        SortOrder::TimeLeft => sort_by(shown, down, |d| figures(d.id).eta),
        SortOrder::Upload => sort_by(shown, down, |d| figures(d.id).up),
        SortOrder::Ratio => sort_by(shown, down, |d| figures(d.id).ratio),
        SortOrder::Seeds => sort_by(shown, down, |d| figures(d.id).seeds),
        SortOrder::Peers => sort_by(shown, down, |d| figures(d.id).peers),
    }
}

/// The downloads to show, filtered and in the chosen order.
pub fn visible<'a>(
    items: impl IntoIterator<Item = &'a Download>,
    filter: &ListFilter,
    sort: SortOrder,
    reversed: bool,
    figures: &dyn Fn(DownloadId) -> Figures,
) -> Vec<&'a Download> {
    let query = filter.query.trim().to_lowercase();
    let mut shown: Vec<&Download> = items
        .into_iter()
        .filter(|d| filter.shows(d))
        .filter(|d| {
            query.is_empty() || d.file_name.to_lowercase().contains(&query) || d.url.to_lowercase().contains(&query)
        })
        .collect();
    in_order(&mut shown, sort, reversed, figures);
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
        Status::Metadata => 11,
        Status::Checking => 12,
        Status::Seeding => 13,
        Status::Moving => 14,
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
        ErrorKind::MissingFiles => 11,
        ErrorKind::Torrent => 12,
        ErrorKind::Quota => 13,
        ErrorKind::OfferEnded => 14,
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
    /// The whole size alone, or what has come while it isn't known.
    pub total: String,
    pub speed: String,
    pub eta: String,
    /// The same for the narrow column; empty while recording.
    pub left: String,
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

pub(crate) fn added_date(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| String::new(),
        |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d.%m.%Y")
                .to_string()
        },
    )
}

pub fn site_of(url: &str) -> String {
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

fn sizes(d: &Download, merge: Option<&crate::detail::Merge>, downloaded: u64, total: u64, f: &Formats<'_>) -> String {
    if let Some(m) = merge {
        if m.amount.is_empty() {
            m.percent.clone()
        } else {
            format!("{} · {}", m.percent, m.amount)
        }
    } else if d.deleted_at.is_some() {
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
    }
}

pub fn row(d: &Download, live: Option<&LiveStats>, f: &Formats<'_>) -> Row {
    let downloaded = live.map_or(d.downloaded_bytes, |l| l.downloaded);
    let total = live
        .and_then(|l| l.total)
        .filter(|t| *t > 0)
        .or(d.total_bytes)
        .unwrap_or(0);
    let merge = live
        .and_then(|l| l.merge.as_ref())
        .filter(|_| d.status == Status::Merging)
        .map(|m| crate::detail::merge(m, f));
    let sizes = sizes(d, merge.as_ref(), downloaded, total, f);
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
        total: if total == 0 && d.deleted_at.is_some() {
            String::new()
        } else {
            format::bytes(if total > 0 { total } else { downloaded }, f.decimal)
        },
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
        left: live
            .filter(|l| l.recording_ms.is_none())
            .and_then(|l| l.eta)
            .map_or_else(String::new, |s| format::short_duration(s, f.units)),
        connections: live.map_or(0, |l| i32::try_from(l.connections).unwrap_or(i32::MAX)),
        category: category_index(d.category()),
        progress: match &merge {
            Some(m) => m.fraction,
            None if total > 0 => fraction(downloaded, total),
            None => 0.0,
        },
        indeterminate: merge
            .as_ref()
            .map_or(total == 0 && d.status.is_running(), |m| m.amount.is_empty()),
        segments: if merge.is_none() && total > 0 && states.len() > 1 {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i64, name: &str, status: Status, created: i64, total: u64) -> Download {
        let mut d = Download::new(format!("https://example.com/{name}"), name, created);
        d.id = DownloadId(id);
        d.status = status;
        d.total_bytes = Some(total);
        d
    }

    #[test]
    fn each_state_shows_under_its_filters() {
        let table = [
            (Status::Seeding, [true, true, true, false, false]),
            (Status::Metadata, [true, true, false, false, false]),
            (Status::Checking, [true, true, false, false, false]),
            (Status::Moving, [true, true, false, false, false]),
            (Status::Completed, [true, false, true, false, false]),
            (Status::Paused, [true, false, false, true, false]),
            (Status::Review, [true, false, false, false, true]),
            (Status::Failed, [true, false, false, false, true]),
        ];
        let filters = [
            StatusFilter::All,
            StatusFilter::Active,
            StatusFilter::Completed,
            StatusFilter::Paused,
            StatusFilter::Failed,
        ];
        for (status, expected) in table {
            for (filter, want) in filters.iter().zip(expected) {
                assert_eq!(filter.matches(status), want, "{status:?} in {filter:?}");
            }
        }
    }

    #[test]
    fn filters_by_queue() {
        let names = vec!["night".to_owned()];
        assert_eq!(queue_at(-1, &names), None);
        assert_eq!(queue_at(0, &names), Some(Queue::Main));
        assert_eq!(queue_at(1, &names), Some(Queue::Named("night".to_owned())));
        assert_eq!(queue_at(2, &names), None);
        let main = item(1, "a", Status::Queued, 1, 1);
        let mut night = item(2, "b", Status::Queued, 2, 1);
        night.queue = Some("night".to_owned());
        let items = [main, night];
        let shown = |q| {
            let filter = ListFilter {
                queue: q,
                ..ListFilter::default()
            };
            visible(&items, &filter, SortOrder::DateAsc, false, &none)
                .iter()
                .map(|d| d.id.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(None), vec![1, 2]);
        assert_eq!(shown(Some(Queue::Main)), vec![1]);
        assert_eq!(shown(Some(Queue::Named("night".to_owned()))), vec![2]);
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
    #[ignore = "a timing check: cargo test -p saganak-desktop -- --ignored list_bench"]
    fn list_bench() {
        let items: Vec<Download> = (0..10_000)
            .map(|i| item(i, &format!("file {i}.zip"), Status::Completed, i * 7 % 1000, 100))
            .collect();
        let start = std::time::Instant::now();
        let shown = visible(&items, &ListFilter::default(), SortOrder::Name, false, &none);
        let f = units();
        let rows: Vec<Row> = shown.iter().map(|d| row(d, None, &f)).collect();
        println!("10 000 rows in {:?}", start.elapsed());
        assert_eq!(rows.len(), 10_000);
    }

    fn none(_: DownloadId) -> Figures {
        Figures::default()
    }

    #[test]
    fn column_headers_sort_and_turn_the_order_around() {
        use SortOrder::{DateAsc, DateDesc, Name, Size};
        assert_eq!(header_sort(DateDesc, false, Name), (Name, false));
        assert_eq!(header_sort(Name, false, Name), (Name, true));
        assert_eq!(header_sort(Name, true, Name), (Name, false));
        assert_eq!(header_sort(Name, true, Size), (Size, false));
        assert_eq!(header_sort(DateDesc, false, DateDesc), (DateAsc, false));
        assert_eq!(header_sort(DateAsc, false, DateDesc), (DateDesc, false));
        let arrows = [
            (Some(Name), Name, false, 1),
            (Some(Name), Name, true, 2),
            (Some(Size), Size, false, 2),
            (Some(Size), Name, false, 0),
            (Some(DateDesc), DateAsc, false, 1),
            (Some(DateDesc), DateDesc, true, 2),
            (None, Name, false, 0),
        ];
        for (column, now, reversed, arrow) in arrows {
            assert_eq!(sorted_by(column, now, reversed), arrow, "{column:?} {now} {reversed}");
        }
        let items = vec![
            item(1, "b.mp4", Status::Completed, 10, 300),
            item(2, "a.mp3", Status::Completed, 20, 100),
        ];
        let names = |r| {
            visible(&items, &ListFilter::default(), SortOrder::Name, r, &none)
                .iter()
                .map(|d| d.id.0)
                .collect::<Vec<_>>()
        };
        assert_eq!((names(false), names(true)), (vec![2, 1], vec![1, 2]));
    }

    #[test]
    fn every_column_sorts_and_leaves_missing_figures_last() {
        use SortOrder::{Completed, Peers, Ratio, Seeds, Site, Speed, Status as ByStatus, TimeLeft, Upload};
        let mut items = vec![
            item(1, "a", Status::Completed, 10, 300),
            item(2, "b", Status::Downloading, 20, 100),
            item(3, "c", Status::Failed, 30, 200),
            item(4, "d", Status::Downloading, 40, 400),
        ];
        items[0].finished_at = Some(5);
        for (i, host) in ["b", "c", "a", "b"].into_iter().enumerate() {
            items[i].url = format!("https://www.{host}.example/x");
        }
        let figures = |id: DownloadId| {
            let n = match id.0 {
                2 => Some(5),
                4 => Some(9),
                _ => None,
            };
            Figures {
                speed: n,
                up: n,
                eta: n,
                ratio: n,
                seeds: n,
                peers: n,
            }
        };
        let ids = |sort, reversed| -> Vec<i64> {
            visible(&items, &ListFilter::default(), sort, reversed, &figures)
                .iter()
                .map(|d| d.id.0)
                .collect()
        };
        for sort in [Speed, Upload, Ratio, Seeds, Peers] {
            assert_eq!(ids(sort, false), [4, 2, 3, 1], "{sort}");
            assert_eq!(ids(sort, true), [2, 4, 3, 1], "{sort} turned around");
        }
        assert_eq!(ids(TimeLeft, false), [2, 4, 3, 1]);
        assert_eq!(ids(TimeLeft, true), [4, 2, 3, 1]);
        assert_eq!(ids(ByStatus, false), [3, 4, 2, 1]);
        assert_eq!(ids(ByStatus, true), [1, 4, 2, 3]);
        assert_eq!(ids(Site, false), [3, 4, 1, 2]);
        assert_eq!(ids(Completed, false), [1, 4, 3, 2]);
        assert_eq!(ids(Completed, true), [1, 4, 3, 2]);
    }

    #[test]
    fn filters_and_sorts() {
        let items = vec![
            item(1, "film.mp4", Status::Completed, 10, 300),
            item(2, "Song.mp3", Status::Downloading, 20, 100),
            item(3, "notes.pdf", Status::Paused, 30, 200),
            item(4, "broken.zip", Status::Failed, 40, 400),
        ];
        let ids = |v: Vec<&Download>| v.iter().map(|d| d.id.0).collect::<Vec<_>>();
        assert_eq!(
            ids(visible(
                &items,
                &ListFilter::default(),
                SortOrder::DateDesc,
                false,
                &none
            )),
            [4, 3, 2, 1]
        );
        assert_eq!(
            ids(visible(&items, &ListFilter::default(), SortOrder::Name, false, &none)),
            [4, 1, 3, 2]
        );
        assert_eq!(
            ids(visible(&items, &ListFilter::default(), SortOrder::Size, false, &none)),
            [4, 1, 3, 2]
        );
        let active = ListFilter {
            status: StatusFilter::Active,
            ..ListFilter::default()
        };
        assert_eq!(ids(visible(&items, &active, SortOrder::DateAsc, false, &none)), [2]);
        let video = ListFilter {
            category: Some(FileCategory::Video),
            ..ListFilter::default()
        };
        assert_eq!(ids(visible(&items, &video, SortOrder::DateAsc, false, &none)), [1]);
        let search = ListFilter {
            query: " SONG ".into(),
            ..ListFilter::default()
        };
        assert_eq!(ids(visible(&items, &search, SortOrder::DateAsc, false, &none)), [2]);
        let all = counts(&items, &BTreeSet::new());
        let present = categories_present(&all, None);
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
    fn counts_each_filter_once_and_leaves_out_what_is_being_deleted() {
        let mut night = item(3, "c.zip", Status::Queued, 3, 0);
        night.queue = Some("Night".into());
        let items = [
            item(1, "a.mp4", Status::Seeding, 1, 1),
            item(2, "b.mp4", Status::Failed, 2, 0),
            night,
            item(4, "d.pdf", Status::Paused, 4, 0),
        ];
        let c = counts(&items, &BTreeSet::from([DownloadId(4)]));
        assert_eq!(c.status, [3, 2, 1, 0, 1], "a shared torrent is active and complete");
        assert_eq!((c.categories[0], c.categories[2], c.categories[3]), (2, 0, 1));
        assert_eq!(c.queues.get(&None), Some(&2));
        assert_eq!(c.queues.get(&Some("Night".to_owned())), Some(&1));
        assert_eq!(c.sharing, 1);
        assert_eq!(
            categories_present(&c, Some(FileCategory::Other)),
            [FileCategory::Video, FileCategory::Archive, FileCategory::Other]
        );
    }

    #[test]
    fn what_goes_between_devices_has_filters_of_its_own() {
        let mut received = item(2, "b.mp4", Status::Completed, 2, 1);
        received.url = "device://a/b/1".into();
        let mut cancelled = item(-3, "d.mp4", Status::Failed, 4, 1);
        cancelled.failure = Some(saganak_domain::download::Failure {
            kind: saganak_domain::download::ErrorKind::OfferEnded,
            message: None,
        });
        let items = [
            item(1, "a.mp4", Status::Completed, 1, 1),
            received,
            item(-2, "c.mp4", Status::Downloading, 3, 1),
            cancelled,
        ];
        let shown = |filter: ListFilter| {
            visible(&items, &filter, SortOrder::DateAsc, false, &none)
                .iter()
                .map(|d| d.id.0)
                .collect::<Vec<_>>()
        };
        let between = |i| ListFilter {
            between: Between::from_index(i),
            ..ListFilter::default()
        };
        assert_eq!(shown(between(-1)), [1, 2, -2, -3]);
        assert_eq!(shown(between(0)), [-2, -3]);
        assert_eq!(shown(between(1)), [2]);
        let video = ListFilter {
            category: Some(FileCategory::Video),
            ..ListFilter::default()
        };
        assert_eq!(shown(video), [1, 2], "what is sent has no category");
        let main = ListFilter {
            queue: Some(Queue::Main),
            ..ListFilter::default()
        };
        assert_eq!(shown(main), [1, 2], "and no queue");
        let failed = ListFilter {
            status: StatusFilter::Failed,
            ..ListFilter::default()
        };
        assert_eq!(shown(failed).len(), 0, "what was cancelled didn't fail");

        let c = counts(&items, &BTreeSet::new());
        assert_eq!(c.status, [4, 1, 2, 0, 0]);
        assert_eq!((c.sent, c.sending, c.received), (2, 1, 1));
        assert_eq!((c.categories[0], c.queues.get(&None)), (2, Some(&2)));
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
        let both = [first.clone(), second.clone()];
        let shown = visible(&both, &deleted, SortOrder::DateDesc, false, &none);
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

        let mut merging = d.clone();
        merging.status = Status::Merging;
        let joining = LiveStats {
            merge: Some(saganak_service::MergeProgress {
                stage: saganak_service::MergeStage::Joining,
                stages: vec![saganak_service::MergeStage::Joining],
                done: 250,
                total: 1000,
                speed: 0,
                eta: None,
                elapsed_ms: 0,
                output_bytes: 0,
                factor: 0.0,
                audio_tracks: 0,
                subtitles: 0,
            }),
            ..live
        };
        let r = row(&merging, Some(&joining), &units());
        assert_eq!(r.sizes, "25% · 250 B / 1000 B");
        assert!((r.progress - 0.25).abs() < 1e-6 && !r.indeterminate);
        assert!(r.segments.is_empty(), "the bar shows the joining, not the parts");

        let mut paused = item(8, "x.bin", Status::Paused, 0, 0);
        paused.probed = true;
        paused.resume_support = ResumeSupport::NotSupported;
        paused.total_bytes = None;
        let r = row(&paused, None, &units());
        assert!(r.single && r.no_resume && !r.indeterminate);
        assert_eq!(r.error_kind, -1);
    }

    #[test]
    fn a_saved_record_of_a_running_download_changes_only_its_row() {
        let old = item(1, "a.zip", Status::Downloading, 1, 100);
        let mut new = old.clone();
        new.downloaded_bytes = 50;
        new.progress_state = Some("0-99:50".into());
        new.active_ms = 900;
        assert!(only_progress(&old, &new));
        let mut done = new.clone();
        done.status = Status::Completed;
        assert!(!only_progress(&old, &done));
        new.total_bytes = Some(200);
        assert!(!only_progress(&old, &new));
        assert!(is_live(SortOrder::Progress), "its place is looked at apart");
    }

    #[test]
    fn rows_stay_at_both_ends_of_a_change() {
        let ends = |old: &[i64], new: &[i64]| {
            let ids = |list: &[i64]| list.iter().copied().map(DownloadId).collect::<Vec<_>>();
            kept_ends(&ids(old), &ids(new))
        };
        assert_eq!(ends(&[1, 2, 3], &[9, 1, 2, 3]), (0, 3));
        assert_eq!(ends(&[1, 2, 3], &[1, 9, 2, 3]), (1, 2));
        assert_eq!(ends(&[1, 2, 3], &[1, 2, 3, 9]), (3, 0));
        assert_eq!(ends(&[1, 2, 3], &[1, 3]), (1, 1));
        assert_eq!(ends(&[1, 1], &[1]), (1, 0), "no row counts twice");
        assert_eq!(ends(&[], &[1]), (0, 0));
        assert_eq!(ends(&[1], &[]), (0, 0));
    }
}
