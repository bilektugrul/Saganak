//! The statistics screen's figures, worked out from a report.

use saganak_domain::files::FileCategory;
use saganak_domain::format;
use saganak_domain::stats::{BucketUnit, FileRow, StatsBucket, StatsPeriod, StatsReport};

use crate::calendar::{Names, local};
use crate::list::{self, Formats};

/// The fixed periods in the order of their buttons; picked days come after them.
pub const PERIODS: [StatsPeriod; 6] = [
    StatsPeriod::Today,
    StatsPeriod::Yesterday,
    StatsPeriod::Week,
    StatsPeriod::Month,
    StatsPeriod::Year,
    StatsPeriod::All,
];

pub fn period_index(p: StatsPeriod) -> i32 {
    PERIODS
        .iter()
        .position(|x| *x == p)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(6)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub height: f32,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rank {
    pub title: String,
    pub value: String,
    pub files: i32,
    pub fraction: f32,
    /// The category's index, or -1 for a domain.
    pub category: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub name: String,
    pub domain: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub bytes: String,
    /// Empty when nothing was uploaded.
    pub uploaded: String,
    pub ratio: String,
    pub completed: String,
    pub failed: String,
    pub average: String,
    pub peak: String,
    pub active: String,
    pub busiest: String,
    pub bars: Vec<Bar>,
    pub chart_peak: String,
    pub upload_bars: Vec<Bar>,
    pub upload_peak: String,
    pub domains: Vec<Rank>,
    pub categories: Vec<Rank>,
    pub largest: Option<Record>,
    pub fastest: Option<Record>,
    pub all_bytes: String,
    /// Empty when nothing was ever uploaded.
    pub all_uploaded: String,
    pub all_ratio: String,
    pub all_files: String,
    pub since: String,
}

const DASH: &str = "—";

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn fraction(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64).clamp(0.0, 1.0) as f32
    }
}

fn ratio(percent: u64, decimal: char) -> String {
    if percent > 0 {
        format!("{}{decimal}{:02}", percent / 100, percent % 100)
    } else {
        DASH.to_owned()
    }
}

fn record(row: Option<&FileRow>, value: impl Fn(&FileRow) -> String) -> Option<Record> {
    row.map(|r| Record {
        name: r.name.clone(),
        domain: r.domain.clone(),
        value: value(r),
    })
}

fn bars(r: &StatsReport, names: &Names, decimal: char, value: impl Fn(&StatsBucket) -> u64) -> Vec<Bar> {
    let peak = r.buckets.iter().map(&value).max().unwrap_or(0).max(1);
    let step = r.buckets.len().div_ceil(6).max(1);
    r.buckets
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let at = local(b.start);
            let date = at.as_ref().map(jiff::Zoned::date);
            let (short, long) = match (r.unit, at.as_ref(), date) {
                (BucketUnit::Hour, Some(z), _) => (format!("{:02}", z.hour()), format!("{:02}:00", z.hour())),
                (BucketUnit::Day, _, Some(d)) => (
                    match r.period {
                        StatsPeriod::Week => names.weekday_short_of(d),
                        StatsPeriod::Days { .. } => names.day_month(d),
                        _ => d.day().to_string(),
                    },
                    names.day_long(d),
                ),
                (BucketUnit::Month, _, Some(d)) => (names.month_short_of(d), names.month_year(d)),
                (_, _, Some(d)) => (d.year().to_string(), d.year().to_string()),
                _ => (String::new(), String::new()),
            };
            Bar {
                height: if value(b) == 0 {
                    0.0
                } else {
                    fraction(value(b), peak).max(0.015)
                },
                label: if i % step == 0 { short } else { String::new() },
                detail: format!("{long} · {}", format::bytes(value(b), decimal)),
            }
        })
        .collect()
}

pub fn build(r: &StatsReport, f: &Formats<'_>, names: &Names) -> View {
    let d = f.decimal;
    let speed = |v: u64| {
        if v > 0 {
            format::speed(v, f.bits, d)
        } else {
            DASH.to_owned()
        }
    };
    let uploaded = |v: u64| if v > 0 { format::bytes(v, d) } else { String::new() };
    let top = r.domains.iter().map(|x| x.bytes).max().unwrap_or(0).max(1);
    let top_category = r.categories.iter().map(|x| x.bytes).max().unwrap_or(0).max(1);
    View {
        bytes: format::bytes(r.bytes, d),
        uploaded: uploaded(r.uploaded),
        ratio: ratio(r.ratio_percent, d),
        completed: r.completed.to_string(),
        failed: r.failed.to_string(),
        average: speed(r.average_speed),
        peak: speed(r.peak_speed),
        active: if r.active_ms > 0 {
            format::duration(r.active_ms / 1000, f.units)
        } else {
            DASH.to_owned()
        },
        busiest: r.busiest_day.map_or_else(
            || DASH.to_owned(),
            |(day, bytes)| format!("{} · {}", names.day_month(day), format::bytes(bytes, d)),
        ),
        bars: bars(r, names, d, |b| b.bytes),
        chart_peak: format::bytes(r.buckets.iter().map(|b| b.bytes).max().unwrap_or(0), d),
        upload_bars: bars(r, names, d, |b| b.uploaded),
        upload_peak: format::bytes(r.buckets.iter().map(|b| b.uploaded).max().unwrap_or(0), d),
        domains: r
            .domains
            .iter()
            .map(|x| Rank {
                title: x.domain.clone(),
                value: format::bytes(x.bytes, d),
                files: i32::try_from(x.files).unwrap_or(i32::MAX),
                fraction: fraction(x.bytes, top).max(0.01),
                category: -1,
            })
            .collect(),
        categories: r
            .categories
            .iter()
            .map(|x| Rank {
                title: String::new(),
                value: format::bytes(x.bytes, d),
                files: i32::try_from(x.files).unwrap_or(i32::MAX),
                fraction: fraction(x.bytes, top_category).max(0.01),
                category: list::category_index(x.category.parse().unwrap_or(FileCategory::Other)),
            })
            .collect(),
        largest: record(r.largest.as_ref(), |row| format::bytes(row.size, d)),
        fastest: record(r.fastest.as_ref(), |row| {
            format::speed(row.size.saturating_mul(1000) / row.active_ms.max(1), f.bits, d)
        }),
        all_bytes: format::bytes(r.all_time_bytes, d),
        all_uploaded: uploaded(r.all_time_uploaded),
        all_ratio: ratio(r.all_time_ratio_percent, d),
        all_files: r.all_time_files.to_string(),
        since: r
            .first_record
            .and_then(local)
            .map_or_else(|| DASH.to_owned(), |z| names.medium(z.date())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ratio_has_two_decimals_or_a_dash() {
        assert_eq!(ratio(131, ','), "1,31");
        assert_eq!(ratio(7, '.'), "0.07");
        assert_eq!(ratio(0, ','), "—");
    }
}
