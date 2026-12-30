//! Our addresses as the internet sees them, for the bar under the window; asked now and then while the window is seen.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use saganak_i18n::texts;
use slint::SharedString;

use super::{Presenter, desktop, later};

const FRESH: Duration = Duration::from_mins(10);
const RETRY: Duration = Duration::from_mins(1);

#[derive(Default)]
pub(super) struct External {
    next: Option<Instant>,
    /// Goes up when the network changes; an answer to an earlier question no longer counts.
    round: u64,
    asking: bool,
}

impl Presenter {
    pub(super) fn look_outside(&self) {
        if !desktop::visible() {
            return;
        }
        let round = {
            let mut external = self.external.borrow_mut();
            if external.asking || external.next.is_some_and(|next| Instant::now() < next) {
                return;
            }
            external.asking = true;
            external.round
        };
        let service = self.service.clone();
        self.rt.spawn(async move {
            let ips = service.external_ips().await;
            later(move |p| p.heard_outside(round, &ips));
        });
    }

    fn heard_outside(&self, round: u64, ips: &[IpAddr]) {
        {
            let mut external = self.external.borrow_mut();
            if external.round != round {
                return;
            }
            external.asking = false;
            external.next = Some(Instant::now() + if ips.is_empty() { RETRY } else { FRESH });
        }
        if !ips.is_empty() {
            self.paint_external_ip(ips);
        }
    }

    pub(super) fn forget_external_ip(&self) {
        {
            let mut external = self.external.borrow_mut();
            external.round += 1;
            external.asking = false;
            external.next = None;
        }
        self.paint_external_ip(&[]);
        self.look_outside();
    }

    fn paint_external_ip(&self, ips: &[IpAddr]) {
        let Some(w) = self.window() else { return };
        let ips: Vec<String> = ips.iter().map(ToString::to_string).collect();
        let say = |ips: &[String]| match ips {
            [] => SharedString::new(),
            ips => texts().get("status_external_ip", &[&ips.join(", ")]).into(),
        };
        w.set_external_ip(say(&ips[..ips.len().min(1)]));
        w.set_external_ips(say(&ips));
    }
}
