//! The user's IP block list: read from a file, an address or both. The last one that could be read stays in use until
//! a newer one can be; without any, torrents run unfiltered and the settings page says so.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::settings::Settings;
use saganak_engine::now_ms;
use saganak_store::keys;
use saganak_torrent::blocklist::{self, Ranges};
use saganak_torrent::blocklist_file::{self, ListError, MAX_BYTES};
use serde::{Deserialize, Serialize};

use super::lists::{DAY_MS, RETRY_MS};
use crate::service::{DownloadService, Inner, lock};

#[derive(Default)]
pub(crate) struct IpFilter {
    slot: Mutex<Slot>,
    /// Held while the list is read.
    reading: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Slot {
    loaded: bool,
    ranges: Option<Arc<Ranges>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IpFilterStatus {
    pub ranges: u64,
    pub bad_lines: u64,
    /// When the list in use was read, in epoch milliseconds.
    pub read_at: Option<i64>,
    /// Why the last attempt failed.
    pub error: Option<String>,
    #[serde(skip)]
    pub reading: bool,
    tried_at: i64,
    source: String,
    file_ms: Option<i64>,
}

/// Where the list comes from; empty when there is none.
pub(super) fn source(s: &Settings) -> String {
    let path = s.torrent_ip_filter_path.as_deref().unwrap_or_default().trim();
    let url = s.torrent_ip_filter_url.trim();
    if path.is_empty() && url.is_empty() {
        String::new()
    } else {
        format!("{path}\n{url}")
    }
}

fn changed_ms(path: &str) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn is_due(s: &Settings, status: &IpFilterStatus, file_ms: Option<i64>, now: i64) -> bool {
    let source = source(s);
    if source.is_empty() || source != status.source {
        return source != status.source;
    }
    let since = now.saturating_sub(status.tried_at);
    if status.error.is_some() {
        return !(0..RETRY_MS).contains(&since);
    }
    let downloaded = !s.torrent_ip_filter_url.trim().is_empty();
    let days = i64::from(s.torrent_ip_filter_days.max(1));
    file_ms != status.file_ms || (downloaded && !(0..days * DAY_MS).contains(&since))
}

fn read_copy(path: &Path) -> Option<Arc<Ranges>> {
    let bytes = std::fs::read(path).ok()?;
    blocklist_file::parse(&bytes).ok().map(|(ranges, _)| Arc::new(ranges))
}

const fn error_key(e: ListError) -> &'static str {
    match e {
        ListError::TooLarge => "torrent_list_too_large",
        ListError::Archive => "torrent_list_archive",
        ListError::Empty => "torrent_list_empty",
    }
}

impl Inner {
    fn ip_filter_copy(&self) -> PathBuf {
        self.platform.data_dir().join("torrent").join("ipfilter.p2p")
    }

    fn ip_filter_status(&self) -> IpFilterStatus {
        let kept = self.db.values().get(keys::TORRENT_IP_FILTER).ok().flatten();
        kept.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
    }

    /// The list in use.
    pub(super) fn ip_filter(&self) -> Option<Arc<Ranges>> {
        if source(&self.settings()).is_empty() {
            return None;
        }
        let mut slot = lock(&self.torrent.ip_filter.slot);
        if !slot.loaded {
            slot.loaded = true;
            slot.ranges = read_copy(&self.ip_filter_copy());
        }
        slot.ranges.clone()
    }

    pub(super) fn ip_filter_due(&self) -> bool {
        let settings = self.settings();
        let file_ms = settings.torrent_ip_filter_path.as_deref().and_then(changed_ms);
        is_due(&settings, &self.ip_filter_status(), file_ms, now_ms())
    }

    /// Reads the list again and restarts the engine with it when it changed.
    pub(super) async fn refresh_ip_filter(self: &Arc<Self>) {
        let _one = self.torrent.ip_filter.reading.lock().await;
        let settings = self.settings();
        let source = source(&settings);
        if source.is_empty() {
            let _ = std::fs::remove_file(self.ip_filter_copy());
            let _ = self.db.values().remove(keys::TORRENT_IP_FILTER);
            *lock(&self.torrent.ip_filter.slot) = Slot::default();
            self.reconfigure_torrents(true);
            return;
        }
        let file_ms = settings.torrent_ip_filter_path.as_deref().and_then(changed_ms);
        let before = self.ip_filter_status();
        let found = self.read_ip_filter(&settings).await;
        let mut status = IpFilterStatus {
            tried_at: now_ms(),
            source,
            file_ms,
            error: None,
            ..before
        };
        match found {
            Ok((ranges, bad_lines)) => {
                status.ranges = ranges.len() as u64;
                status.bad_lines = bad_lines;
                status.read_at = Some(status.tried_at);
                self.log.say(
                    LogLevel::Info,
                    LogCategory::Torrent,
                    None,
                    "log_torrent_filter_read",
                    &[&status.ranges, &status.bad_lines],
                    None,
                );
                *lock(&self.torrent.ip_filter.slot) = Slot {
                    loaded: true,
                    ranges: Some(Arc::new(ranges)),
                };
                self.reconfigure_torrents(settings.torrent_ip_filter_trackers);
            }
            Err(error) => {
                self.log.say(
                    LogLevel::Warn,
                    LogCategory::Torrent,
                    None,
                    "log_torrent_filter_failed",
                    &[],
                    Some(&error),
                );
                status.error = Some(error);
            }
        }
        if let Ok(text) = serde_json::to_string(&status) {
            let _ = self.db.values().set(keys::TORRENT_IP_FILTER, &text);
        }
    }

    async fn read_ip_filter(&self, s: &Settings) -> Result<(Ranges, u64), String> {
        let mut parts = Vec::new();
        if let Some(path) = s
            .torrent_ip_filter_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            let size = tokio::fs::metadata(path).await.map_err(|e| e.to_string())?.len();
            if size > MAX_BYTES as u64 {
                return Err(self.log.text("torrent_list_too_large", &[]));
            }
            parts.push(tokio::fs::read(path).await.map_err(|e| e.to_string())?);
        }
        let url = s.torrent_ip_filter_url.trim();
        if !url.is_empty() {
            parts.push(self.fetch_list(url, MAX_BYTES).await?);
        }
        let copy = self.ip_filter_copy();
        let work = tokio::task::spawn_blocking(move || {
            let mut all = Ranges::default();
            let mut bad = 0;
            for bytes in parts {
                let (ranges, report) = blocklist_file::parse(&bytes)?;
                all = all.joined(&ranges);
                bad += report.bad as u64;
            }
            if let Some(dir) = copy.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = blocklist::write(&copy, &all);
            Ok::<_, ListError>((all, bad))
        });
        work.await
            .map_err(|e| e.to_string())?
            .map_err(|e| self.log.text(error_key(e), &[]))
    }
}

impl DownloadService {
    /// The block list in use and how reading it last went; `None` without one in the settings.
    pub fn ip_filter_status(&self) -> Option<IpFilterStatus> {
        if source(&self.inner.settings()).is_empty() {
            return None;
        }
        Some(IpFilterStatus {
            reading: self.inner.torrent.ip_filter.reading.try_lock().is_err(),
            ..self.inner.ip_filter_status()
        })
    }

    pub async fn refresh_ip_filter(&self) {
        self.inner.refresh_ip_filter().await;
    }

    /// Keeps a copy of a list picked from a place the app can't read again later, and uses it.
    ///
    /// # Errors
    /// The copy couldn't be written.
    pub async fn import_ip_filter(&self, bytes: &[u8]) -> std::io::Result<()> {
        let path = self.inner.platform.data_dir().join("torrent").join("ipfilter-picked");
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, bytes)?;
        let path = path.to_string_lossy().into_owned();
        let known = self.settings().torrent_ip_filter_path.as_ref() == Some(&path);
        self.update_settings(|s| s.torrent_ip_filter_path = Some(path));
        if known {
            self.refresh_ip_filter().await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_the_list_is_read_again() {
        let s = Settings {
            torrent_ip_filter_url: "https://lists.example/a".into(),
            ..Settings::default()
        };
        let day = DAY_MS;
        let read = IpFilterStatus {
            tried_at: day,
            source: source(&s),
            ..IpFilterStatus::default()
        };
        assert!(is_due(&s, &IpFilterStatus::default(), None, day));
        assert!(!is_due(&s, &read, None, 7 * day));
        assert!(is_due(&s, &read, None, 8 * day));
        assert!(is_due(&s, &read, None, 0), "the clock went back");
        assert!(is_due(&s, &read, Some(5), 2 * day), "the file changed");
        let failed = IpFilterStatus {
            error: Some("x".into()),
            ..read.clone()
        };
        assert!(!is_due(&s, &failed, None, day + RETRY_MS - 1));
        assert!(is_due(&s, &failed, None, day + RETRY_MS));
        let off = Settings::default();
        assert!(!is_due(&off, &IpFilterStatus::default(), None, day));
        assert!(is_due(&off, &read, None, day), "it was turned off");
    }
}
