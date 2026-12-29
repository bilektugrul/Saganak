//! Finding a newer Sağanak among the GitHub releases and fetching its installer.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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
    /// What the installer's SHA-256 has to be, in lower-case hex.
    pub sha256: Option<String>,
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
    #[serde(default)]
    digest: Option<String>,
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

/// The SHA-256 in GitHub's `digest` of a file (`sha256:<hex>`).
fn sha256_of(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// The newest app release (`v…` tags; extension releases are `ext-v…`) later than `current` that has an installer
/// ending in `extension`.
pub fn newest(json: &str, current: &str, extension: &str) -> Option<Release> {
    let releases: Vec<GhRelease> = serde_json::from_str(json).ok()?;
    releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease && r.tag_name.starts_with('v') && is_newer(&r.tag_name, current))
        .filter_map(|r| {
            let asset = pick_asset(r.assets, extension)?;
            Some(Release {
                version: r.tag_name.trim_start_matches('v').to_owned(),
                notes: r.body,
                page: r.html_url,
                asset_name: asset.name,
                asset_url: asset.browser_download_url,
                size: asset.size,
                sha256: asset.digest.as_deref().and_then(sha256_of),
            })
        })
        .max_by_key(|r| parts(&r.version))
}

/// The newest browser extension release (`ext-v…` tags) and its files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionRelease {
    pub version: String,
    pub page: String,
    /// The signed Firefox add-on.
    pub xpi_url: Option<String>,
    /// The Chromium build, to load unpacked.
    pub chromium_url: Option<String>,
}

pub fn newest_extension(json: &str) -> Option<ExtensionRelease> {
    let releases: Vec<GhRelease> = serde_json::from_str(json).ok()?;
    releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let version = r.tag_name.strip_prefix("ext-v")?.to_owned();
            parts(&version)?;
            let url = |ends: &str| {
                r.assets
                    .iter()
                    .find(|a| a.name.to_lowercase().ends_with(ends))
                    .map(|a| a.browser_download_url.clone())
            };
            Some(ExtensionRelease {
                xpi_url: url(".xpi"),
                chromium_url: r
                    .assets
                    .iter()
                    .find(|a| {
                        let n = a.name.to_lowercase();
                        n.contains("chromium")
                            && std::path::Path::new(&n)
                                .extension()
                                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
                    })
                    .map(|a| a.browser_download_url.clone()),
                page: r.html_url,
                version,
            })
        })
        .max_by_key(|r| parts(&r.version))
}

/// How release file names end, and the Android ABI each ending is for.
const ABIS: [(&str, &str); 6] = [
    ("arm64-v8a", "arm64-v8a"),
    ("arm64", "arm64-v8a"),
    ("armeabi-v7a", "armeabi-v7a"),
    ("armv7", "armeabi-v7a"),
    ("x86_64", "x86_64"),
    ("x86", "x86"),
];

/// The Android ABI this program was built for.
fn own_abi() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "aarch64" => Some("arm64-v8a"),
        "arm" => Some("armeabi-v7a"),
        "x86_64" => Some("x86_64"),
        "x86" => Some("x86"),
        _ => None,
    }
}

fn abi_of(name: &str) -> Option<&'static str> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    ABIS.into_iter()
        .find(|(ending, _)| stem.ends_with(&format!("-{ending}")))
        .map(|(_, abi)| abi)
}

/// The installer to download: one built for this device's ABI, else one for every ABI.
fn pick_asset(assets: Vec<GhAsset>, extension: &str) -> Option<GhAsset> {
    pick_for(assets, extension, own_abi())
}

fn pick_for(assets: Vec<GhAsset>, extension: &str, abi: Option<&str>) -> Option<GhAsset> {
    let mut matching: Vec<GhAsset> = assets
        .into_iter()
        .filter(|a| a.name.to_lowercase().ends_with(extension))
        .collect();
    let at = matching
        .iter()
        .position(|a| abi.is_some() && abi_of(&a.name) == abi)
        .or_else(|| matching.iter().position(|a| abi_of(&a.name).is_none()))?;
    Some(matching.swap_remove(at))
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

/// Removes the installers left in `dir` by earlier updates.
pub fn clear_old_installers(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with("Saganak-") && entry.path().is_file() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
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
    fn picks_the_installer_for_the_devices_abi() {
        let assets = || {
            serde_json::from_str::<Vec<GhAsset>>(
                r#"[
                {"name":"Saganak-0.5.1-arm64-v8a.apk","browser_download_url":"arm64"},
                {"name":"Saganak-0.5.1-armeabi-v7a.apk","browser_download_url":"armv7"},
                {"name":"Saganak-0.5.1-x86_64.apk","browser_download_url":"x64"},
                {"name":"Saganak-0.5.1.apk","browser_download_url":"all"},
                {"name":"Saganak-0.5.1.msi","browser_download_url":"msi"}]"#,
            )
            .unwrap()
        };
        let url = |abi| pick_for(assets(), ".apk", abi).unwrap().browser_download_url;
        assert_eq!(url(Some("armeabi-v7a")), "armv7");
        assert_eq!(url(Some("x86_64")), "x64");
        assert_eq!(url(Some("x86")), "all");
        assert_eq!(url(None), "all");
        assert_eq!(
            pick_for(assets(), ".msi", Some("x86_64")).unwrap().browser_download_url,
            "msi"
        );
        let only_split = serde_json::from_str::<Vec<GhAsset>>(
            r#"[{"name":"Saganak-0.5.1-arm64-v8a.apk","browser_download_url":"arm64"}]"#,
        )
        .unwrap();
        assert!(pick_for(only_split, ".apk", Some("x86_64")).is_none());
    }

    #[test]
    fn picks_the_installer_by_the_short_abi_names() {
        let picked = [
            Some("arm64-v8a"),
            Some("armeabi-v7a"),
            Some("x86_64"),
            Some("x86"),
            None,
        ]
        .map(|abi| {
            let assets = serde_json::from_str::<Vec<GhAsset>>(
                r#"[
                {"name":"Saganak-0.8.0-arm64.apk","browser_download_url":"arm64"},
                {"name":"Saganak-0.8.0-armv7.apk","browser_download_url":"armv7"},
                {"name":"Saganak-0.8.0-x86_64.apk","browser_download_url":"x64"},
                {"name":"Saganak-0.8.0.apk","browser_download_url":"all"}]"#,
            )
            .unwrap();
            pick_for(assets, ".apk", abi).unwrap().browser_download_url
        });
        assert_eq!(picked, ["arm64", "armv7", "x64", "all", "all"]);
    }

    #[test]
    fn reads_the_installers_sum() {
        let hex = "0123456789abcdef".repeat(4);
        let sum = |digest: &str| {
            let json = format!(
                r#"[{{"tag_name":"v0.9.0","assets":[{{"name":"Saganak-0.9.0.msi","browser_download_url":"m","digest":{digest}}}]}}]"#
            );
            newest(&json, "0.8.0", ".msi").unwrap().sha256
        };
        let sums = [
            sum(&format!(r#""sha256:{hex}""#)),
            sum(&format!(r#""sha256:{}""#, hex.to_uppercase())),
            sum(&format!(r#""sha512:{hex}""#)),
            sum(&format!(r#""{hex}""#)),
            sum(r#""sha256:0123""#),
            sum(r#""""#),
            sum("null"),
        ];
        let known = Some(hex);
        assert_eq!(sums, [known.clone(), known, None, None, None, None, None]);
        assert_eq!(newest(SAMPLE, "0.5.0", ".msi").unwrap().sha256, None);
    }

    #[test]
    fn picks_the_newest_extension_release() {
        let json = r#"[
            {"tag_name":"ext-v0.9.0","assets":[{"name":"saganak-0.9.0.xpi","browser_download_url":"x9"}]},
            {"tag_name":"ext-v0.10.0","html_url":"https://p","assets":[
                {"name":"saganak-0.10.0.xpi","browser_download_url":"x10"},
                {"name":"saganak-chromium-0.10.0.zip","browser_download_url":"c10"}]},
            {"tag_name":"v0.11.0","assets":[{"name":"Saganak-0.11.0.msi","browser_download_url":"m"}]}
        ]"#;
        let r = newest_extension(json).unwrap();
        assert_eq!(r.version, "0.10.0");
        assert_eq!(
            (r.xpi_url.as_deref(), r.chromium_url.as_deref()),
            (Some("x10"), Some("c10"))
        );
        assert_eq!(newest_extension("[]"), None);
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.9.0"));
        assert!(!is_newer("0.5.0", "0.5.0"));
        assert!(!is_newer("junk", "0.5.0"));
    }
}
