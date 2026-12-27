//! Month and weekday names, date labels and the day picker's month grid.

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan, Zoned, tz::TimeZone};
use saganak_i18n::Texts;

/// Localised calendar names, read once from the texts.
pub struct Names {
    months: Vec<String>,
    months_short: Vec<String>,
    weekdays: Vec<String>,
    weekdays_short: Vec<String>,
    day_first: bool,
}

fn split(text: &str) -> Vec<String> {
    text.split(',').map(|s| s.trim().to_owned()).collect()
}

impl Names {
    pub fn new(texts: &Texts) -> Self {
        Self {
            months: split(&texts.get("months", &[])),
            months_short: split(&texts.get("months_short", &[])),
            weekdays: split(&texts.get("weekdays", &[])),
            weekdays_short: split(&texts.get("weekdays_short", &[])),
            day_first: texts.language() != "en",
        }
    }

    fn month(&self, d: Date) -> &str {
        self.months
            .get(usize::try_from(d.month() - 1).unwrap_or(0))
            .map_or("", String::as_str)
    }

    fn month_short(&self, d: Date) -> &str {
        self.months_short
            .get(usize::try_from(d.month() - 1).unwrap_or(0))
            .map_or("", String::as_str)
    }

    fn weekday(&self, d: Date) -> &str {
        self.weekdays
            .get(usize::from(d.weekday().to_monday_zero_offset().unsigned_abs()))
            .map_or("", String::as_str)
    }

    fn weekday_short(&self, d: Date) -> &str {
        self.weekdays_short
            .get(usize::from(d.weekday().to_monday_zero_offset().unsigned_abs()))
            .map_or("", String::as_str)
    }

    /// "16 Ara 2026" or "Dec 16, 2026".
    pub fn medium(&self, d: Date) -> String {
        if self.day_first {
            format!("{} {} {}", d.day(), self.month_short(d), d.year())
        } else {
            format!("{} {}, {}", self.month_short(d), d.day(), d.year())
        }
    }

    /// "3–12 Ara 2026", "28 Kas – 12 Ara 2026", or both dates whole across years.
    pub fn span(&self, from: Date, to: Date) -> String {
        if from == to {
            return self.medium(from);
        }
        if from.year() != to.year() {
            return format!("{} – {}", self.medium(from), self.medium(to));
        }
        let (a, b) = (self.month_short(from), self.month_short(to));
        let (first, last, year) = (from.day(), to.day(), to.year());
        match (from.month() == to.month(), self.day_first) {
            (true, true) => format!("{first}–{last} {b} {year}"),
            (true, false) => format!("{b} {first}–{last}, {year}"),
            (false, true) => format!("{first} {a} – {last} {b} {year}"),
            (false, false) => format!("{a} {first} – {b} {last}, {year}"),
        }
    }

    /// "16 Ara".
    pub fn day_month(&self, d: Date) -> String {
        format!("{} {}", d.day(), self.month_short(d))
    }

    /// "16 Aralık, Çarşamba".
    pub fn day_long(&self, d: Date) -> String {
        format!("{} {}, {}", d.day(), self.month(d), self.weekday(d))
    }

    /// "Aralık 2026".
    pub fn month_year(&self, d: Date) -> String {
        format!("{} {}", self.month(d), d.year())
    }

    pub fn month_short_of(&self, d: Date) -> String {
        self.month_short(d).to_owned()
    }

    pub fn weekday_short_of(&self, d: Date) -> String {
        self.weekday_short(d).to_owned()
    }

    pub fn weekday_headers(&self) -> Vec<String> {
        self.weekdays_short.clone()
    }
}

/// The local time of epoch milliseconds.
pub fn local(ms: i64) -> Option<Zoned> {
    Timestamp::from_millisecond(ms)
        .ok()
        .map(|t| t.to_zoned(TimeZone::system()))
}

pub fn today() -> Date {
    Zoned::now().date()
}

/// A day cell of the month grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub day: i8,
    pub date: Date,
    pub in_month: bool,
    pub enabled: bool,
}

/// Six weeks from the Monday on or before the first of `month`; days after `latest` are disabled.
pub fn grid(month: Date, latest: Option<Date>) -> Vec<Cell> {
    grid_within(month, None, latest)
}

/// Like [`grid`], with the days before `earliest` disabled too.
pub fn grid_within(month: Date, earliest: Option<Date>, latest: Option<Date>) -> Vec<Cell> {
    let first = month.first_of_month();
    let back = i64::from(first.weekday().to_monday_zero_offset());
    let start = first.checked_sub(back.days()).unwrap_or(first);
    (0..42)
        .filter_map(|i| start.checked_add(i.days()).ok())
        .map(|date| Cell {
            day: date.day(),
            date,
            in_month: date.month() == first.month(),
            enabled: latest.is_none_or(|l| date <= l) && earliest.is_none_or(|e| date >= e),
        })
        .collect()
}

pub fn shift_month(month: Date, by: i32) -> Date {
    month.first_of_month().checked_add(by.months()).unwrap_or(month)
}

/// The first and last day picked so far; a day before the first, or one after both are set, starts over.
pub fn pick_range(chosen: Option<(Date, Option<Date>)>, day: Date) -> (Date, Option<Date>) {
    match chosen {
        Some((from, None)) if day >= from => (from, Some(day)),
        _ => (day, None),
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn two_days_make_a_range_and_a_third_starts_over() {
        let (a, b) = (date(2026, 11, 28), date(2026, 12, 12));
        let one = pick_range(None, b);
        assert_eq!(one, (b, None));
        assert_eq!(pick_range(Some(one), a), (a, None), "an earlier day starts over");
        assert_eq!(pick_range(Some(one), b), (b, Some(b)));
        let both = pick_range(Some((a, None)), b);
        assert_eq!(both, (a, Some(b)));
        assert_eq!(pick_range(Some(both), date(2026, 12, 20)), (date(2026, 12, 20), None));
    }

    #[test]
    fn ranges_name_only_what_differs() {
        let day = |m, d| date(2026, m, d);
        let cases = [
            (day(12, 3), day(12, 3), "3 Ara 2026", "Dec 3, 2026"),
            (day(12, 3), day(12, 12), "3–12 Ara 2026", "Dec 3–12, 2026"),
            (
                day(11, 28),
                day(12, 12),
                "28 Kas – 12 Ara 2026",
                "Nov 28 – Dec 12, 2026",
            ),
            (
                date(2025, 12, 30),
                day(1, 2),
                "30 Ara 2025 – 2 Oca 2026",
                "Dec 30, 2025 – Jan 2, 2026",
            ),
        ];
        for (from, to, tr, en) in cases {
            assert_eq!(Names::new(&Texts::new("tr")).span(from, to), tr);
            assert_eq!(Names::new(&Texts::new("en")).span(from, to), en);
        }
    }

    #[test]
    fn grid_starts_on_monday_and_disables_the_future() {
        let cells = grid(date(2026, 12, 16), Some(date(2026, 12, 16)));
        assert_eq!(cells.len(), 42);
        assert_eq!(cells[0].date, date(2026, 11, 30));
        assert!(!cells[0].in_month);
        assert!(cells.iter().any(|c| c.date == date(2026, 12, 16) && c.enabled));
        assert!(cells.iter().any(|c| c.date == date(2026, 12, 17) && !c.enabled));
        assert_eq!(shift_month(date(2026, 12, 16), 1), date(2027, 1, 1));
    }
}
