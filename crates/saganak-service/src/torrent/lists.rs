//! Lists torrents use that are downloaded from an address the user gives, and when to look at them again.

use std::sync::{Arc, Weak};
use std::time::Duration;

use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::request::RequestOptions;
use saganak_domain::settings::Settings;

use crate::service::Inner;

const LOOK_EVERY: Duration = Duration::from_secs(60);
/// An address counts as typed once it hasn't changed for this long.
const TYPED: Duration = Duration::from_millis(1500);
const BLOCKED_EVERY: Duration = Duration::from_secs(60 * 60);
pub const RETRY_MS: i64 = 60 * 60 * 1000;
pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;

pub(super) fn watch_lists(inner: Weak<Inner>) {
    tokio::spawn(async move {
        let mut told = (tokio::time::Instant::now(), 0);
        loop {
            let Some(service) = inner.upgrade() else { break };
            if service.ip_filter_due() {
                service.refresh_ip_filter().await;
            }
            if service.public_trackers_due() {
                service.refresh_public_trackers().await;
            }
            if told.0.elapsed() >= BLOCKED_EVERY {
                let blocked = service.torrent.engine().map_or(0, |e| e.status().borrow().blocked);
                service.tell_blocked(blocked.checked_sub(told.1).unwrap_or(blocked));
                told = (tokio::time::Instant::now(), blocked);
            }
            drop(service);
            tokio::time::sleep(LOOK_EVERY).await;
        }
    });
}

impl Inner {
    /// The lists after their settings changed. An address is asked only once nobody types in it any more.
    pub(super) fn lists_changed(self: &Arc<Self>, before: &Settings, after: &Settings) {
        let filter = super::ipfilter::source(before) != super::ipfilter::source(after);
        let turned_on = after.torrent_public_trackers && !before.torrent_public_trackers;
        let retyped = before.torrent_public_trackers_url != after.torrent_public_trackers_url;
        let trackers = turned_on || (after.torrent_public_trackers && retyped);
        if !filter && !trackers {
            return;
        }
        let typing = retyped || before.torrent_ip_filter_url != after.torrent_ip_filter_url;
        let addresses = |s: &Settings| (s.torrent_ip_filter_url.clone(), s.torrent_public_trackers_url.clone());
        let (inner, asked) = (Arc::clone(self), addresses(after));
        tokio::spawn(async move {
            if typing {
                tokio::time::sleep(TYPED).await;
                if addresses(&inner.settings()) != asked {
                    return;
                }
            }
            if filter {
                inner.refresh_ip_filter().await;
            }
            if trackers {
                inner.refresh_public_trackers().await;
            }
        });
    }

    fn tell_blocked(&self, count: u64) {
        if count > 0 {
            self.log.say(
                LogLevel::Info,
                LogCategory::Torrent,
                None,
                "log_torrent_blocked",
                &[&count],
                None,
            );
        }
    }

    /// What a web address holds, as long as it isn't larger than `most` bytes.
    pub(super) async fn fetch_list(&self, url: &str, most: usize) -> Result<Vec<u8>, String> {
        if !url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
            return Err(self.log.text("torrent_list_bad_address", &[]));
        }
        let client = self.client();
        let mut response = client
            .send(client.get(url, &RequestOptions::default(), None))
            .await
            .map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status().as_u16()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > most {
                return Err(self.log.text("torrent_list_too_large", &[]));
            }
        }
        Ok(bytes)
    }
}
