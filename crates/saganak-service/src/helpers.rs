//! Installing and updating Sağanak's own yt-dlp: the newest release from GitHub, its checksum list checked
//! against the project's signing key, the program against the list.

use std::path::{Path, PathBuf};

use saganak_domain::request::RequestOptions;
use saganak_helpers::{Helper, install, verify};
use saganak_net::{DownloadError, HttpClient};
use serde::Deserialize;

pub const YTDLP_RELEASE_URL: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";

#[derive(Debug, thiserror::Error)]
pub enum HelperError {
    #[error("no yt-dlp build for this computer")]
    Unsupported,
    #[error("the release has no {0}")]
    MissingAsset(String),
    #[error(transparent)]
    Net(#[from] DownloadError),
    #[error(transparent)]
    Verify(#[from] verify::VerifyError),
    #[error("{0}")]
    Storage(String),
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
    let json = fetch(client, api_url, Some("application/vnd.github+json")).await?;
    parse_ytdlp_release(&String::from_utf8_lossy(&json), asset)
}

/// Downloads `release` into `helpers`, checks it with `key` and makes it the yt-dlp in use; returns the program.
pub async fn install_ytdlp(
    client: &HttpClient,
    release: &HelperRelease,
    key: &str,
    helpers: &Path,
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
    let program = install::install(helpers, Helper::YtDlp, &release.version, &part)?;
    let _ = std::fs::remove_dir(&staging);
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;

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
