//! The widths somebody gave the columns of the small tables, shown in every window that has one of them.

use std::cell::RefCell;
use std::collections::BTreeMap;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::own_window::own;
use super::{Presenter, with_presenter};
use crate::{ColumnWidths, RequestsWindow, TableColumn};

const MIN: f32 = 40.0;

/// By table; 0 for a column with the width it comes with.
pub type Widths = BTreeMap<String, Vec<f32>>;

type Save = Box<dyn Fn(&Widths)>;

#[derive(Default)]
struct Kept {
    widths: Widths,
    save: Option<Save>,
}

thread_local! {
    static KEPT: RefCell<Kept> = RefCell::default();
}

/// Takes the widths of the last run, and what keeps new ones for the next.
pub fn keep(widths: Widths, save: impl Fn(&Widths) + 'static) {
    KEPT.set(Kept {
        widths,
        save: Some(Box::new(save)),
    });
}

/// Gives a column a width. The others somebody changed keep what they show now, which is less in a narrow window.
fn resize(widths: &mut Widths, table: &str, shown: &[f32], column: usize, width: f32) {
    if column >= shown.len() {
        return;
    }
    let kept = widths.entry(table.to_owned()).or_default();
    kept.resize(shown.len(), 0.0);
    for (kept, shown) in kept.iter_mut().zip(shown) {
        if *kept > 0.0 && *shown > 0.0 {
            *kept = *shown;
        }
    }
    kept[column] = width.max(MIN);
}

fn reset(widths: &mut Widths, table: &str, column: usize) {
    if let Some(kept) = widths.get_mut(table).and_then(|t| t.get_mut(column)) {
        *kept = 0.0;
    }
}

/// Gives a table the widths it comes with.
pub(super) fn forget(table: &str) {
    KEPT.with_borrow_mut(|k| k.widths.remove(table));
    with_presenter(|p| p.paint_widths());
    save();
}

fn save() {
    KEPT.with_borrow(|k| {
        if let Some(save) = &k.save {
            save(&k.widths);
        }
    });
}

fn paint(st: &ColumnWidths<'_>) {
    KEPT.with_borrow(|k| {
        let of = |table: &str| ModelRc::new(VecModel::from(k.widths.get(table).cloned().unwrap_or_default()));
        st.set_files(of("files"));
        st.set_trackers(of("trackers"));
        st.set_peers(of("peers"));
        st.set_parts(of("parts"));
        st.set_sources(of("sources"));
        st.set_requests(of("requests"));
    });
}

/// Shows the widths in a new window and follows the changes made in it.
pub(super) fn install(st: &ColumnWidths<'_>) {
    paint(st);
    st.on_resized(
        |table: SharedString, columns: ModelRc<TableColumn>, column: i32, width: f32| {
            let shown: Vec<f32> = columns.iter().map(|c| c.width).collect();
            let Ok(column) = usize::try_from(column) else { return };
            KEPT.with_borrow_mut(|k| resize(&mut k.widths, &table, &shown, column, width));
            with_presenter(|p| p.paint_widths());
        },
    );
    st.on_reset(|table: SharedString, column: i32| {
        let Ok(column) = usize::try_from(column) else { return };
        KEPT.with_borrow_mut(|k| reset(&mut k.widths, &table, column));
        with_presenter(|p| p.paint_widths());
        save();
    });
    st.on_done(save);
}

impl Presenter {
    fn paint_widths(&self) {
        if let Some(w) = self.window() {
            paint(&w.global());
        }
        if let Some(w) = self.adding.window() {
            paint(&w.global());
        }
        if let Some(w) = own::<RequestsWindow>() {
            paint(&w.global());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(widths: &Widths) -> String {
        format!("{:?}", widths["files"])
    }

    #[test]
    fn a_column_keeps_its_width_and_the_untouched_ones_stay_free() {
        let mut widths = Widths::new();
        resize(&mut widths, "files", &[500.0, 84.0, 170.0, 120.0], 1, 130.0);
        assert_eq!(kept(&widths), "[0.0, 130.0, 0.0, 0.0]");
        resize(&mut widths, "files", &[454.0, 130.0, 170.0, 120.0], 3, 10.0);
        assert_eq!(kept(&widths), "[0.0, 130.0, 0.0, 40.0]");
        reset(&mut widths, "files", 1);
        assert_eq!(kept(&widths), "[0.0, 0.0, 0.0, 40.0]");
    }

    #[test]
    fn a_change_in_a_narrow_window_starts_from_what_it_shows() {
        let mut widths = Widths::from([("files".to_owned(), vec![0.0, 200.0, 300.0, 0.0])]);
        // The third column doesn't show in the add window.
        resize(&mut widths, "files", &[80.0, 100.0, 0.0, 60.0], 3, 50.0);
        assert_eq!(kept(&widths), "[0.0, 100.0, 300.0, 50.0]");
    }

    #[test]
    fn a_column_or_table_that_is_not_there_changes_nothing() {
        let mut widths = Widths::new();
        resize(&mut widths, "files", &[500.0, 84.0], 2, 130.0);
        reset(&mut widths, "files", 0);
        assert!(widths.is_empty());
    }
}
