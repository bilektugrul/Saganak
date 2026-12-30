//! The statistics window: loads the report for the chosen period and the day picker.

use std::cell::RefCell;
use std::rc::Rc;

use jiff::ToSpan;
use jiff::civil::Date;
use saganak_domain::format;
use saganak_domain::stats::{DEVICES, StatsPeriod, StatsReport};
use saganak_i18n::texts;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::own_window::{self, Follows, Made, follow, let_go, own};
use super::{Presenter, later};
use crate::calendar::{self, Names};
use crate::list::Formats;
use crate::stats_view::{self, PERIODS};
use crate::{ChartBar, DayCell, RankRow, StatsState, StatsWindow};

struct Page {
    period: StatsPeriod,
    /// The first and last day picked in the open calendar.
    chosen: Option<(Date, Option<Date>)>,
    /// The day the arrow keys are on.
    cursor: Date,
    grid: Vec<calendar::Cell>,
    /// The id and name of the largest and the fastest file shown.
    records: [Option<(i64, String)>; 2],
    /// The file the open question is about.
    removing: i64,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page {
        period: StatsPeriod::Week,
        chosen: None,
        cursor: calendar::today(),
        grid: Vec::new(),
        records: [None, None],
        removing: 0,
    });
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn chart(bars: Vec<stats_view::Bar>) -> ModelRc<ChartBar> {
    model(
        bars.into_iter()
            .map(|b| ChartBar {
                height: b.height,
                label: b.label.into(),
                detail: b.detail.into(),
            })
            .collect(),
    )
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

/// What a server is called; the files from paired devices count as one.
fn domain(name: String) -> String {
    if name == DEVICES {
        texts().get("stats_devices", &[])
    } else {
        name
    }
}

fn picked(period: StatsPeriod) -> Option<(Date, Date)> {
    match period {
        StatsPeriod::Days { from, to } => Some((from, to)),
        _ => None,
    }
}

impl Made for StatsWindow {
    fn make(p: &Rc<Presenter>) -> Option<Self> {
        let w = Self::new().ok()?;
        p.connect_stats_window(&w);
        let period = PAGE.with_borrow(|p| p.period);
        let s = w.global::<StatsState>();
        s.set_period(stats_view::period_index(period));
        if let Some((from, to)) = picked(period) {
            s.set_day_label(Names::new(&texts()).span(from, to).into());
        }
        Some(w)
    }
}

impl Follows for StatsWindow {
    fn renew(&self, p: &Presenter) {
        p.refresh_stats();
    }

    fn leave_questions(&self) {
        self.invoke_leave_questions();
    }
}

impl Presenter {
    pub(super) fn open_stats(self: &Rc<Self>) {
        self.show_own::<StatsWindow>(true);
    }

    #[allow(clippy::unused_self)]
    fn close_stats(&self) {
        let Some(w) = own::<StatsWindow>() else { return };
        let_go(w);
        PAGE.with_borrow_mut(|p| {
            p.chosen = None;
            p.grid.clear();
            p.records = [None, None];
        });
    }

    pub(super) fn dress_stats_window(&self, w: &StatsWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
        let s = w.global::<StatsState>();
        s.set_recording(self.settings.borrow().stats_record);
        if s.get_picking() {
            self.show_calendar();
        }
    }

    fn connect_stats_window(self: &Rc<Self>, w: &StatsWindow) {
        crate::menu_keys::install(&w.global());
        follow(w);
        Self::connect_stats(&w.global(), &self.on());
        w.on_window_key(|action| super::with_presenter(|p| p.window_key(&action)));
        w.on_cancelled(|| super::with_presenter(|p| p.close_stats()));
        w.window().on_close_requested(|| {
            later(|p| p.close_stats());
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// Reloads the report while somebody can see the window.
    pub(super) fn refresh_stats(&self) {
        if own_window::unseen::<StatsWindow>() {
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
        let Some(w) = own::<StatsWindow>() else { return };
        if report.period != PAGE.with_borrow(|p| p.period) {
            return;
        }
        PAGE.with_borrow_mut(|p| {
            p.records = [&report.largest, &report.fastest].map(|f| f.as_ref().map(|f| (f.id, f.name.clone())));
        });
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
        let names = Names::new(&texts());
        fill(
            &w.global::<StatsState>(),
            report,
            &formats,
            &names,
            picked(report.period).map(|(from, to)| names.span(from, to)),
        );
    }

    pub(super) fn stats_period_picked(&self, index: i32) {
        let Some(period) = usize::try_from(index).ok().and_then(|i| PERIODS.get(i).copied()) else {
            return;
        };
        PAGE.with_borrow_mut(|p| p.period = period);
        if let Some(w) = own::<StatsWindow>() {
            let s = w.global::<StatsState>();
            s.set_period(index);
            s.set_selected_bar(-1);
            s.set_loaded(false);
        }
        self.refresh_stats();
    }

    pub(super) fn stats_pick_dates(&self) {
        PAGE.with_borrow_mut(|p| {
            let shown = picked(p.period);
            p.chosen = shown.map(|(from, to)| (from, Some(to)));
            p.cursor = shown.map_or_else(calendar::today, |(_, to)| to);
        });
        self.show_calendar();
        if let Some(w) = own::<StatsWindow>() {
            w.global::<StatsState>().set_picking(true);
        }
    }

    /// Moves the calendar by months, no further than the current one.
    pub(super) fn stats_month_shift(&self, by: i32) {
        PAGE.with_borrow_mut(|p| p.cursor = p.cursor.saturating_add(by.months()).min(calendar::today()));
        self.show_calendar();
    }

    pub(super) fn stats_move_cursor(&self, days: i32) {
        PAGE.with_borrow_mut(|p| p.cursor = p.cursor.saturating_add(days.days()).min(calendar::today()));
        self.show_calendar();
    }

    #[allow(clippy::unused_self)]
    fn show_calendar(&self) {
        let Some(w) = own::<StatsWindow>() else { return };
        let names = Names::new(&texts());
        PAGE.with_borrow_mut(|p| {
            p.grid = calendar::grid(p.cursor, Some(calendar::today()));
            fill_calendar(&w.global::<StatsState>(), &names, &p.grid, p.chosen, p.cursor);
        });
    }

    pub(super) fn stats_day_picked(&self, index: i32) {
        PAGE.with_borrow_mut(|p| {
            let cell = usize::try_from(index).ok().and_then(|i| p.grid.get(i));
            if let Some(date) = cell.filter(|c| c.enabled).map(|c| c.date) {
                p.chosen = Some(calendar::pick_range(p.chosen, date));
                p.cursor = date;
            }
        });
        self.show_calendar();
    }

    pub(super) fn stats_show_days(&self) {
        let Some((from, to)) = PAGE.with_borrow(|p| p.chosen) else {
            return;
        };
        let to = to.unwrap_or(from);
        let period = StatsPeriod::Days { from, to };
        PAGE.with_borrow_mut(|p| p.period = period);
        if let Some(w) = own::<StatsWindow>() {
            let s = w.global::<StatsState>();
            s.set_picking(false);
            s.set_period(stats_view::period_index(period));
            s.set_day_label(Names::new(&texts()).span(from, to).into());
            s.set_selected_bar(-1);
            s.set_loaded(false);
        }
        self.refresh_stats();
    }

    /// Asks about taking out the largest (0) or the fastest (1) file.
    #[allow(clippy::unused_self)]
    pub(super) fn stats_ask_remove(&self, record: i32) {
        let Some(w) = own::<StatsWindow>() else { return };
        PAGE.with_borrow_mut(|p| {
            let shown = usize::try_from(record).ok().and_then(|i| p.records.get(i)?.clone());
            if let Some((id, name)) = shown {
                p.removing = id;
                let s = w.global::<StatsState>();
                s.set_remove_name(name.into());
                s.set_confirm_remove(true);
            }
        });
    }

    pub(super) fn stats_remove(&self) {
        let id = PAGE.with_borrow(|p| p.removing);
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            service.stats().delete_file(id);
            later(|p| p.refresh_stats());
        });
    }

    pub(super) fn stats_clear(&self) {
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            service.stats().clear();
            later(|p| p.refresh_stats());
        });
    }
}

/// Draws the month `cursor` is in, with the days picked so far.
pub fn fill_calendar(
    s: &StatsState<'_>,
    names: &Names,
    grid: &[calendar::Cell],
    chosen: Option<(Date, Option<Date>)>,
    cursor: Date,
) {
    let today = calendar::today();
    let (from, to) = chosen.map_or((None, None), |(from, to)| (Some(from), Some(to.unwrap_or(from))));
    let place = grid.iter().position(|c| c.date == cursor);
    s.set_month_title(names.month_year(cursor).into());
    s.set_weekdays(model(
        names.weekday_headers().into_iter().map(SharedString::from).collect(),
    ));
    s.set_cells(model(
        grid.iter()
            .map(|c| {
                let day = Some(c.date);
                DayCell {
                    day: i32::from(c.day),
                    in_month: c.in_month,
                    enabled: c.enabled,
                    selected: chosen.is_some() && (day == from || day == to),
                    band_left: from < day && day <= to,
                    band_right: chosen.is_some() && from <= day && day < to,
                    today: c.date == today,
                }
            })
            .collect(),
    ));
    s.set_cursor(place.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1));
    s.set_can_show(chosen.is_some());
    s.set_picked_label(match chosen {
        None => SharedString::default(),
        Some((from, None)) => format!("{} – …", names.medium(from)).into(),
        Some((from, Some(to))) => names.span(from, to).into(),
    });
    s.set_picked_days(match chosen {
        Some((from, Some(to))) => from.until(to).map_or(0, |s| s.get_days()) + 1,
        _ => 0,
    });
}

/// Puts a report into the properties of the statistics.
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
    s.set_bars(chart(v.bars));
    s.set_chart_peak(v.chart_peak.into());
    s.set_upload_bars(chart(v.upload_bars));
    s.set_upload_peak(v.upload_peak.into());
    if r.uploaded == 0 {
        s.set_show_uploads(false);
    }
    let domains = v.domains.into_iter().map(|r| stats_view::Rank {
        title: domain(r.title),
        ..r
    });
    s.set_domains(ranks(domains.collect()));
    s.set_categories(ranks(v.categories));
    s.set_has_largest(v.largest.is_some());
    if let Some(x) = v.largest {
        s.set_largest_name(x.name.into());
        s.set_largest_domain(domain(x.domain).into());
        s.set_largest_value(x.value.into());
    }
    s.set_has_fastest(v.fastest.is_some());
    if let Some(x) = v.fastest {
        s.set_fastest_name(x.name.into());
        s.set_fastest_domain(domain(x.domain).into());
        s.set_fastest_value(x.value.into());
    }
    s.set_all_bytes(v.all_bytes.into());
    s.set_all_uploaded(v.all_uploaded.into());
    s.set_all_ratio(v.all_ratio.into());
    s.set_all_files(v.all_files.into());
    s.set_since(v.since.into());
}

/// Reloads the open statistics whenever new traffic is written.
pub fn watch(presenter: &Rc<Presenter>) {
    let mut version = presenter.service.stats().version();
    presenter.rt.spawn(async move {
        while version.changed().await.is_ok() {
            later(|p| p.refresh_stats());
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}
