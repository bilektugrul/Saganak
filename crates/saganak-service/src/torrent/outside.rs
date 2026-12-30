//! Learns our addresses from the DHT too, as many trackers don't tell them.

use std::sync::{Arc, Weak};
use std::time::Duration;

use saganak_torrent::outside;
use tokio::time::Instant;

use crate::service::Inner;

const LOOK_EVERY: Duration = Duration::from_secs(10);
const FRESH: Duration = Duration::from_mins(30);
const RETRY: Duration = Duration::from_mins(2);

pub(super) fn watch_outside(inner: Weak<Inner>) {
    // Android doesn't show them.
    if cfg!(target_os = "android") {
        return;
    }
    tokio::spawn(async move {
        let mut last = None;
        let mut next = Instant::now();
        loop {
            let Some(service) = inner.upgrade() else { break };
            let relay = service.torrent.relay.get().map(Arc::clone);
            let router = service.platform.router().mapper;
            let ipv6 = service.outside_kinds();
            drop(service);
            if let Some(relay) = relay {
                if last.replace(router).is_some_and(|before| before != router) {
                    relay.forget_us();
                    next = Instant::now();
                }
                if let Some(ipv6) = ipv6.filter(|_| Instant::now() >= next) {
                    let found = outside::addresses(ipv6).await;
                    next = Instant::now() + if found.is_empty() { RETRY } else { FRESH };
                    for ip in found {
                        relay.saw_us_as(ip);
                    }
                }
            }
            tokio::time::sleep(LOOK_EVERY).await;
        }
    });
}

impl Inner {
    /// Whether to ask for an IPv6 address as well; `None` while nothing may be asked beside the torrents' own way out.
    fn outside_kinds(&self) -> Option<bool> {
        let settings = self.settings();
        let status = self.torrent.engine()?.status().borrow().clone();
        let direct = !settings.torrent_anonymous && !self.torrents_proxied() && self.torrent_device().is_none();
        (status.running && status.dht_nodes > 0 && direct).then_some(!settings.torrent_ipv4_only)
    }
}
