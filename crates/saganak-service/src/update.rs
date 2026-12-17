//! Finding a newer Sağanak among the GitHub releases and fetching its installer.

use std::path::{Path, PathBuf};

use serde::Deserialize;

pub const RELEASES_URL: &str = "https://api.github.com/repos/bilektugrul/Saganak/releases?per_page=30";

/// A newer release and its installer for this platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String,
    pub asset_name: String,
    pub asset_url: String,
    pub size: u64,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

fn parts(version: &str) -> Option<(u64, u64, u64)> {
    let mut it = version.trim().trim_start_matches('v').split(['.', '-', '+']);
    Some((
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next().unwrap_or("0").parse().ok()?,
    ))
}

/// Whether `candidate` is a later version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parts(candidate), parts(current)), (Some(a), Some(b)) if a > b)
}

/// The newest app release (`v…` tags; extension releases are `ext-v…`) later than `current` that has an installer
/// ending in `extension`.
pub fn newest(json: &str, current: &str, extension: &str) -> Option<Release> {
    let releases: Vec<GhRelease> = serde_json::from_str(json).ok()?;
    releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease && r.tag_name.starts_with('v') && is_newer(&r.tag_name, current))
        .filter_map(|r| {
            let asset = r
                .assets
                .into_iter()
                .find(|a| a.name.to_lowercase().ends_with(extension))?;
            Some(Release {
                version: r.tag_name.trim_start_matches('v').to_owned(),
                notes: r.body,
                page: r.html_url,
                asset_name: asset.name,
                asset_url: asset.browser_download_url,
                size: asset.size,
            })
        })
        .max_by_key(|r| parts(&r.version))
}

/// Where an installer is saved: a plain file name in `dir`.
pub fn installer_path(dir: &Path, release: &Release) -> PathBuf {
    let name: String = release
        .asset_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    dir.join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[
        {"tag_name":"ext-v0.2.9","assets":[{"name":"saganak-0.2.9.xpi","browser_download_url":"x"}]},
        {"tag_name":"v0.6.0-beta","prerelease":true,"assets":[{"name":"Saganak-0.6.0.msi","browser_download_url":"b"}]},
        {"tag_name":"v0.5.1","body":"Fixes","html_url":"https://github.com/r/v0.5.1","assets":[
            {"name":"Saganak-0.5.1.msi","browser_download_url":"https://dl/msi","size":42},
            {"name":"Saganak-0.5.1.apk","browser_download_url":"https://dl/apk","size":30}]},
        {"tag_name":"v0.5.0","assets":[{"name":"Saganak-0.5.0.msi","browser_download_url":"old"}]}
    ]"#;

    #[test]
    fn picks_the_newest_app_release_with_an_installer() {
        let r = newest(SAMPLE, "0.5.0", ".msi").unwrap();
        assert_eq!(r.version, "0.5.1");
        assert_eq!(r.asset_url, "https://dl/msi");
        assert_eq!(newest(SAMPLE, "0.5.0", ".apk").unwrap().asset_url, "https://dl/apk");
        assert!(newest(SAMPLE, "0.5.1", ".msi").is_none());
        assert!(newest("not json", "0.5.0", ".msi").is_none());
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.9.0"));
        assert!(!is_newer("0.5.0", "0.5.0"));
        assert!(!is_newer("junk", "0.5.0"));
    }
}
