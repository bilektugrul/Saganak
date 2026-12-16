use std::path::{Path, PathBuf};

use saganak_domain::request::RequestOptions;
use saganak_net::headers;
use saganak_net::{DownloadError, HttpClient};

use crate::hls::{self, Playlist};
use crate::model::Subtitle;

async fn fetch_bytes(client: &HttpClient, url: &str, options: &RequestOptions) -> Result<Vec<u8>, DownloadError> {
    let response = client.send(client.get(url, options, None)).await?;
    if !response.status().is_success() {
        return Err(headers::error_from_response(response).await);
    }
    Ok(response.bytes().await?.to_vec())
}

/// One `WebVTT` file from an HLS subtitle playlist's segments: the first header, then every segment's cues.
pub fn join_webvtt(parts: &[String]) -> String {
    let mut out = String::new();
    for (i, raw) in parts.iter().enumerate() {
        let text = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        if i == 0 {
            out.push_str(text.trim_end());
        } else {
            out.push_str(text.split_once("\n\n").map_or("", |(_, cues)| cues).trim());
        }
        out.push_str("\n\n");
    }
    out
}

/// Saves a subtitle next to `base` (`<base>.sub<index>.vtt` or `.srt`); a playlist of `WebVTT` segments is joined
/// into one file. Returns the file.
pub async fn fetch_subtitle(
    client: &HttpClient,
    subtitle: &Subtitle,
    options: &RequestOptions,
    base: &Path,
    index: usize,
) -> Result<PathBuf, DownloadError> {
    let srt = subtitle
        .url
        .split('?')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .ends_with(".srt");
    let mut name = base.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".sub{index}.{}", if srt { "srt" } else { "vtt" }));
    let file = base.with_file_name(name);
    let body = fetch_bytes(client, &subtitle.url, options).await?;
    let text = String::from_utf8_lossy(&body);
    let data = if hls::is_playlist(&text) {
        let Playlist::Media(media) = hls::parse(&text, &subtitle.url) else {
            return Err(DownloadError::Unknown("The subtitle playlist has no segments".into()));
        };
        let mut parts = Vec::new();
        for segment in &media.segments {
            parts.push(String::from_utf8_lossy(&fetch_bytes(client, &segment.url, options).await?).into_owned());
        }
        join_webvtt(&parts).into_bytes()
    } else {
        body
    };
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| DownloadError::Storage(e.to_string()))?;
    }
    std::fs::write(&file, data).map_err(|e| DownloadError::Storage(e.to_string()))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_webvtt_segments_under_one_header() {
        let parts = [
            "\u{feff}WEBVTT\r\n\r\n00:00:01.000 --> 00:00:02.000\r\nMerhaba\r\n".to_owned(),
            "WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n\n00:00:08.000 --> 00:00:09.000\nDunya\n".to_owned(),
        ];
        assert_eq!(
            join_webvtt(&parts),
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nMerhaba\n\n00:00:08.000 --> 00:00:09.000\nDunya\n\n"
        );
    }
}
