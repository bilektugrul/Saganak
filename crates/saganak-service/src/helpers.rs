//! Installing and updating Sağanak's own yt-dlp: the newest release from GitHub, its checksum list checked
//! against the project's signing key, the program against the list.

use std::path::{Path, PathBuf};
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_helpers::{Helper, Program, install, process, verify};
use saganak_net::{DownloadError, HttpClient};
use serde::Deserialize;

pub const YTDLP_RELEASE_URL: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
/// The release file any Python can run.
pub const YTDLP_SCRIPT: &str = "yt-dlp";
pub const NODE_DIST_URL: &str = "https://nodejs.org/dist";

#[derive(Debug, thiserror::Error)]
pub enum HelperError {
    #[error("no build of this helper for this computer")]
    Unsupported,
    #[error("the release has no {0}")]
    MissingAsset(String),
    #[error(transparent)]
    Net(#[from] DownloadError),
    #[error(transparent)]
    Verify(#[from] verify::VerifyError),
    #[error("{0}")]
    Storage(String),
    #[error("not enough free space")]
    NoSpace,
    #[error("yt-dlp is being updated")]
    Busy,
    /// It was downloaded and checked, but ends with an error on this device.
    #[error("yt-dlp doesn't start: {0}")]
    WontStart(String),
    #[error("yt-dlp didn't get ready in time")]
    Interrupted,
}

impl From<std::io::Error> for HelperError {
    fn from(e: std::io::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

/// A release of a helper and the addresses of its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperRelease {
    pub version: String,
    pub asset: String,
    pub asset_url: String,
    pub size: u64,
    pub sums_url: String,
    pub signature_url: String,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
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

/// yt-dlp's release named in GitHub's `releases/latest` answer, with the file `asset`.
pub fn parse_ytdlp_release(json: &str, asset: &str) -> Result<HelperRelease, HelperError> {
    let release: GhRelease = serde_json::from_str(json).map_err(|e| HelperError::Storage(e.to_string()))?;
    let url = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name == name)
            .map(|a| (a.browser_download_url.clone(), a.size))
            .ok_or_else(|| HelperError::MissingAsset(name.to_owned()))
    };
    let (asset_url, size) = url(asset)?;
    Ok(HelperRelease {
        version: release.tag_name.trim_start_matches('v').to_owned(),
        asset: asset.to_owned(),
        asset_url,
        size,
        sums_url: url("SHA2-256SUMS")?.0,
        signature_url: url("SHA2-256SUMS.sig")?.0,
    })
}

async fn fetch(client: &HttpClient, url: &str, accept: Option<&str>) -> Result<Vec<u8>, HelperError> {
    let mut options = RequestOptions::default();
    if let Some(accept) = accept {
        options.headers.insert("Accept".into(), accept.into());
    }
    let response = client.send(client.get(url, &options, None)).await?;
    if !response.status().is_success() {
        let code = response.status().as_u16();
        return Err(DownloadError::Http {
            code,
            message: format!("HTTP {code}"),
        }
        .into());
    }
    Ok(response.bytes().await?)
}

/// The newest yt-dlp release for this computer, read from `api_url`.
pub async fn latest_ytdlp(client: &HttpClient, api_url: &str) -> Result<HelperRelease, HelperError> {
    let asset = saganak_helpers::asset::own_ytdlp_asset().ok_or(HelperError::Unsupported)?;
    ytdlp_release(client, api_url, asset).await
}

/// The yt-dlp release at `api_url`, with the file `asset`.
pub async fn ytdlp_release(client: &HttpClient, api_url: &str, asset: &str) -> Result<HelperRelease, HelperError> {
    let json = fetch(client, api_url, Some("application/vnd.github+json")).await?;
    parse_ytdlp_release(&String::from_utf8_lossy(&json), asset)
}

#[derive(Deserialize)]
struct NodeRelease {
    version: String,
    lts: serde_json::Value,
}

/// The newest long-term-support Node.js in the dist index, for `os` and `arch`.
pub fn parse_node_release(index: &str, dist: &str, os: &str, arch: &str) -> Result<HelperRelease, HelperError> {
    let releases: Vec<NodeRelease> = serde_json::from_str(index).map_err(|e| HelperError::Storage(e.to_string()))?;
    let release = releases
        .into_iter()
        .find(|r| r.lts.is_string())
        .ok_or_else(|| HelperError::MissingAsset("LTS".into()))?;
    let (asset, _) = saganak_helpers::asset::node_asset(&release.version, os, arch).ok_or(HelperError::Unsupported)?;
    Ok(HelperRelease {
        asset_url: format!("{dist}/{}/{asset}", release.version),
        sums_url: format!("{dist}/{}/SHASUMS256.txt.asc", release.version),
        signature_url: String::new(),
        version: release.version.trim_start_matches('v').to_owned(),
        asset,
        size: 0,
    })
}

/// The newest LTS Node.js for this computer, read from the dist index at `dist`.
pub async fn latest_node(client: &HttpClient, dist: &str) -> Result<HelperRelease, HelperError> {
    let index = fetch(client, &format!("{dist}/index.json"), None).await?;
    parse_node_release(
        &String::from_utf8_lossy(&index),
        dist,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

async fn download_to(
    client: &HttpClient,
    url: &str,
    size: u64,
    part: &Path,
    progress: impl Fn(u64, u64),
) -> Result<(), HelperError> {
    let mut response = client.send(client.get(url, &RequestOptions::default(), None)).await?;
    if !response.status().is_success() {
        let code = response.status().as_u16();
        return Err(DownloadError::Http {
            code,
            message: format!("HTTP {code}"),
        }
        .into());
    }
    let total = response.content_length().unwrap_or(size);
    let mut file = std::fs::File::create(part)?;
    let mut done = 0;
    while let Some(chunk) = response.chunk().await? {
        std::io::Write::write_all(&mut file, &chunk)?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    Ok(())
}

/// Downloads Node.js's `release` archive into `helpers`, checks it against the releasers' signed list, takes the
/// program out and makes it the Node.js in use; returns the program.
pub async fn install_node(
    client: &HttpClient,
    release: &HelperRelease,
    keys: &[&str],
    helpers: &Path,
    progress: impl Fn(u64, u64),
) -> Result<PathBuf, HelperError> {
    let signed = fetch(client, &release.sums_url, None).await?;
    let sums = verify::check_clearsigned(&String::from_utf8_lossy(&signed), keys)?;
    if verify::listed_sha256(&sums, &release.asset).is_none() {
        return Err(verify::VerifyError::NotListed(release.asset.clone()).into());
    }
    let staging = helpers.join("downloading");
    std::fs::create_dir_all(&staging)?;
    let archive = staging.join(&release.asset);
    download_to(client, &release.asset_url, release.size, &archive, progress).await?;
    let checked = verify::check_listed(&archive, &sums, &release.asset);
    let program = staging.join(Helper::Node.program());
    let unpacked = checked.map_err(HelperError::from).and_then(|()| {
        let (_, inner) = saganak_helpers::asset::node_asset(
            &format!("v{}", release.version),
            std::env::consts::OS,
            std::env::consts::ARCH,
        )
        .ok_or(HelperError::Unsupported)?;
        if Path::new(&release.asset)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            saganak_helpers::unpack::zip_entry(&archive, &inner, &program)?;
        } else {
            saganak_helpers::unpack::targz_entry(&archive, &inner, &program)?;
        }
        Ok(())
    });
    let _ = std::fs::remove_file(&archive);
    unpacked?;
    let installed = install::install(helpers, Helper::Node, &release.version, &program)?;
    let _ = std::fs::remove_dir(&staging);
    Ok(installed)
}

/// Downloads `release` into `helpers`, checks it with `key` and makes it the yt-dlp in use; returns the program.
pub async fn install_ytdlp(
    client: &HttpClient,
    release: &HelperRelease,
    key: &str,
    helpers: &Path,
    progress: impl Fn(u64, u64),
) -> Result<PathBuf, HelperError> {
    install_ytdlp_from(client, release, key, helpers, None, progress).await
}

/// Like [`install_ytdlp`], noting the channel the release came from.
pub async fn install_ytdlp_from(
    client: &HttpClient,
    release: &HelperRelease,
    key: &str,
    helpers: &Path,
    channel: Option<saganak_helpers::Channel>,
    progress: impl Fn(u64, u64),
) -> Result<PathBuf, HelperError> {
    let sums = fetch(client, &release.sums_url, None).await?;
    let signature = fetch(client, &release.signature_url, None).await?;
    verify::check_signature(&sums, &signature, key)?;
    let sums = String::from_utf8_lossy(&sums).into_owned();
    if verify::listed_sha256(&sums, &release.asset).is_none() {
        return Err(verify::VerifyError::NotListed(release.asset.clone()).into());
    }

    let staging = helpers.join("downloading");
    std::fs::create_dir_all(&staging)?;
    let part = staging.join(format!("{}.part", Helper::YtDlp.id()));
    let mut response = client
        .send(client.get(&release.asset_url, &RequestOptions::default(), None))
        .await?;
    if !response.status().is_success() {
        let code = response.status().as_u16();
        return Err(DownloadError::Http {
            code,
            message: format!("HTTP {code}"),
        }
        .into());
    }
    let total = response.content_length().unwrap_or(release.size);
    let mut file = std::fs::File::create(&part)?;
    let mut done = 0;
    while let Some(chunk) = response.chunk().await? {
        std::io::Write::write_all(&mut file, &chunk)?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    drop(file);
    if let Err(e) = verify::check_listed(&part, &sums, &release.asset) {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    let program = install::install_from(helpers, Helper::YtDlp, channel, &release.version, &part)?;
    let _ = std::fs::remove_dir(&staging);
    Ok(program)
}

/// Runs the yt-dlp just installed once, which also readies it for quick starts; one that doesn't start gives way to
/// the version before it.
pub async fn prove_ytdlp(program: &Program, helpers: &Path) -> Result<(), HelperError> {
    let failure = match process::run_program(program, ["--ignore-config", "--version"], Duration::from_secs(120)).await
    {
        Ok(out) if out.success() => return Ok(()),
        Ok(out) if out.code.is_some() => {
            let (text, _) = saganak_ytdlp::without_usage(&out.stderr_text());
            HelperError::WontStart(text.lines().last().unwrap_or_default().to_owned())
        }
        Ok(_) | Err(process::RunError::Timeout(..)) => HelperError::Interrupted,
        Err(e) => HelperError::Storage(e.to_string()),
    };
    if install::roll_back(helpers, Helper::YtDlp)?.is_none() {
        install::uninstall(helpers, Helper::YtDlp)?;
    }
    Err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_newest_lts_node() {
        let index = r#"[{"version":"v27.0.0","lts":false},{"version":"v26.15.1","lts":"Lithium"},{"version":"v26.15.0","lts":"Lithium"}]"#;
        let r = parse_node_release(index, "https://d", "windows", "x86_64").unwrap();
        assert_eq!(r.version, "26.15.1");
        assert_eq!(r.asset, "node-v26.15.1-win-x64.zip");
        assert_eq!(r.asset_url, "https://d/v26.15.1/node-v26.15.1-win-x64.zip");
        assert_eq!(r.sums_url, "https://d/v26.15.1/SHASUMS256.txt.asc");
    }

    #[test]
    fn reads_the_release_files() {
        let json = r#"{"tag_name":"2026.12.12","assets":[
            {"name":"yt-dlp.exe","browser_download_url":"https://x/yt-dlp.exe","size":18000000},
            {"name":"SHA2-256SUMS","browser_download_url":"https://x/sums"},
            {"name":"SHA2-256SUMS.sig","browser_download_url":"https://x/sig"}]}"#;
        let r = parse_ytdlp_release(json, "yt-dlp.exe").unwrap();
        assert_eq!(r.version, "2026.12.12");
        assert_eq!(r.size, 18_000_000);
        assert_eq!(r.signature_url, "https://x/sig");
        assert!(matches!(
            parse_ytdlp_release(json, "yt-dlp_macos"),
            Err(HelperError::MissingAsset(_))
        ));
    }
}
