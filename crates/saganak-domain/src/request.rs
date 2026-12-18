use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// How a download's requests are made: identity, referrer, cookies, credentials and extra headers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookies: Option<String>,
    /// Basic authentication as `user:password`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basic_auth: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Connect with a browser's TLS and HTTP/2 handshake, for servers that turn other clients away.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub browser_tls: bool,
}

impl RequestOptions {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A subtitle to embed: a `WebVTT` or SRT file, or an HLS playlist of `WebVTT` segments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subtitle {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_default: bool,
}

impl Subtitle {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            label: None,
            language: None,
            is_default: false,
        }
    }
}

/// What to take from a stream. `video` is the quality playlist's address, or failing that the quality with
/// `video_bandwidth`; with neither, the best one. `audio` names the audio tracks; all of them when `None` or when
/// none match.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamChoice {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<String>,
    #[serde(skip_serializing_if = "is_zero")]
    pub video_bandwidth: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<Subtitle>,
}

impl StreamChoice {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A video page read with yt-dlp: the formats chosen from it, looked up again by id each time the download
/// starts, since their addresses expire. `height` and `vcodec` find the nearest format when the id is gone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageSource {
    pub video: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub audio: Vec<String>,
    /// Subtitle languages to fetch.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vcodec: Option<String>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_options_serialize_to_an_empty_object() {
        assert_eq!(serde_json::to_string(&RequestOptions::default()).unwrap(), "{}");
    }

    #[test]
    fn stream_choice_round_trips() {
        let mut sub = Subtitle::new("https://x/tr.vtt");
        sub.label = Some("Türkçe".into());
        sub.is_default = true;
        let choice = StreamChoice {
            video: Some("https://x/1080.m3u8".into()),
            video_bandwidth: 5_000_000,
            audio: Some(vec!["Turkish".into()]),
            subtitles: vec![sub],
        };
        let text = serde_json::to_string(&choice).unwrap();
        assert_eq!(serde_json::from_str::<StreamChoice>(&text).unwrap(), choice);
        assert!(StreamChoice::default().is_default());
    }
}
