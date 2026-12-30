//! The bar under the window: how much is going on, the speed of everything and its limit, and the menu entries that
//! come from the tray's.

use std::time::Instant;

use saganak_domain::format;
use saganak_domain::queues::WhenDone;
use saganak_i18n::texts;

use super::{Presenter, keep_rows, tray_actions};
use crate::tray_menu::{DONE_KEYS, LIMITS_KB};
use crate::{AppWindow, MenuEntry};

impl Presenter {
    /// How many downloads, how many run and are shared, and the speed of all of them; the tray icon says the same.
    pub(super) fn paint_status_line(&self) {
        let Some(w) = self.window() else { return };
        let (count, mixed, running, sharing, sending, speed, up) = {
            let s = self.state.borrow();
            let [count, active, ..] = s.counts.status;
            #[cfg(not(feature = "torrent"))]
            let (speed, up) = (s.live.values().map(|l| l.speed).sum::<u64>(), 0);
            #[cfg(feature = "torrent")]
            let (speed, up) = {
                let files = s.live.iter().filter(|(id, _)| !s.torrents.contains_key(id));
                let speed: u64 = files.map(|(_, l)| l.speed).sum();
                let (down, up) = super::torrent_list::totals(&s);
                (speed + down, up)
            };
            let sharing = s.counts.sharing;
            let up = up + s.sending.values().map(|g| g.speed).sum::<u64>();
            (
                count,
                s.counts.sent > 0,
                active.saturating_sub(sharing + s.counts.sending),
                sharing,
                s.sending.len(),
                speed,
                up,
            )
        };
        self.totals.borrow_mut().push(Instant::now(), speed, up);
        let t = texts();
        let (decimal, bits, _) = self.formats();
        let part = |n: usize, key: &str| if n > 0 { t.get(key, &[&n]) } else { String::new() };
        let count = t.get(if mixed { "status_items" } else { "status_downloads" }, &[&count]);
        let running = part(running, "status_active");
        let sharing = part(sharing, "status_sharing");
        let (down, upload) = (format::speed(speed, bits, decimal), format::speed(up, bits, decimal));
        let mut tip = vec![count.clone(), running.clone(), sharing.clone()];
        if speed > 0 {
            tip.push(down.clone());
        }
        if up > 0 {
            tip.push(format!("↑ {upload}"));
        }
        tip.retain(|p| !p.is_empty());
        tray_actions::paint_tray_tooltip(&tip.join(" · "));
        w.set_status_count(count.into());
        w.set_status_active(running.into());
        w.set_status_sharing(sharing.into());
        w.set_status_sending(i32::try_from(sending).unwrap_or(i32::MAX));
        w.set_status_down(down.into());
        w.set_status_up(upload.into());
        #[cfg(feature = "torrent")]
        self.paint_engine_line(&w);
    }

    pub(super) fn paint_limits(&self, w: &AppWindow) {
        let (decimal, bits, _) = self.formats();
        paint_limits(w, self.settings.borrow().global_speed_limit, bits, decimal);
    }

    pub(super) fn paint_when_done(&self, w: &AppWindow) {
        paint_when_done(w, self.service.when_done());
    }
}

/// The limit for all downloads and the ones to choose from; one typed in the settings is none of them.
pub fn paint_limits(w: &AppWindow, now: u64, bits: bool, decimal: char) {
    let t = texts();
    w.set_limit_text(if now == 0 {
        t.get("status_no_limit", &[]).into()
    } else {
        t.get("status_limit", &[&format::speed(now, bits, decimal)]).into()
    });
    let limits = LIMITS_KB.iter().map(|kb| MenuEntry {
        id: kb.to_string().into(),
        text: if *kb == 0 {
            t.get("tray_no_limit", &[]).into()
        } else {
            format::speed(kb * 1024, bits, decimal).into()
        },
        check: if kb * 1024 == now { 4 } else { 3 },
        ..MenuEntry::default()
    });
    let others = [
        MenuEntry {
            separator: true,
            ..MenuEntry::default()
        },
        MenuEntry {
            id: "settings".into(),
            text: t.get("status_speed_settings", &[]).into(),
            ..MenuEntry::default()
        },
    ];
    let entries = limits.chain(others).collect();
    keep_rows(&w.get_limit_entries(), entries, |m| w.set_limit_entries(m));
}

/// What happens once every download has finished, as the tray's menu offers it.
pub fn paint_when_done(w: &AppWindow, now: WhenDone) {
    let t = texts();
    w.set_when_done_text(t.get("tray_when_done", &[]).into());
    let entries = WhenDone::ALL
        .iter()
        .zip(DONE_KEYS)
        .enumerate()
        .map(|(i, (action, key))| MenuEntry {
            id: format!("done-{i}").into(),
            text: t.get(&format!("tray_done_{key}"), &[]).into(),
            check: if *action == now { 4 } else { 3 },
            ..MenuEntry::default()
        })
        .collect();
    keep_rows(&w.get_when_done_entries(), entries, |m| w.set_when_done_entries(m));
}
