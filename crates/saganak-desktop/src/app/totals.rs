//! The speed of everything together, kept for the graph shown while no download is chosen.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use saganak_domain::format;
use slint::ComponentHandle;

use super::Presenter;
use crate::{AppWindow, TotalState};

const SAMPLES: usize = 120;

#[derive(Default)]
pub struct Totals {
    at: Option<Instant>,
    speeds: VecDeque<(u64, u64)>,
}

impl Totals {
    /// Keeps at most one sample a second.
    pub fn push(&mut self, now: Instant, down: u64, up: u64) {
        if self.at.is_some_and(|at| now - at < Duration::from_millis(900)) {
            return;
        }
        self.at = Some(now);
        self.speeds.push_back((down, up));
        if self.speeds.len() > SAMPLES {
            self.speeds.pop_front();
        }
    }
}

impl Presenter {
    pub(super) fn show_totals(&self, w: &AppWindow) {
        let totals = self.totals.borrow();
        let (down, up) = totals.speeds.back().copied().unwrap_or_default();
        let top = totals.speeds.iter().map(|s| s.0).max().unwrap_or(0).max(1);
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let history: Vec<f32> = totals.speeds.iter().map(|s| (s.0 as f64 / top as f64) as f32).collect();
        let st = w.global::<TotalState>();
        self.with_formats(|f| {
            let speed = |v| format::speed(v, f.bits, f.decimal);
            st.set_down(speed(down).into());
            st.set_up(if up > 0 { speed(up) } else { String::new() }.into());
        });
        st.set_path(crate::detail::graph_path(&history).into());
        st.set_points(i32::try_from(history.len()).unwrap_or(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_two_minutes_second_by_second() {
        let start = Instant::now();
        let mut totals = Totals::default();
        for i in 0..121 {
            totals.push(start + Duration::from_secs(i), i, 0);
            totals.push(start + Duration::from_secs(i) + Duration::from_millis(500), 9_999, 0);
        }
        assert_eq!(totals.speeds.len(), 120);
        assert_eq!(totals.speeds.front(), Some(&(1, 0)));
        assert_eq!(totals.speeds.back(), Some(&(120, 0)));
    }
}
