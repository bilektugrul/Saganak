use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::{Span, Timestamp, ToSpan, Unit, Zoned};

const TOP_DOMAINS: usize = 10;
/// What torrents are counted under instead of a domain.
pub const TORRENTS: &str = "bittorrent";
/// 2024-01-01 in UTC epoch hours. Anything earlier was written while the device's clock was wrong.
pub const EARLIEST_HOUR: i64 = 473_352;
/// Files smaller than this don't count for the fastest download.
const MIN_FASTEST_SIZE: u64 = 1024 * 1024;

/// `Day` is a day the user picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatsPeriod {
    Today,
    Yesterday,
    Day,
    Week,
    Month,
    Year,
    All,
}

impl StatsPeriod {
    const fn is_single_day(self) -> bool {
        matches!(self, Self::Yesterday | Self::Day)
    }
}

/// The time a chart bar covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BucketUnit {
    Hour,
    Day,
    Month,
    Year,
}

impl BucketUnit {
    fn span(self) -> Span {
        match self {
            Self::Hour => 1.hour(),
            Self::Day => 1.day(),
            Self::Month => 1.month(),
            Self::Year => 1.year(),
        }
    }
}

/// Bytes moved for a domain in one UTC epoch hour, and the app's top speed while they moved.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TrafficRow {
    pub hour: i64,
    pub domain: String,
    pub bytes: u64,
    pub uploaded: u64,
    pub peak: u64,
}

/// A finished or failed download, kept even after it leaves the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRow {
    pub name: String,
    pub domain: String,
    pub category: String,
    pub size: u64,
    pub active_ms: u64,
    pub completed: bool,
    pub finished_at: i64,
    /// The download it is from; `None` for rows older than this field.
    pub download_id: Option<i64>,
}

/// A chart bar; `start` is its local start in epoch milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatsBucket {
    pub start: i64,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainStat {
    pub domain: String,
    pub bytes: u64,
    pub files: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryStat {
    pub category: String,
    pub bytes: u64,
    pub files: usize,
}

/// The time a report covers: bars of `unit` from `start` (inclusive) to `end` (exclusive).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsRange {
    pub unit: BucketUnit,
    pub start: Zoned,
    pub end: Zoned,
}

/// What everything ever recorded adds up to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub bytes: u64,
    pub uploaded: u64,
    /// The part of `bytes` that torrents downloaded.
    pub torrent_bytes: u64,
    /// Finished files.
    pub files: usize,
}

/// What a report is built from: the rows in its range, and the all-time totals.
#[derive(Clone, Copy, Debug)]
pub struct StatsInput<'a> {
    pub traffic: &'a [TrafficRow],
    pub files: &'a [FileRow],
    pub totals: Totals,
    pub first_hour: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsReport {
    pub period: StatsPeriod,
    /// The picked day for [`StatsPeriod::Day`].
    pub day: Option<Date>,
    pub unit: BucketUnit,
    pub buckets: Vec<StatsBucket>,
    pub bytes: u64,
    pub uploaded: u64,
    /// Uploaded for each 100 bytes that torrents downloaded.
    pub ratio_percent: u64,
    pub completed: usize,
    pub failed: usize,
    pub average_speed: u64,
    pub peak_speed: u64,
    pub active_ms: u64,
    pub busiest_day: Option<(Date, u64)>,
    pub domains: Vec<DomainStat>,
    pub categories: Vec<CategoryStat>,
    pub largest: Option<FileRow>,
    pub fastest: Option<FileRow>,
    pub all_time_bytes: u64,
    pub all_time_uploaded: u64,
    pub all_time_ratio_percent: u64,
    pub all_time_files: usize,
    pub first_record: Option<i64>,
}

/// The host without `www.`, lower-cased; `?` when there is none.
pub fn domain_of(url: &str) -> String {
    if url.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("magnet:")) {
        return TORRENTS.to_owned();
    }
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_lowercase))
        .map(|host| host.strip_prefix("www.").map(str::to_owned).unwrap_or(host))
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "?".to_owned())
}

fn hour_start(hour: i64, now: &Zoned) -> Zoned {
    Timestamp::from_second(hour * 3600)
        .expect("hour within range")
        .to_zoned(now.time_zone().clone())
}

/// The bars and the time a period covers. Single past days end at midnight; every other period ends now.
pub fn range(period: StatsPeriod, now: &Zoned, first_hour: Option<i64>, day: Option<Date>) -> StatsRange {
    let today = now.start_of_day().expect("start of day exists");
    let back = |span: Span| today.checked_sub(span).expect("date within range");
    let (unit, start) = match period {
        StatsPeriod::Today => (BucketUnit::Hour, today.clone()),
        StatsPeriod::Yesterday => (BucketUnit::Hour, back(1.day())),
        StatsPeriod::Day => (
            BucketUnit::Hour,
            day.map_or_else(
                || today.clone(),
                |d| d.to_zoned(now.time_zone().clone()).expect("date within range"),
            ),
        ),
        StatsPeriod::Week => (BucketUnit::Day, back(6.days())),
        StatsPeriod::Month => (BucketUnit::Day, back(29.days())),
        StatsPeriod::Year => (
            BucketUnit::Month,
            today
                .first_of_month()
                .expect("month start exists")
                .checked_sub(11.months())
                .expect("date within range"),
        ),
        StatsPeriod::All => {
            let first = first_hour.map_or_else(|| now.clone(), |h| hour_start(h, now));
            let month_start = first
                .start_of_day()
                .expect("start of day exists")
                .first_of_month()
                .expect("month start exists");
            let months = now.since((Unit::Month, &month_start)).map_or(0, |s| s.get_months());
            if months > 24 {
                (
                    BucketUnit::Year,
                    month_start.first_of_year().expect("year start exists"),
                )
            } else {
                (BucketUnit::Month, month_start)
            }
        }
    };
    let end = if period.is_single_day() {
        let next = start.checked_add(1.day()).expect("date within range");
        if next < *now { next } else { now.clone() }
    } else {
        now.clone()
    };
    StatsRange { unit, start, end }
}

/// Uploaded for each 100 bytes that torrents downloaded.
fn ratio(uploaded: u64, taken: u64) -> u64 {
    uploaded.saturating_mul(100).checked_div(taken).unwrap_or(0)
}

fn uploads(traffic: &[TrafficRow]) -> (u64, u64) {
    let uploaded = traffic.iter().map(|r| r.uploaded).sum();
    let taken = traffic.iter().filter(|r| r.domain == TORRENTS).map(|r| r.bytes).sum();
    (uploaded, ratio(uploaded, taken))
}

pub fn build(period: StatsPeriod, day: Option<Date>, range: &StatsRange, input: StatsInput<'_>) -> StatsReport {
    let starts = bucket_starts(period, range);
    let mut sums = vec![0u64; starts.len()];
    for row in input.traffic {
        let time = hour_start(row.hour, &range.end);
        if let Some(index) = starts.partition_point(|start| *start <= time).checked_sub(1) {
            sums[index] += row.bytes;
        }
    }
    let completed: Vec<&FileRow> = input.files.iter().filter(|f| f.completed).collect();
    let active_ms: u64 = completed.iter().map(|f| f.active_ms).sum();
    let (uploaded, ratio_percent) = uploads(input.traffic);
    let timed_bytes: u64 = completed.iter().filter(|f| f.active_ms > 0).map(|f| f.size).sum();
    StatsReport {
        period,
        day: if period == StatsPeriod::Day { day } else { None },
        unit: range.unit,
        buckets: starts
            .iter()
            .zip(&sums)
            .map(|(start, bytes)| StatsBucket {
                start: start.timestamp().as_millisecond(),
                bytes: *bytes,
            })
            .collect(),
        bytes: input.traffic.iter().map(|r| r.bytes).sum(),
        uploaded,
        ratio_percent,
        completed: completed.len(),
        failed: input.files.iter().filter(|f| !f.completed).count(),
        average_speed: (timed_bytes * 1000).checked_div(active_ms).unwrap_or(0),
        peak_speed: input.traffic.iter().map(|r| r.peak).max().unwrap_or(0),
        active_ms,
        busiest_day: busiest_day(input.traffic, &range.end),
        domains: domains(input.traffic, input.files),
        categories: categories(&completed),
        largest: first_max_by(completed.iter().copied(), |f| f.size).cloned(),
        fastest: first_max_by(
            completed
                .iter()
                .copied()
                .filter(|f| f.active_ms > 0 && f.size >= MIN_FASTEST_SIZE),
            |f| f.size * 1000 / f.active_ms,
        )
        .cloned(),
        all_time_bytes: input.totals.bytes,
        all_time_uploaded: input.totals.uploaded,
        all_time_ratio_percent: ratio(input.totals.uploaded, input.totals.torrent_bytes),
        all_time_files: input.totals.files,
        first_record: input.first_hour.map(|h| h * 3_600_000),
    }
}

fn bucket_starts(period: StatsPeriod, range: &StatsRange) -> Vec<Zoned> {
    let limit = if period.is_single_day() {
        range.start.checked_add(1.day()).expect("date within range")
    } else {
        range.end.clone()
    };
    let mut starts = Vec::new();
    let mut current = range.start.clone();
    while if period.is_single_day() {
        current < limit
    } else {
        current <= limit
    } {
        let next = current.checked_add(range.unit.span()).expect("date within range");
        starts.push(current);
        current = next;
    }
    starts
}

fn busiest_day(traffic: &[TrafficRow], reference: &Zoned) -> Option<(Date, u64)> {
    let mut days: BTreeMap<Date, u64> = BTreeMap::new();
    for row in traffic {
        *days.entry(hour_start(row.hour, reference).date()).or_default() += row.bytes;
    }
    first_max_by(days.into_iter(), |(_, sum)| *sum).filter(|(_, sum)| *sum > 0)
}

fn domains(traffic: &[TrafficRow], files: &[FileRow]) -> Vec<DomainStat> {
    let mut sums: BTreeMap<&str, (u64, usize)> = BTreeMap::new();
    for row in traffic.iter().filter(|r| r.bytes > 0) {
        sums.entry(&row.domain).or_default().0 += row.bytes;
    }
    for file in files.iter().filter(|f| f.completed) {
        if let Some((_, count)) = sums.get_mut(file.domain.as_str()) {
            *count += 1;
        }
    }
    let mut stats: Vec<DomainStat> = sums
        .into_iter()
        .map(|(domain, (bytes, files))| DomainStat {
            domain: domain.to_owned(),
            bytes,
            files,
        })
        .collect();
    stats.sort_by_key(|s| std::cmp::Reverse(s.bytes));
    stats.truncate(TOP_DOMAINS);
    stats
}

fn categories(completed: &[&FileRow]) -> Vec<CategoryStat> {
    let mut stats: Vec<CategoryStat> = Vec::new();
    for file in completed {
        match stats.iter_mut().find(|s| s.category == file.category) {
            Some(stat) => {
                stat.bytes += file.size;
                stat.files += 1;
            }
            None => stats.push(CategoryStat {
                category: file.category.clone(),
                bytes: file.size,
                files: 1,
            }),
        }
    }
    stats.sort_by_key(|s| std::cmp::Reverse(s.bytes));
    stats
}

/// The first item with the largest key (`Iterator::max_by_key` keeps the last).
fn first_max_by<T, K: Ord>(items: impl Iterator<Item = T>, key: impl Fn(&T) -> K) -> Option<T> {
    items
        .fold(None, |best: Option<(K, T)>, item| {
            let k = key(&item);
            match best {
                Some((best_key, best_item)) if best_key >= k => Some((best_key, best_item)),
                _ => Some((k, item)),
            }
        })
        .map(|(_, item)| item)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn now() -> Zoned {
        date(2026, 12, 15).at(13, 30, 0, 0).in_tz("Europe/Istanbul").unwrap()
    }

    fn empty() -> StatsInput<'static> {
        StatsInput {
            traffic: &[],
            files: &[],
            totals: Totals::default(),
            first_hour: None,
        }
    }

    #[test]
    fn yesterday_covers_the_whole_previous_day() {
        let now = now();
        let range = range(StatsPeriod::Yesterday, &now, None, None);
        assert_eq!(range.unit, BucketUnit::Hour);
        assert_eq!(range.start, date(2026, 12, 14).in_tz("Europe/Istanbul").unwrap());
        assert_eq!(range.end, date(2026, 12, 15).in_tz("Europe/Istanbul").unwrap());
        assert_eq!(build(StatsPeriod::Yesterday, None, &range, empty()).buckets.len(), 24);
    }

    #[test]
    fn picked_day_counts_only_that_day() {
        let now = now();
        let day = date(2026, 12, 3);
        let range = range(StatsPeriod::Day, &now, None, Some(day));
        let at_five = range.start.checked_add(5.hours()).unwrap();
        let hour = at_five.timestamp().as_second() / 3600;
        let traffic = [TrafficRow {
            hour,
            domain: "a.com".into(),
            bytes: 1000,
            uploaded: 0,
            peak: 10,
        }];
        let file = FileRow {
            name: "f".into(),
            domain: "a.com".into(),
            category: "VIDEO".into(),
            size: 1000,
            active_ms: 2000,
            completed: true,
            finished_at: at_five.timestamp().as_millisecond(),
            download_id: None,
        };
        let failed = FileRow {
            completed: false,
            ..file.clone()
        };
        let files = [file, failed];
        let input = StatsInput {
            traffic: &traffic,
            files: &files,
            totals: Totals::default(),
            first_hour: Some(hour),
        };
        let report = build(StatsPeriod::Day, Some(day), &range, input);
        assert_eq!(report.day, Some(day));
        assert_eq!(report.buckets.len(), 24);
        assert_eq!(report.buckets[5].bytes, 1000);
        assert_eq!((report.completed, report.failed), (1, 1));
        assert_eq!(report.average_speed, 500);
        assert_eq!(
            report.domains,
            [DomainStat {
                domain: "a.com".into(),
                bytes: 1000,
                files: 1
            }]
        );
    }

    #[test]
    fn files_without_a_time_stay_out_of_the_average() {
        let file = |size, active_ms| FileRow {
            name: "f".into(),
            domain: TORRENTS.into(),
            category: "OTHER".into(),
            size,
            active_ms,
            completed: true,
            finished_at: 0,
            download_id: None,
        };
        let files = [file(40 << 30, 0), file(1 << 30, 100_000)];
        let range = range(StatsPeriod::Today, &now(), None, None);
        let report = build(
            StatsPeriod::Today,
            None,
            &range,
            StatsInput {
                files: &files,
                ..empty()
            },
        );
        assert_eq!(report.average_speed, (1 << 30) / 100);
        assert_eq!(report.completed, 2);
        assert_eq!(report.largest.unwrap().size, 40 << 30);
    }

    #[test]
    fn picked_today_ends_now() {
        let now = now();
        assert_eq!(range(StatsPeriod::Day, &now, None, Some(now.date())).end, now);
    }

    #[test]
    fn longer_periods_and_all_time() {
        let now = now();
        assert_eq!(
            build(
                StatsPeriod::Week,
                None,
                &range(StatsPeriod::Week, &now, None, None),
                empty()
            )
            .buckets
            .len(),
            7
        );
        let year = range(StatsPeriod::Year, &now, None, None);
        assert_eq!(year.start, date(2026, 1, 1).in_tz("Europe/Istanbul").unwrap());
        assert_eq!(build(StatsPeriod::Year, None, &year, empty()).buckets.len(), 12);
        let three_years_ago = date(2023, 6, 10)
            .in_tz("Europe/Istanbul")
            .unwrap()
            .timestamp()
            .as_second()
            / 3600;
        let all = range(StatsPeriod::All, &now, Some(three_years_ago), None);
        assert_eq!(all.unit, BucketUnit::Year);
        assert_eq!(all.start, date(2023, 1, 1).in_tz("Europe/Istanbul").unwrap());
    }

    #[test]
    fn uploads_count_toward_the_torrents_ratio() {
        let row = |domain: &str, bytes, uploaded| TrafficRow {
            hour: 1,
            domain: domain.into(),
            bytes,
            uploaded,
            peak: 0,
        };
        let rows = [
            row("a.com", 5000, 0),
            row(TORRENTS, 1000, 700),
            row(TORRENTS, 1000, 1800),
        ];
        assert_eq!(uploads(&rows), (2500, 125));
        assert_eq!(uploads(&[row(TORRENTS, 0, 9)]), (9, 0));
        assert_eq!(domains(&[row(TORRENTS, 0, 9)], &[]), [], "nothing was downloaded");
        let totals = Totals {
            uploaded: 262,
            torrent_bytes: 200,
            ..Totals::default()
        };
        let range = range(StatsPeriod::Week, &now(), None, None);
        let report = build(StatsPeriod::Week, None, &range, StatsInput { totals, ..empty() });
        assert_eq!((report.all_time_ratio_percent, report.ratio_percent), (131, 0));
    }

    #[test]
    fn domains_drop_www() {
        assert_eq!(domain_of("https://WWW.Example.com/a"), "example.com");
        assert_eq!(domain_of("not a url"), "?");
    }
}
