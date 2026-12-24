//! Keeping Sağanak's own yt-dlp current: the channel it comes from, a pinned version and update checks.

use std::sync::Arc;
use std::time::Duration;

use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::settings::{HelperChannel, UpdateCheck};
use saganak_engine::now_ms;
use saganak_helpers::{Channel, Found, Helper, Source, channel, install, process};
use serde::Deserialize;

use crate::helpers::{HelperError, HelperRelease};
use crate::ports::HelperKind;
use crate::service::{DownloadService, Inner, lock};

const CHECKED_AT: &str = "helpers.ytdlp.checked_at";
const LATEST: &str = "helpers.ytdlp.latest";
const FAILURES: &str = "helpers.ytdlp.failures";
const HOUR_MS: i64 = 3_600_000;

pub fn channel_of(c: HelperChannel) -> Channel {
    match c {
        HelperChannel::Stable => Channel::Stable,
        HelperChannel::Nightly => Channel::Nightly,
        HelperChannel::Master => Channel::Master,
    }
}

fn setting_of(c: Channel) -> HelperChannel {
    match c {
        Channel::Stable => HelperChannel::Stable,
        Channel::Nightly => HelperChannel::Nightly,
        Channel::Master => HelperChannel::Master,
    }
}

/// What the yt-dlp settings page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HelperStatus {
    pub found: Option<Found>,
    pub version: Option<String>,
    /// The channel Sağanak's own copy came from.
    pub channel: Option<HelperChannel>,
    pub pinned: Option<String>,
    /// The newest version of the chosen channel, as last seen.
    pub latest: Option<String>,
    pub checked_at: Option<i64>,
    /// The own copy before the last update, which can be gone back to.
    pub previous: Option<String>,
    /// Checks that failed in a row.
    pub failures: u8,
    /// What Sağanak's own copies of yt-dlp and Node.js take on disk.
    pub disk_bytes: u64,
    pub kind: HelperKind,
    /// The connection in use is metered.
    pub metered: bool,
}

impl HelperStatus {
    pub fn own(&self) -> bool {
        self.found.as_ref().is_some_and(|f| f.source == Source::Own)
    }

    /// Whether a newer version than the own copy is out, and updating to it is allowed.
    pub fn update_available(&self) -> bool {
        self.pinned.is_none()
            && self.own()
            && match (&self.latest, &self.version) {
                (Some(latest), Some(version)) => channel::is_newer(latest, version),
                _ => false,
            }
    }
}

/// One release of a channel, for pinning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperVersion {
    pub tag: String,
    /// `YYYY-MM-DD`.
    pub published: String,
}

/// What installing from a channel did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelChange {
    Installed(String),
    /// The channel's version is older than the one in use; nothing was installed.
    Downgrade {
        from: String,
        to: String,
    },
    Unchanged(String),
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    published_at: String,
}

/// The releases in GitHub's `releases` answer.
pub fn parse_versions(json: &str) -> Result<Vec<HelperVersion>, HelperError> {
    let list: Vec<GhRelease> = serde_json::from_str(json).map_err(|e| HelperError::Storage(e.to_string()))?;
    Ok(list
        .into_iter()
        .map(|r| HelperVersion {
            tag: r.tag_name,
            published: r.published_at.get(..10).unwrap_or_default().to_owned(),
        })
        .collect())
}

/// Whether an update check is due, by `check`, the last check and whether this is the first since start.
pub fn check_due(check: UpdateCheck, checked_at: Option<i64>, now: i64, first: bool) -> bool {
    let age = checked_at.map_or(i64::MAX, |at| now - at);
    match check {
        UpdateCheck::Never => false,
        UpdateCheck::EveryStart => first,
        UpdateCheck::Daily => age >= 24 * HOUR_MS,
        UpdateCheck::Weekly => age >= 7 * 24 * HOUR_MS,
    }
}

impl Inner {
    fn value(&self, key: &str) -> Option<String> {
        self.db.values().get(key).ok().flatten()
    }

    fn set_value(&self, key: &str, value: &str) {
        let _ = self.db.values().set(key, value);
    }

    pub(crate) fn ytdlp_channel(&self) -> Channel {
        channel_of(self.settings().ytdlp_channel)
    }

    pub(crate) async fn ytdlp_release(
        &self,
        channel: Channel,
        tag: Option<&str>,
    ) -> Result<HelperRelease, HelperError> {
        let url = tag.map_or_else(|| channel.latest_url(), |t| channel.tag_url(t));
        let client = self.client();
        match self.platform.helper_kind() {
            HelperKind::Program => crate::helpers::latest_ytdlp(&client, &url).await,
            HelperKind::Script => crate::helpers::ytdlp_release(&client, &url, crate::helpers::YTDLP_SCRIPT).await,
            HelperKind::Unsupported => Err(HelperError::Unsupported),
        }
    }

    pub(crate) async fn install_ytdlp_release(
        &self,
        release: &HelperRelease,
        channel: Channel,
        progress: impl Fn(u64, u64),
    ) -> Result<std::path::PathBuf, HelperError> {
        let path = crate::helpers::install_ytdlp_from(
            &self.client(),
            release,
            saganak_helpers::YTDLP_KEY,
            &self.helpers_dir(),
            Some(channel),
            progress,
        )
        .await?;
        *lock(&self.extractor) = None;
        self.set_value(LATEST, &release.version);
        Ok(path)
    }

    /// Installs the chosen channel's newest yt-dlp when it is newer than Sağanak's own copy (or the copy came from
    /// another channel); the new version, or `None` when there was nothing to do or a version is pinned.
    pub(crate) async fn update_ytdlp(&self) -> Result<Option<String>, HelperError> {
        if self.ytdlp_pinned().is_some() {
            return Ok(None);
        }
        let channel = self.ytdlp_channel();
        let release = self.ytdlp_release(channel, None).await?;
        let dir = self.helpers_dir();
        let current = install::current_version(&dir, Helper::YtDlp);
        let same_channel = install::current_channel(&dir, Helper::YtDlp).unwrap_or_default() == channel;
        if current
            .as_deref()
            .is_some_and(|c| !channel::is_newer(&release.version, c) && (same_channel || c == release.version))
        {
            return Ok(None);
        }
        self.install_ytdlp_release(&release, channel, |_, _| {}).await?;
        self.log.log(
            LogLevel::Info,
            LogCategory::System,
            None,
            &format!(
                "yt-dlp {} → {} ({})",
                current.as_deref().unwrap_or("-"),
                release.version,
                channel.id()
            ),
            None,
        );
        Ok(Some(release.version))
    }

    /// Looks for a newer yt-dlp, remembers what it found and installs it when automatic updates are on.
    pub(crate) async fn check_ytdlp(&self) -> Result<Option<String>, HelperError> {
        let channel = self.ytdlp_channel();
        match self.ytdlp_release(channel, None).await {
            Ok(release) => {
                self.set_value(LATEST, &release.version);
                self.set_value(CHECKED_AT, &now_ms().to_string());
                self.set_value(FAILURES, "0");
            }
            Err(e) => {
                let failures = self.value(FAILURES).and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
                self.set_value(FAILURES, &failures.saturating_add(1).to_string());
                return Err(e);
            }
        }
        let settings = self.settings();
        let own = self.find_helper(Helper::YtDlp).is_some_and(|f| f.source == Source::Own);
        if settings.ytdlp_auto_update && own {
            self.update_ytdlp().await
        } else {
            Ok(None)
        }
    }

    /// Checks for a newer yt-dlp when one is due; on metered connections only if the user allowed it.
    async fn check_ytdlp_if_due(&self, first: bool) {
        let settings = self.settings();
        let checked_at = self.value(CHECKED_AT).and_then(|v| v.parse().ok());
        let failed = self.value(FAILURES).is_some_and(|v| v != "0");
        let retry = failed && checked_at.is_some_and(|at: i64| now_ms() - at >= HOUR_MS);
        if !check_due(settings.ytdlp_check, checked_at, now_ms(), first) && !retry {
            return;
        }
        let network = *self.network.borrow();
        if !network.connected || (!network.unmetered && !settings.ytdlp_check_metered) {
            return;
        }
        if self.find_helper(Helper::YtDlp).is_none() {
            return;
        }
        if let Err(e) = self.check_ytdlp().await {
            self.set_value(CHECKED_AT, &now_ms().to_string());
            self.log.log(
                LogLevel::Warn,
                LogCategory::System,
                None,
                &format!("yt-dlp update check failed: {e}"),
                None,
            );
        }
    }

    /// Checks for yt-dlp updates 30 seconds after start and then every hour, as the settings say.
    pub(crate) fn watch_ytdlp_updates(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let mut first = true;
            loop {
                let Some(inner) = weak.upgrade() else { return };
                inner.check_ytdlp_if_due(first).await;
                drop(inner);
                first = false;
                tokio::time::sleep(Duration::from_hours(1)).await;
            }
        });
    }
}

impl DownloadService {
    /// The yt-dlp in use and what is known about its updates.
    pub async fn ytdlp_status(&self) -> HelperStatus {
        let inner = &self.inner;
        let dir = inner.helpers_dir();
        let found = inner.find_helper(Helper::YtDlp);
        let version = match &found {
            Some(f) if f.source == Source::Own => install::current_version(&dir, Helper::YtDlp),
            Some(f) => process::version(&f.path).await,
            None => None,
        };
        HelperStatus {
            channel: found
                .as_ref()
                .filter(|f| f.source == Source::Own)
                .map(|_| install::current_channel(&dir, Helper::YtDlp).map_or(HelperChannel::Stable, setting_of)),
            found,
            version,
            pinned: inner.ytdlp_pinned(),
            latest: inner.value(LATEST),
            checked_at: inner.value(CHECKED_AT).and_then(|v| v.parse().ok()),
            previous: install::previous(&dir, Helper::YtDlp).map(|(v, _)| v),
            failures: inner.value(FAILURES).and_then(|v| v.parse().ok()).unwrap_or(0),
            disk_bytes: install::disk_usage(&dir),
            kind: inner.platform.helper_kind(),
            metered: !inner.network.borrow().unmetered,
        }
    }

    /// Looks for a newer yt-dlp now, whatever the settings say about when; installs it if updates are on.
    pub async fn check_ytdlp(&self) -> Result<Option<String>, HelperError> {
        self.inner.check_ytdlp().await
    }

    /// The newest releases of `channel`, for pinning one.
    pub async fn ytdlp_versions(&self, channel: HelperChannel) -> Result<Vec<HelperVersion>, HelperError> {
        let url = channel_of(channel).releases_url(30);
        let mut options = saganak_domain::request::RequestOptions::default();
        options
            .headers
            .insert("Accept".into(), "application/vnd.github+json".into());
        let client = self.inner.client();
        let response = client.send(client.get(&url, &options, None)).await?;
        if !response.status().is_success() {
            let code = response.status().as_u16();
            return Err(saganak_net::DownloadError::Http {
                code,
                message: format!("HTTP {code}"),
            }
            .into());
        }
        parse_versions(&String::from_utf8_lossy(&response.bytes().await?))
    }

    /// Installs `channel`'s newest yt-dlp, or its version `tag`. Going to an older version than the one in use
    /// only happens with `allow_older`; otherwise the change is reported and nothing is installed.
    pub async fn install_ytdlp_from(
        &self,
        channel: HelperChannel,
        tag: Option<&str>,
        allow_older: bool,
        progress: impl Fn(u64, u64),
    ) -> Result<ChannelChange, HelperError> {
        let inner = &self.inner;
        let channel = channel_of(channel);
        let release = inner.ytdlp_release(channel, tag).await?;
        let dir = inner.helpers_dir();
        let current = install::current_version(&dir, Helper::YtDlp);
        if let Some(current) = current {
            if current == release.version {
                return Ok(ChannelChange::Unchanged(current));
            }
            if !allow_older && channel::is_newer(&current, &release.version) {
                return Ok(ChannelChange::Downgrade {
                    from: current,
                    to: release.version,
                });
            }
        }
        inner.install_ytdlp_release(&release, channel, progress).await?;
        Ok(ChannelChange::Installed(release.version))
    }

    /// Removes Sağanak's own copies of `helper`.
    pub fn uninstall_helper(&self, helper: Helper) -> std::io::Result<()> {
        install::uninstall(&self.inner.helpers_dir(), helper)?;
        *lock(&self.inner.extractor) = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_by_the_chosen_rhythm() {
        let day = 24 * HOUR_MS;
        assert!(check_due(UpdateCheck::Daily, None, 10, false));
        assert!(!check_due(UpdateCheck::Daily, Some(0), day - 1, true));
        assert!(check_due(UpdateCheck::Daily, Some(0), day, false));
        assert!(!check_due(UpdateCheck::Weekly, Some(0), 6 * day, false));
        assert!(check_due(UpdateCheck::EveryStart, Some(0), 1, true));
        assert!(!check_due(UpdateCheck::EveryStart, Some(0), 1, false));
        assert!(!check_due(UpdateCheck::Never, None, 1, true));
    }

    #[test]
    fn reads_release_tags_and_dates() {
        let json =
            r#"[{"tag_name":"2026.12.17.232812","published_at":"2026-12-17T23:40:00Z"},{"tag_name":"2026.12.14"}]"#;
        let list = parse_versions(json).unwrap();
        assert_eq!(list[0].tag, "2026.12.17.232812");
        assert_eq!(list[0].published, "2026-12-17");
        assert_eq!(list[1].published, "");
    }

    #[test]
    fn offers_an_update_only_for_an_unpinned_own_copy() {
        let mut s = HelperStatus {
            found: Some(Found {
                path: "yt-dlp".into(),
                source: Source::Own,
            }),
            version: Some("2026.12.06".into()),
            latest: Some("2026.12.12".into()),
            ..HelperStatus::default()
        };
        assert!(s.update_available());
        s.pinned = Some("2026.12.06".into());
        assert!(!s.update_available());
        s.pinned = None;
        s.found.as_mut().unwrap().source = Source::System;
        assert!(!s.update_available());
    }
}
