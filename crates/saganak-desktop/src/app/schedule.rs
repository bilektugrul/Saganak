//! The month grid of the schedule dialog.

use std::cell::RefCell;

use jiff::civil::Date;
use saganak_i18n::texts;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::Presenter;
use crate::calendar::{self, Cell, Names};
use crate::{AddState, DayCell};

#[derive(Default)]
struct Page {
    month: Option<Date>,
    grid: Vec<Cell>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::default();
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// The day of a `DD.MM.YYYY` text.
fn parse_day(text: &str) -> Option<Date> {
    let mut d = text.trim().split('.').map(|p| p.trim().parse::<i32>().ok());
    let (day, month, year) = (d.next()??, d.next()??, d.next()??);
    Date::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
    )
    .ok()
}

impl Presenter {
    /// Opens the dialog on the month of the date it shows.
    pub(super) fn schedule_open(&self) {
        self.adding.open_schedule();
        let Some(w) = self.adding.window() else { return };
        let a = w.global::<AddState>();
        let day = parse_day(&a.get_schedule_date()).unwrap_or_else(calendar::today);
        PAGE.with_borrow_mut(|p| p.month = Some(day.first_of_month()));
        Self::paint_schedule_month(&a);
    }

    pub(super) fn schedule_month_shift(&self, by: i32) {
        let Some(w) = self.adding.window() else { return };
        let a = w.global::<AddState>();
        PAGE.with_borrow_mut(|p| p.month = p.month.map(|m| calendar::shift_month(m, by)));
        Self::paint_schedule_month(&a);
    }

    pub(super) fn schedule_day_picked(&self, index: i32) {
        let Some(w) = self.adding.window() else { return };
        let a = w.global::<AddState>();
        let Some(date) = PAGE.with_borrow(|p| usize::try_from(index).ok().and_then(|i| p.grid.get(i)).map(|c| c.date))
        else {
            return;
        };
        a.set_schedule_date(date.strftime("%d.%m.%Y").to_string().into());
        a.set_schedule_invalid(false);
        Self::paint_schedule_month(&a);
    }

    fn paint_schedule_month(a: &AddState<'_>) {
        let names = Names::new(&texts());
        let today = calendar::today();
        let picked = parse_day(&a.get_schedule_date());
        PAGE.with_borrow_mut(|p| {
            let month = p.month.unwrap_or(today);
            p.grid = calendar::grid_within(month, Some(today), None);
            a.set_schedule_month_title(names.month_year(month).into());
            a.set_schedule_weekdays(model(
                names.weekday_headers().into_iter().map(SharedString::from).collect(),
            ));
            a.set_schedule_cells(model(
                p.grid
                    .iter()
                    .map(|c| DayCell {
                        day: i32::from(c.day),
                        in_month: c.in_month,
                        enabled: c.enabled,
                        selected: picked == Some(c.date),
                        band_left: false,
                        band_right: false,
                        today: c.date == today,
                    })
                    .collect(),
            ));
        });
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn reads_the_dialog_date() {
        assert_eq!(parse_day("05.01.2027"), Some(date(2027, 1, 5)));
        assert_eq!(parse_day(" 5 . 1 . 2027 "), Some(date(2027, 1, 5)));
        assert_eq!(parse_day("31.02.2027"), None);
        assert_eq!(parse_day("tomorrow"), None);
    }

    #[test]
    fn days_before_today_cannot_be_picked() {
        let cells = calendar::grid_within(date(2027, 1, 1), Some(date(2027, 1, 10)), None);
        let jan9 = cells.iter().find(|c| c.date == date(2027, 1, 9)).unwrap();
        let jan10 = cells.iter().find(|c| c.date == date(2027, 1, 10)).unwrap();
        assert!(!jan9.enabled);
        assert!(jan10.enabled);
    }
}
