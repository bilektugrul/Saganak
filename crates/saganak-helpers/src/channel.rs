//! yt-dlp's release channels and comparing its versions.

use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Channel {
    /// Releases every few weeks.
    #[default]
    Stable,
    /// A build each night there were changes.
    Nightly,
    /// A build for every change (the last GitHub Actions build).
    Master,
}

impl Channel {
    pub const ALL: [Self; 3] = [Self::Stable, Self::Nightly, Self::Master];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Nightly => "nightly",
            Self::Master => "master",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }

    /// The GitHub repository the channel is released in.
    pub const fn repository(self) -> &'static str {
        match self {
            Self::Stable => "yt-dlp/yt-dlp",
            Self::Nightly => "yt-dlp/yt-dlp-nightly-builds",
            Self::Master => "yt-dlp/yt-dlp-master-builds",
        }
    }

    /// GitHub's address for the channel's newest release.
    pub fn latest_url(self) -> String {
        format!("https://api.github.com/repos/{}/releases/latest", self.repository())
    }

    /// GitHub's address for the channel's newest `count` releases.
    pub fn releases_url(self, count: u8) -> String {
        format!(
            "https://api.github.com/repos/{}/releases?per_page={count}",
            self.repository()
        )
    }

    /// GitHub's address for one release of the channel.
    pub fn tag_url(self, tag: &str) -> String {
        format!("https://api.github.com/repos/{}/releases/tags/{tag}", self.repository())
    }
}

fn parts(version: &str) -> Vec<u64> {
    version
        .trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

/// Orders versions like `2026.12.17` and `2026.12.17.232812` (a nightly build of that day comes after it);
/// Node's `24.12.0` works the same.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        match a.get(i).copied().unwrap_or(0).cmp(&b.get(i).copied().unwrap_or(0)) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

/// Whether `candidate` is newer than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    compare(candidate, current) == Ordering::Greater
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_dated_versions_across_channels() {
        assert!(is_newer("2026.12.17.232812", "2026.12.17"));
        assert!(is_newer("2026.12.17", "2026.12.06.235959"));
        assert!(is_newer("2027.01.02", "2026.12.31.235959"));
        assert!(!is_newer("2026.12.12", "2026.12.12"));
        assert_eq!(compare("v24.12.0", "24.9.1"), Ordering::Greater);
        assert_eq!(compare("2026.12.12", "2026.12.12.0"), Ordering::Equal);
    }

    #[test]
    fn names_each_channels_repository() {
        assert_eq!(Channel::from_id("nightly"), Some(Channel::Nightly));
        assert_eq!(Channel::Master.repository(), "yt-dlp/yt-dlp-master-builds");
        assert!(Channel::Stable.latest_url().ends_with("yt-dlp/yt-dlp/releases/latest"));
        assert!(Channel::Nightly.releases_url(30).ends_with("?per_page=30"));
    }
}
