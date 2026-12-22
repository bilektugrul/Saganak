//! The question whether finished torrents are shared.

use saganak_domain::download::DownloadId;
use saganak_domain::format;
use saganak_domain::torrent::ShareLimits;
use saganak_service::torrent::ShareAnswer;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::Presenter;
use crate::ShareAskState;
use crate::list::Formats;

const NAMES: usize = 3;

/// Without a trailing "0h", which a chosen limit doesn't need.
fn whole_time(minutes: u32, f: &Formats<'_>) -> String {
    match minutes {
        m if m > 0 && m.is_multiple_of(1440) => format!("{}{}", m / 1440, f.units.day),
        m if m > 0 && m.is_multiple_of(60) => format!("{}{}", m / 60, f.units.hour),
        m => format::duration(u64::from(m) * 60, f.units),
    }
}

/// The ratio and time in the question; empty when the limits can't be told in one line.
fn limit_texts(l: &ShareLimits, f: &Formats<'_>) -> (String, String) {
    let several = l.ratio_percent.is_some() && l.seeding_minutes.is_some();
    if l.inactive_minutes.is_some() || l.other_seeds.is_some() || (l.match_all && several) {
        return Default::default();
    }
    let ratio = l
        .ratio_percent
        .map_or_default(|p| format!("{}{}{:02}", p / 100, f.decimal, p % 100));
    let time = l.seeding_minutes.map_or_default(|m| whole_time(m, f));
    (ratio, time)
}

impl Presenter {
    /// Asks about all of these at once; a question already open takes the new ones in.
    pub(super) fn ask_to_share(&self, ids: &[DownloadId]) {
        let Some(w) = self.window().filter(|_| !ids.is_empty()) else {
            return;
        };
        let names: Vec<SharedString> = {
            let s = self.state.borrow();
            let waiting = s.items.iter().filter(|d| ids.contains(&d.id));
            waiting.take(NAMES).map(|d| d.file_name.as_str().into()).collect()
        };
        let limits = self.settings.borrow().torrent_share_limits;
        let (ratio, time) = self.with_formats(|f| limit_texts(&limits, f));
        let st = w.global::<ShareAskState>();
        let count = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
        st.set_count(count(ids.len()));
        st.set_more(count(ids.len().saturating_sub(names.len())));
        st.set_names(ModelRc::new(VecModel::from(names)));
        st.set_ratio(ratio.into());
        st.set_time(time.into());
        if !st.get_open() {
            st.set_remember(false);
            st.set_open(true);
        }
    }

    pub(super) fn answer_share(&self, index: i32) {
        let answer = match index {
            0 => ShareAnswer::Limits,
            1 => ShareAnswer::Always,
            _ => ShareAnswer::Never,
        };
        let Some(w) = self.window() else { return };
        let st = w.global::<ShareAskState>();
        st.set_open(false);
        self.service
            .answer_share(&self.service.share_asks(), answer, st.get_remember());
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::format::DurationUnits;

    use super::*;

    #[test]
    fn limits_that_fit_in_a_line() {
        let f = Formats {
            decimal: ',',
            bits: false,
            units: DurationUnits {
                day: "g",
                hour: "sa",
                minute: "dk",
                second: "sn",
            },
        };
        let limits = |ratio, minutes, match_all| ShareLimits {
            ratio_percent: ratio,
            seeding_minutes: minutes,
            match_all,
            ..ShareLimits::default()
        };
        let (ratio, time) = limit_texts(&limits(Some(105), Some(90), false), &f);
        assert_eq!(ratio, "1,05");
        assert_eq!(time, format::duration(5400, f.units));
        assert_eq!(whole_time(1440, &f), "1g");
        assert_eq!(whole_time(120, &f), "2sa");
        assert_eq!(limit_texts(&limits(Some(100), Some(90), true), &f), Default::default());
        assert_eq!(limit_texts(&limits(Some(200), None, true), &f).0, "2,00");
    }
}
