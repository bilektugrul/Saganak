//! The log and statistics, as Kotlin shows them.

use saganak_domain::download::DownloadId;
use saganak_domain::log::{LogEntry, LogFilter, LogLevel};
use saganak_domain::stats::{FileRow, StatsPeriod};
use saganak_service::StatsRecorder;

use crate::records::int;

fn small(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiLogFilter {
    /// 0 for every download.
    pub download_id: i64,
    /// DEBUG, INFO, WARN or ERROR.
    pub min_level: String,
    pub search: String,
    pub limit: i32,
}

impl From<FfiLogFilter> for LogFilter {
    fn from(f: FfiLogFilter) -> Self {
        Self {
            download_id: (f.download_id > 0).then_some(DownloadId(f.download_id)),
            min_level: f.min_level.parse().unwrap_or(LogLevel::Info),
            search: f.search,
            limit: u32::try_from(f.limit.max(1)).unwrap_or(500),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiLogEntry {
    pub id: i64,
    pub time: i64,
    pub level: String,
    pub category: String,
    /// 0 when about no download.
    pub download_id: i64,
    pub title: Option<String>,
    pub message: String,
    pub detail: Option<String>,
    pub repeat: i32,
}

impl From<LogEntry> for FfiLogEntry {
    fn from(e: LogEntry) -> Self {
        Self {
            id: e.id,
            time: e.time,
            level: e.level.as_str().to_owned(),
            category: e.category.as_str().to_owned(),
            download_id: e.download_id.map_or(0, |d| d.0),
            title: e.title,
            message: e.message,
            detail: e.detail,
            repeat: i32::try_from(e.repeat).unwrap_or(i32::MAX),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiBucket {
    pub start: i64,
    pub bytes: i64,
    pub uploaded: i64,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiShare {
    /// A domain or a category name.
    pub name: String,
    pub bytes: i64,
    pub files: i32,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiFileRow {
    pub id: i64,
    pub name: String,
    pub domain: String,
    pub category: String,
    pub size: i64,
    pub active_ms: i64,
    pub finished_at: i64,
}

impl From<FileRow> for FfiFileRow {
    fn from(f: FileRow) -> Self {
        Self {
            id: f.id,
            name: f.name,
            domain: f.domain,
            category: f.category,
            size: int(f.size),
            active_ms: int(f.active_ms),
            finished_at: f.finished_at,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiStatsReport {
    /// HOUR, DAY, MONTH or YEAR.
    pub unit: String,
    pub buckets: Vec<FfiBucket>,
    pub bytes: i64,
    pub uploaded: i64,
    pub ratio_percent: i64,
    pub completed: i32,
    pub failed: i32,
    pub average_speed: i64,
    pub peak_speed: i64,
    pub active_ms: i64,
    /// `YYYY-MM-DD`, with its bytes.
    pub busiest_day: Option<String>,
    pub busiest_day_bytes: i64,
    pub domains: Vec<FfiShare>,
    pub categories: Vec<FfiShare>,
    pub largest: Option<FfiFileRow>,
    pub fastest: Option<FfiFileRow>,
    pub all_time_bytes: i64,
    pub all_time_uploaded: i64,
    pub all_time_ratio_percent: i64,
    pub all_time_files: i32,
    /// 0 when there are no records yet.
    pub first_record: i64,
}

/// `period`: TODAY, YESTERDAY, WEEK, MONTH, YEAR, ALL or DAYS; the last with its first and last day as `YYYY-MM-DD`.
pub(crate) fn stats(recorder: &StatsRecorder, period: &str, from: Option<&str>, to: Option<&str>) -> FfiStatsReport {
    let date = |d: Option<&str>| d.and_then(|d| d.parse::<jiff::civil::Date>().ok());
    let period = match period {
        "YESTERDAY" => StatsPeriod::Yesterday,
        "WEEK" => StatsPeriod::Week,
        "MONTH" => StatsPeriod::Month,
        "YEAR" => StatsPeriod::Year,
        "ALL" => StatsPeriod::All,
        "DAYS" => match (date(from), date(to)) {
            (Some(from), Some(to)) => StatsPeriod::Days { from, to },
            _ => StatsPeriod::Today,
        },
        _ => StatsPeriod::Today,
    };
    let r = recorder.report(period);
    FfiStatsReport {
        unit: format!("{:?}", r.unit).to_uppercase(),
        buckets: r
            .buckets
            .iter()
            .map(|b| FfiBucket {
                start: b.start,
                bytes: int(b.bytes),
                uploaded: int(b.uploaded),
            })
            .collect(),
        bytes: int(r.bytes),
        uploaded: int(r.uploaded),
        ratio_percent: int(r.ratio_percent),
        completed: small(r.completed),
        failed: small(r.failed),
        average_speed: int(r.average_speed),
        peak_speed: int(r.peak_speed),
        active_ms: int(r.active_ms),
        busiest_day: r.busiest_day.map(|(d, _)| d.to_string()),
        busiest_day_bytes: r.busiest_day.map_or(0, |(_, b)| int(b)),
        domains: r
            .domains
            .into_iter()
            .map(|d| FfiShare {
                name: d.domain,
                bytes: int(d.bytes),
                files: small(d.files),
            })
            .collect(),
        categories: r
            .categories
            .into_iter()
            .map(|c| FfiShare {
                name: c.category,
                bytes: int(c.bytes),
                files: small(c.files),
            })
            .collect(),
        largest: r.largest.map(Into::into),
        fastest: r.fastest.map(Into::into),
        all_time_bytes: int(r.all_time_bytes),
        all_time_uploaded: int(r.all_time_uploaded),
        all_time_ratio_percent: int(r.all_time_ratio_percent),
        all_time_files: small(r.all_time_files),
        first_record: r.first_record.unwrap_or(0),
    }
}
