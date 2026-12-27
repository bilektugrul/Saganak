//! The statistics screen: loads the report for the chosen period and the day picker.

use std::cell::RefCell;
use std::rc::Rc;

use jiff::civil::Date;
use saganak_domain::format;
use saganak_domain::stats::{StatsPeriod, StatsReport};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{Presenter, later};
use crate::calendar::{self, Names};
use crate::list::Formats;
use crate::stats_view::{self, PERIODS};
use crate::{ChartBar, DayCell, RankRow, StatsState};

struct Page {
    period: StatsPeriod,
    month: Date,
    grid: Vec<calendar::Cell>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page {
        period: StatsPeriod::Week,
        month: calendar::today(),
        grid: Vec::new(),
    });
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn ranks(items: Vec<stats_view::Rank>) -> ModelRc<RankRow> {
    model(
        items
            .into_iter()
            .map(|r| RankRow {
                title: r.title.into(),
                value: r.value.into(),
                files: r.files,
                fraction: r.fraction,
                category: r.category,
            })
            .collect(),
    )
}

fn picked(period: StatsPeriod) -> Option<Date> {
    match period {
        StatsPeriod::Days { from, .. } => Some(from),
        _ => None,
    }
}

impl Presenter {
    /// Reloads the report when the statistics screen is open and the window isn't hidden.
    pub(super) fn refresh_stats(&self) {
        let Some(w) = self.window() else { return };
        if w.get_section() != 1 || !super::desktop::visible() {
            return;
        }
        let period = PAGE.with_borrow(|p| p.period);
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let report = service.stats().report(period);
            later(move |p| p.stats_loaded(&report));
        });
    }

    fn stats_loaded(&self, report: &StatsReport) {
        let Some(w) = self.window() else { return };
        if report.period != PAGE.with_borrow(|p| p.period) {
            return;
        }
        let (decimal, bits, u) = self.formats();
        let formats = Formats {
            decimal,
            bits,
            units: format::DurationUnits {
                day: &u[0],
                hour: &u[1],
                minute: &u[2],
                second: &u[3],
            },
        };
        let names = Names::new(&self.texts);
        fill(
            &w.global::<StatsState>(),
            report,
            &formats,
            &names,
            picked(report.period).map(|d| names.medium(d)),
        );
    }

    pub(super) fn stats_period_picked(&self, index: i32) {
        let Some(period) = usize::try_from(index).ok().and_then(|i| PERIODS.get(i).copied()) else {
            return;
        };
        PAGE.with_borrow_mut(|p| p.period = period);
        if let Some(w) = self.window() {
            let s = w.global::<StatsState>();
            s.set_period(index);
            s.set_selected_bar(-1);
            s.set_loaded(false);
        }
        self.refresh_stats();
    }

    pub(super) fn stats_pick_day(&self) {
        PAGE.with_borrow_mut(|p| p.month = picked(p.period).unwrap_or_else(calendar::today));
        self.show_calendar();
        if let Some(w) = self.window() {
            w.global::<StatsState>().set_picking(true);
        }
    }

    pub(super) fn stats_month_shift(&self, by: i32) {
        PAGE.with_borrow_mut(|p| p.month = calendar::shift_month(p.month, by));
        self.show_calendar();
    }

    fn show_calendar(&self) {
        let Some(w) = self.window() else { return };
        let s = w.global::<StatsState>();
        let names = Names::new(&self.texts);
        let today = calendar::today();
        PAGE.with_borrow_mut(|p| {
            p.grid = calendar::grid(p.month, Some(today));
            s.set_month_title(names.month_year(p.month).into());
            s.set_weekdays(model(
                names.weekday_headers().into_iter().map(SharedString::from).collect(),
            ));
            s.set_cells(model(
                p.grid
                    .iter()
                    .map(|c| DayCell {
                        day: i32::from(c.day),
                        in_month: c.in_month,
                        enabled: c.enabled,
                        selected: picked(p.period) == Some(c.date),
                        today: c.date == today,
                    })
                    .collect(),
            ));
        });
    }

    pub(super) fn stats_day_picked(&self, index: i32) {
        let Some(date) = PAGE.with_borrow(|p| usize::try_from(index).ok().and_then(|i| p.grid.get(i)).map(|c| c.date))
        else {
            return;
        };
        let period = StatsPeriod::Days { from: date, to: date };
        PAGE.with_borrow_mut(|p| p.period = period);
        if let Some(w) = self.window() {
            let s = w.global::<StatsState>();
            s.set_picking(false);
            s.set_period(stats_view::period_index(period));
            s.set_day_label(Names::new(&self.texts).medium(date).into());
            s.set_selected_bar(-1);
            s.set_loaded(false);
        }
        self.refresh_stats();
    }

    pub(super) fn stats_clear(&self) {
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            service.stats().clear();
            later(|p| p.refresh_stats());
        });
    }
}

/// Puts a report into the statistics screen's properties.
pub fn fill(s: &StatsState<'_>, r: &StatsReport, f: &Formats<'_>, names: &Names, day: Option<String>) {
    let v = stats_view::build(r, f, names);
    s.set_loaded(true);
    s.set_period(stats_view::period_index(r.period));
    if let Some(day) = day {
        s.set_day_label(day.into());
    }
    s.set_bytes(v.bytes.into());
    s.set_uploaded(v.uploaded.into());
    s.set_ratio(v.ratio.into());
    s.set_completed(v.completed.into());
    s.set_failed(v.failed.into());
    s.set_average(v.average.into());
    s.set_peak(v.peak.into());
    s.set_active(v.active.into());
    s.set_busiest(v.busiest.into());
    s.set_bars(model(
        v.bars
            .into_iter()
            .map(|b| ChartBar {
                height: b.height,
                label: b.label.into(),
                detail: b.detail.into(),
            })
            .collect(),
    ));
    s.set_chart_peak(v.chart_peak.into());
    s.set_domains(ranks(v.domains));
    s.set_categories(ranks(v.categories));
    s.set_has_largest(v.largest.is_some());
    if let Some(x) = v.largest {
        s.set_largest_name(x.name.into());
        s.set_largest_domain(x.domain.into());
        s.set_largest_value(x.value.into());
    }
    s.set_has_fastest(v.fastest.is_some());
    if let Some(x) = v.fastest {
        s.set_fastest_name(x.name.into());
        s.set_fastest_domain(x.domain.into());
        s.set_fastest_value(x.value.into());
    }
    s.set_all_bytes(v.all_bytes.into());
    s.set_all_uploaded(v.all_uploaded.into());
    s.set_all_files(v.all_files.into());
    s.set_since(v.since.into());
}

/// Reloads the open statistics screen whenever new traffic is written.
pub fn watch(presenter: &Rc<Presenter>) {
    let mut version = presenter.service.stats().version();
    presenter.rt.spawn(async move {
        while version.changed().await.is_ok() {
            later(|p| p.refresh_stats());
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}
