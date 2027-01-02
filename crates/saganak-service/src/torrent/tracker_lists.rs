//! Trackers added to every torrent that isn't private: the user's own, and those a list on the web names. They are
//! written into a torrent when it starts, so they stay with it when the lists are turned off.

use std::path::PathBuf;
use std::sync::Arc;

use saganak_domain::download::Download;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::trackers::{MAX_TRACKERS, merge, parse_text};
use saganak_domain::torrent::{TorrentMeta, TorrentSpec};
use saganak_engine::now_ms;
use saganak_store::keys;
use saganak_torrent::announce::{Reach, host_allowed};
use serde::{Deserialize, Serialize};

use super::lists::{DAY_MS, RETRY_MS};
use crate::service::{DownloadService, Inner};

const MOST_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PublicTrackersStatus {
    pub count: u64,
    /// When the list in use was downloaded, in epoch milliseconds.
    pub read_at: Option<i64>,
    /// Why the last attempt failed.
    pub error: Option<String>,
    #[serde(skip)]
    pub reading: bool,
    tried_at: i64,
    url: String,
}

fn is_due(s: &Settings, status: &PublicTrackersStatus, now: i64) -> bool {
    let url = s.torrent_public_trackers_url.trim();
    if !s.torrent_public_trackers || url.is_empty() {
        return false;
    }
    let every = if status.error.is_some() { RETRY_MS } else { DAY_MS };
    url != status.url || !(0..every).contains(&now.saturating_sub(status.tried_at))
}

/// The usable addresses of a list, those in the local network left out.
fn usable(text: &str) -> Vec<String> {
    let reach = Reach::lan(false);
    let (tiers, _) = parse_text(text);
    let mut out: Vec<String> = merge(&tiers, &[], &[], true).concat();
    out.retain(|url| {
        let host = saganak_domain::torrent::trackers::host(url);
        host.is_some_and(|h| host_allowed(&h, &reach).is_ok())
    });
    out.truncate(MAX_TRACKERS);
    out
}

/// The torrent's added trackers with the lists' ones it doesn't have yet; `None` when nothing is new.
fn with_lists(meta: &TorrentMeta, spec: &TorrentSpec, own: &str, public: &str) -> Option<Vec<Vec<String>>> {
    if meta.private || spec.private {
        return None;
    }
    let (mut lists, _) = parse_text(own);
    lists.extend(parse_text(public).0);
    let had: Vec<Vec<String>> = meta.trackers.iter().chain(&spec.extra_trackers).cloned().collect();
    let before = merge(&had, &[], &spec.removed_trackers, false);
    let after = merge(&had, &lists, &spec.removed_trackers, false);
    let added = after.get(before.len()..).filter(|added| !added.is_empty())?;
    Some(spec.extra_trackers.iter().chain(added).cloned().collect())
}

impl Inner {
    fn public_trackers_copy(&self) -> PathBuf {
        self.platform.data_dir().join("torrent").join("public_trackers.txt")
    }

    fn public_trackers_status(&self) -> PublicTrackersStatus {
        let kept = self.db.values().get(keys::TORRENT_PUBLIC_TRACKERS).ok().flatten();
        kept.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
    }

    pub(super) fn public_trackers_due(&self) -> bool {
        is_due(&self.settings(), &self.public_trackers_status(), now_ms())
    }

    pub(super) async fn refresh_public_trackers(&self) {
        let _one = self.torrent.fetching_trackers.lock().await;
        let settings = self.settings();
        let url = settings.torrent_public_trackers_url.trim().to_owned();
        if !settings.torrent_public_trackers || url.is_empty() {
            return;
        }
        let mut status = PublicTrackersStatus {
            tried_at: now_ms(),
            error: None,
            ..self.public_trackers_status()
        };
        let found = match self.fetch_list(&url, MOST_BYTES).await {
            Ok(bytes) => Ok(usable(&String::from_utf8_lossy(&bytes))),
            Err(e) => Err(e),
        };
        match found {
            Ok(list) if !list.is_empty() => {
                let copy = self.public_trackers_copy();
                if let Some(dir) = copy.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(copy, list.join("\n"));
                status.count = list.len() as u64;
                status.read_at = Some(status.tried_at);
            }
            Ok(_) => status.error = Some(self.log.text("torrent_list_no_trackers", &[])),
            Err(e) => status.error = Some(e),
        }
        if let Some(error) = &status.error {
            self.log.say(
                LogLevel::Warn,
                LogCategory::Torrent,
                None,
                "log_torrent_trackers_failed",
                &[],
                Some(error),
            );
        }
        status.url = url;
        if let Ok(text) = serde_json::to_string(&status) {
            let _ = self.db.values().set(keys::TORRENT_PUBLIC_TRACKERS, &text);
        }
    }

    /// The torrent's settings with the trackers of the lists, written into the download when there are new ones.
    pub(super) fn with_extra_trackers(&self, d: &Download, meta: &TorrentMeta, spec: TorrentSpec) -> TorrentSpec {
        let settings = self.settings();
        let public = if settings.torrent_public_trackers {
            std::fs::read_to_string(self.public_trackers_copy()).unwrap_or_default()
        } else {
            String::new()
        };
        let Some(extra) = with_lists(meta, &spec, &settings.torrent_extra_trackers, &public) else {
            return spec;
        };
        self.repo.update(d.id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.extra_trackers.clone_from(&extra);
            }
        });
        TorrentSpec {
            extra_trackers: extra,
            ..spec
        }
    }
}

impl DownloadService {
    /// The public trackers in use and how downloading them last went; `None` while they are off.
    pub fn public_trackers_status(&self) -> Option<PublicTrackersStatus> {
        let settings = self.inner.settings();
        if !settings.torrent_public_trackers || settings.torrent_public_trackers_url.trim().is_empty() {
            return None;
        }
        Some(PublicTrackersStatus {
            reading: self.inner.torrent.fetching_trackers.try_lock().is_err(),
            ..self.inner.public_trackers_status()
        })
    }

    pub async fn refresh_public_trackers(&self) {
        Arc::clone(&self.inner).refresh_public_trackers().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(private: bool) -> TorrentMeta {
        let content = saganak_testkit::swarm::make_content(&[("a", 1)], 16_384, &["http://own.example/a".into()]);
        let read = saganak_torrent::meta::read(&content.torrent, &saganak_torrent::meta::ReadLimits::default());
        TorrentMeta {
            private,
            ..read.unwrap()
        }
    }

    #[test]
    fn lists_are_added_once_and_never_to_private_torrents() {
        let own = "http://mine.example/a\n\nudp://OWN.example:1";
        let public = "http://own.example:80/a\nhttp://removed.example/a\nudp://public.example:9/announce";
        let mut spec = TorrentSpec {
            removed_trackers: vec!["http://removed.example/a".into()],
            ..TorrentSpec::default()
        };
        assert_eq!(with_lists(&meta(true), &spec, own, public), None);
        let added = with_lists(&meta(false), &spec, own, public).unwrap();
        assert_eq!(
            added.concat(),
            [
                "http://mine.example/a",
                "udp://OWN.example:1",
                "udp://public.example:9/announce"
            ]
        );
        spec.extra_trackers = added;
        assert_eq!(with_lists(&meta(false), &spec, own, public), None);
        assert_eq!(with_lists(&meta(false), &TorrentSpec::default(), "", ""), None);
    }

    #[test]
    fn a_list_is_cleaned() {
        let text = "udp://a.example:1/announce\n\nudp://a.example:1/announce\nhttp://192.168.1.1/a\nhttp://nas.local/a\n\
                    # words\nhttps://b.example/a";
        assert_eq!(usable(text), ["udp://a.example:1/announce", "https://b.example/a"]);
        let many: Vec<String> = (0..200).map(|i| format!("http://t{i}.example/a")).collect();
        assert_eq!(usable(&many.join("\n")).len(), MAX_TRACKERS);
    }

    #[test]
    fn when_the_list_is_downloaded_again() {
        let s = Settings {
            torrent_public_trackers: true,
            torrent_public_trackers_url: "https://lists.example/t".into(),
            ..Settings::default()
        };
        let read = PublicTrackersStatus {
            tried_at: DAY_MS,
            url: s.torrent_public_trackers_url.clone(),
            ..PublicTrackersStatus::default()
        };
        assert!(is_due(&s, &PublicTrackersStatus::default(), 5));
        assert!(!is_due(&s, &read, 2 * DAY_MS - 1));
        assert!(is_due(&s, &read, 2 * DAY_MS));
        let failed = PublicTrackersStatus {
            error: Some("x".into()),
            ..read
        };
        assert!(is_due(&s, &failed, DAY_MS + RETRY_MS));
        assert!(!is_due(&Settings::default(), &failed, 9 * DAY_MS));
    }
}
