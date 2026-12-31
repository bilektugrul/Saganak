//! The messages, as the Firefox extension sends them.

use std::collections::BTreeMap;
use std::time::Duration;

use saganak_domain::output::OutputSpec;
use saganak_domain::request::{PageSource, RequestOptions, StreamChoice, Subtitle};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Message {
    /// Bring the window to front.
    Show,
    Ping,
    Add(AddMessage),
    /// Send the links to a paired device; `device` is an id from the ping reply. They wait there to be accepted.
    #[serde(rename = "sendTo")]
    SendTo {
        device: String,
        add: AddMessage,
    },
    /// Links the person opened on this computer: the command line, a clicked magnet link or a `.torrent` file.
    Open {
        links: Vec<String>,
    },
    /// Files the person picked in Explorer to send to a paired device.
    Share {
        files: Vec<String>,
    },
    /// The app is being uninstalled.
    Quit,
    /// The person passed a bot check in the browser; its cookies and identity go back with the check's token.
    Verified {
        token: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        cookies: Option<String>,
        #[serde(default, rename = "userAgent")]
        user_agent: Option<String>,
    },
    /// Open the "download from a page" window for the page, with what the extension found on it.
    #[serde(rename = "openPage")]
    OpenPage(PageMessage),
    /// The downloads with their progress; the reply carries them.
    List,
    /// `pause`, `resume`, `retry` or `remove` the downloads with these ids; no ids: all of them.
    Control {
        action: String,
        #[serde(default)]
        ids: Vec<i64>,
    },
    /// The qualities a video page offers, read with yt-dlp; the reply carries them in `video`.
    #[serde(rename = "videoFormats")]
    VideoFormats {
        url: String,
        #[serde(default)]
        cookies: Option<String>,
    },
    /// Download the page's quality `quality`, a place in the `videoFormats` reply's list.
    #[serde(rename = "videoDownload")]
    VideoDownload {
        url: String,
        quality: usize,
        #[serde(default)]
        cookies: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        browser: Option<String>,
    },
}

impl Message {
    /// Says which browser it came from.
    pub fn set_browser(&mut self, name: String) {
        match self {
            Self::Add(AddMessage { browser, .. })
            | Self::OpenPage(PageMessage { browser, .. })
            | Self::VideoDownload { browser, .. } => *browser = Some(name),
            _ => {}
        }
    }

    /// How long the app may take to answer; the video messages wait for yt-dlp to read the page.
    pub fn wait(&self) -> Duration {
        Duration::from_secs(match self {
            Self::VideoFormats { .. } | Self::VideoDownload { .. } => 60,
            _ => 10,
        })
    }
}

/// A video page as the extension's menu shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoOffer {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u64>,
    pub qualities: Vec<VideoQuality>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoQuality {
    /// "Recommended · 1080p60 · VP9 · Opus 160 kbps · 245 MB".
    pub label: String,
    pub ext: String,
    #[serde(default)]
    pub audio_only: bool,
}

/// One download as the command line and the remote control see it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadInfo {
    pub id: i64,
    pub name: String,
    pub url: String,
    /// The status name, as stored: `DOWNLOADING`, `PAUSED`, `COMPLETED`, …
    pub status: String,
    pub downloaded: u64,
    #[serde(default)]
    pub total: Option<u64>,
    /// Bytes per second while it runs.
    #[serde(default)]
    pub speed: u64,
    /// It waits for a network its rule allows, not for a connection.
    #[serde(default)]
    pub rule_waits: bool,
}

/// A page and its videos; `focus` says what to show first (`"clip"` for the part picker).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageMessage {
    pub page: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub focus: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddMessage {
    #[serde(default)]
    pub items: Vec<Item>,
    /// Queue the links at once instead of opening the add window (the remote control sends this).
    #[serde(default)]
    pub direct: bool,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// The browser it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub url: String,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default)]
    pub stream: Option<ItemStream>,
    /// How the file should come out: another container, audio only, a part.
    #[serde(default)]
    pub output: Option<OutputSpec>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    /// The video's length; the extension sends it in seconds.
    #[serde(
        default,
        rename = "duration",
        deserialize_with = "seconds_ms",
        serialize_with = "ms_seconds"
    )]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    /// `user:password`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basic_auth: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mirrors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checksum: Option<String>,
    /// The chosen quality of a video page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageSource>,
    /// A torrent file, in Base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent: Option<String>,
}

/// The extension's choice for a stream: the quality (a variant address), audio track names (none: all) and subtitles.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemStream {
    #[serde(default)]
    pub video: Option<String>,
    #[serde(default, deserialize_with = "number_or_text")]
    pub bandwidth: u64,
    #[serde(default)]
    pub audio: Option<Vec<String>>,
    #[serde(default)]
    pub subtitles: Vec<ItemSubtitle>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSubtitle {
    pub url: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub selected: bool,
}

fn seconds_ms<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let seconds = Option::<f64>::deserialize(d)?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(seconds
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| (s * 1000.0).round() as u64))
}

#[allow(clippy::ref_option, clippy::trivially_copy_pass_by_ref)]
fn ms_seconds<S: serde::Serializer>(ms: &Option<u64>, s: S) -> Result<S::Ok, S::Error> {
    #[allow(clippy::cast_precision_loss)]
    ms.map(|ms| ms as f64 / 1000.0).serialize(s)
}

fn number_or_text<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Number(u64),
        Float(f64),
        Text(String),
        Nothing(()),
    }
    Ok(match Either::deserialize(d)? {
        Either::Number(n) => n,
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Either::Float(f) => f.max(0.0) as u64,
        Either::Text(t) => t.trim().parse().unwrap_or(0),
        Either::Nothing(()) => 0,
    })
}

/// The answer the app gives on the pipe, and the host gives the extension.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    /// It was taken and waits for the person's answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// What the app can make, so the extension offers only that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    /// The app's accent colour (`#rrggbb`), so the extension matches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// With a ping: the code of the app's language, which the extension follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<Vec<DownloadInfo>>,
    /// With the downloads: how many requests wait to be accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoOffer>,
    /// With a ping: the paired devices links can be sent to, when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices: Option<Vec<DeviceInfo>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

/// Containers the app's ffmpeg can make (`"MP3"`, …), and whether it can cut exactly.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct Capabilities {
    pub ffmpeg: bool,
    #[serde(default)]
    pub containers: Vec<String>,
    #[serde(default)]
    pub precise_cut: bool,
    /// The app takes magnet links and `.torrent` files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub torrent: bool,
    /// The user wants the browser to handle magnet links.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leave_magnets: bool,
}

impl Reply {
    pub fn ok() -> Self {
        Self {
            ok: true,
            ..Self::default()
        }
    }

    pub fn error(reason: &str) -> Self {
        Self {
            ok: false,
            error: Some(reason.to_owned()),
            ..Self::default()
        }
    }
}

/// What the add window opens with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddRequest {
    pub text: String,
    pub options: RequestOptions,
    pub file_name: Option<String>,
    pub source: Option<String>,
    pub stream: Option<StreamChoice>,
    /// Subtitles on the page that can still be chosen.
    pub subtitle_options: Vec<Subtitle>,
    pub output: Option<OutputSpec>,
    pub thumbnail: Option<String>,
    pub duration_ms: Option<u64>,
}

fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}

pub const MAX_URL: usize = 16 * 1024;

/// Whether it is a web, FTP or magnet link; a path or a `file:` address could make the app read this computer's or a
/// share's files.
pub fn web_link(url: &str) -> bool {
    let url = url.trim();
    if url.len() > MAX_URL || url.chars().any(char::is_control) {
        return false;
    }
    if url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("magnet:?")) {
        return true;
    }
    url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "ftp") && u.host_str().is_some())
}

/// Media servers of video sites, each with the hosts of the pages they play on. Their links are swapped for the
/// video page: `YouTube`'s answer in its own streaming format rather than with a file, and `TikTok`'s only with the
/// page's cookies, while yt-dlp reads the page.
const MEDIA_SERVERS: [(&[&str], &[&str]); 2] = [
    (&["googlevideo.com"], &["youtube.com", "youtu.be"]),
    (
        &["tiktokcdn.com", "tiktokcdn-us.com", "tiktokv.com", "tiktok.com"],
        &["www.tiktok.com", "m.tiktok.com"],
    ),
];

fn on(host: &str, sites: &[&str]) -> bool {
    sites
        .iter()
        .any(|site| host == *site || host.ends_with(&format!(".{site}")))
}

impl Item {
    /// The link to download: a video site's media link is swapped for the page it was played on.
    pub fn link(&self) -> &str {
        let url = self.url.trim();
        let (Some(url_host), Some(page)) = (host(url), self.referer.as_deref().map(str::trim)) else {
            return url;
        };
        let Some(page_host) = host(page) else { return url };
        let swapped = MEDIA_SERVERS
            .iter()
            .any(|(media, pages)| on(&url_host, media) && !pages.contains(&url_host.as_str()) && on(&page_host, pages));
        if swapped { page } else { url }
    }
}

fn nonblank(s: Option<&String>) -> Option<String> {
    s.map(|s| s.trim()).filter(|s| !s.is_empty()).map(str::to_owned)
}

impl ItemSubtitle {
    fn subtitle(&self) -> Subtitle {
        Subtitle {
            url: self.url.clone(),
            label: nonblank(self.label.as_ref()),
            language: nonblank(self.language.as_ref()),
            is_default: false,
        }
    }
}

impl ItemStream {
    pub fn choice(&self) -> StreamChoice {
        StreamChoice {
            video: nonblank(self.video.as_ref()),
            video_bandwidth: self.bandwidth,
            audio: self.audio.clone(),
            subtitles: self
                .subtitles
                .iter()
                .filter(|t| t.selected)
                .map(ItemSubtitle::subtitle)
                .collect(),
        }
    }
}

impl From<&StreamChoice> for ItemStream {
    fn from(c: &StreamChoice) -> Self {
        Self {
            video: c.video.clone(),
            bandwidth: c.video_bandwidth,
            audio: c.audio.clone(),
            subtitles: c
                .subtitles
                .iter()
                .map(|s| ItemSubtitle {
                    url: s.url.clone(),
                    label: s.label.clone(),
                    language: s.language.clone(),
                    selected: true,
                })
                .collect(),
        }
    }
}

impl AddMessage {
    /// The add window's request; `None` without any address. Cookies go along only when every item is from the same
    /// server, so one server's cookies never reach another.
    pub fn request(&self) -> Option<AddRequest> {
        let items: Vec<&Item> = self.items.iter().filter(|i| !i.url.trim().is_empty()).collect();
        if items.is_empty() {
            return None;
        }
        let hosts: std::collections::BTreeSet<Option<String>> = items.iter().map(|i| host(&i.url)).collect();
        let referers: std::collections::BTreeSet<&str> = items
            .iter()
            .filter_map(|i| i.referer.as_deref())
            .filter(|r| !r.is_empty())
            .collect();
        let single = (items.len() == 1).then(|| items[0]);
        let stream = single.and_then(|i| i.stream.as_ref());
        Some(AddRequest {
            text: {
                let mut urls: Vec<&str> = Vec::new();
                for url in items.iter().map(|i| i.link()) {
                    if !urls.contains(&url) {
                        urls.push(url);
                    }
                }
                urls.join("\n")
            },
            options: RequestOptions {
                user_agent: nonblank(self.user_agent.as_ref()),
                referer: (referers.len() == 1)
                    .then(|| referers.iter().next().map(|r| (*r).to_owned()))
                    .flatten(),
                cookies: if hosts.len() == 1 {
                    nonblank(items[0].cookies.as_ref())
                } else {
                    None
                },
                ..RequestOptions::default()
            },
            file_name: single.and_then(|i| nonblank(i.file_name.as_ref())),
            source: nonblank(self.title.as_ref()),
            stream: stream.map(ItemStream::choice),
            subtitle_options: stream
                .map_or_else(Vec::new, |s| s.subtitles.iter().map(ItemSubtitle::subtitle).collect()),
            output: single.and_then(|i| i.output.clone()).filter(|o| !o.is_default()),
            thumbnail: single.and_then(|i| nonblank(i.thumbnail.as_ref())),
            duration_ms: single.and_then(|i| i.duration_ms).filter(|d| *d > 0),
        })
    }

    /// Links given on the command line.
    pub fn of_urls(urls: impl IntoIterator<Item = String>) -> Self {
        Self {
            items: urls.into_iter().map(|url| Item { url, ..Item::default() }).collect(),
            ..Self::default()
        }
    }
}

impl PageMessage {
    /// The page's videos as an add message, for opening the add window.
    pub fn add(&self) -> AddMessage {
        AddMessage {
            items: self.items.clone(),
            user_agent: self.user_agent.clone(),
            title: self.title.clone(),
            direct: false,
            browser: self.browser.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_come_from_the_network() {
        for link in [
            "https://example.com/a.iso",
            " HTTP://example.com/x.torrent ",
            "ftp://example.com/a",
            "Magnet:?xt=urn:btih:abc",
        ] {
            assert!(web_link(link), "{link}");
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL));
        for other in [
            "",
            r"\\host\x.torrent",
            r"C:\a.torrent",
            "file:///C:/a.torrent",
            "file://host/x.torrent",
            "javascript:alert(1)",
            "/home/x.torrent",
            "https://example.com/a\nC:\\a.torrent",
            &long,
        ] {
            assert!(!web_link(other), "{other}");
        }
    }

    #[test]
    fn older_messages_are_still_read_and_written_the_same() {
        let text = r#"{"type":"videoDownload","url":"https://example.com/v","quality":1,"cookies":null}"#;
        let message: Message = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&message).unwrap(), text);
    }

    #[test]
    fn opened_links_and_the_browsers_name() {
        let text = r#"{"type":"open","links":["magnet:?xt=urn:btih:abc"]}"#;
        let mut open: Message = serde_json::from_str(text).unwrap();
        open.set_browser("Firefox".into());
        assert_eq!(serde_json::to_string(&open).unwrap(), text);
        let text = r#"{"type":"share","files":["C:\\Tatil 1\\şğ.jpg"]}"#;
        let share: Message = serde_json::from_str(text).unwrap();
        let files = vec![r"C:\Tatil 1\şğ.jpg".to_owned()];
        assert_eq!(share, Message::Share { files });
        assert_eq!(serde_json::to_string(&share).unwrap(), text);
        let mut add: Message = serde_json::from_str(r#"{"type":"add","items":[],"browser":"Else"}"#).unwrap();
        add.set_browser("Firefox".into());
        assert!(matches!(add, Message::Add(a) if a.browser.as_deref() == Some("Firefox")));
        let waiting = Reply {
            pending: true,
            ..Reply::ok()
        };
        assert_eq!(
            serde_json::to_string(&waiting).unwrap(),
            r#"{"ok":true,"pending":true}"#
        );
    }

    #[test]
    fn swaps_a_youtube_media_link_for_its_video_page() {
        let json = r#"{"type":"add","items":[
            {"url":"https://rr5---sn-u0g3uxax3-5qcl.googlevideo.com/videoplayback?expire=1&itag=251","referer":"https://www.youtube.com/watch?v=UVjmGVUzqaY"},
            {"url":"https://rr5---sn-u0g3uxax3-5qcl.googlevideo.com/videoplayback?expire=1&itag=137","referer":"https://www.youtube.com/watch?v=UVjmGVUzqaY"},
            {"url":"https://cdn.example.com/a.googlevideo.com.mp4","referer":"https://www.youtube.com/watch?v=x"}]}"#;
        let Ok(Message::Add(add)) = serde_json::from_str::<Message>(json) else {
            panic!("not an add message")
        };
        let r = add.request().unwrap_or_default();
        assert_eq!(
            r.text,
            "https://www.youtube.com/watch?v=UVjmGVUzqaY\nhttps://cdn.example.com/a.googlevideo.com.mp4"
        );
        let tiktok = r#"{"type":"add","items":[{"url":"https://v16-webapp-prime.tiktok.com/video/tos/a/b/?mime_type=video_mp4","referer":"https://www.tiktok.com/@/video/7719184647418154258"}]}"#;
        let Ok(Message::Add(add)) = serde_json::from_str::<Message>(tiktok) else {
            panic!("not an add message")
        };
        assert_eq!(
            add.request().unwrap_or_default().text,
            "https://www.tiktok.com/@/video/7719184647418154258"
        );
        let lone = r#"{"type":"add","items":[{"url":"https://r1.googlevideo.com/videoplayback?a=1"}]}"#;
        let Ok(Message::Add(add)) = serde_json::from_str::<Message>(lone) else {
            panic!("not an add message")
        };
        assert_eq!(
            add.request().unwrap_or_default().text,
            "https://r1.googlevideo.com/videoplayback?a=1"
        );
    }

    #[test]
    fn reads_the_extensions_add_message() {
        let json = r#"{"type":"add","items":[{"url":"https://cdn.example.com/master.m3u8","fileName":"Bölüm 1",
            "referer":"https://site.example/watch","cookies":"a=1; b=2",
            "stream":{"video":"https://cdn.example.com/720.m3u8","bandwidth":2400000,"audio":["Türkçe"],
            "subtitles":[{"url":"https://cdn.example.com/tr.vtt","label":"Türkçe","language":"tr","selected":true},
                         {"url":"https://cdn.example.com/en.vtt","label":null,"language":"en","selected":false}]}}],
            "userAgent":"Mozilla/5.0 Firefox/150.0","title":"Dizi"}"#;
        let Ok(Message::Add(add)) = serde_json::from_str::<Message>(json) else {
            panic!("not an add message")
        };
        let r = add.request().unwrap_or_default();
        assert_eq!(r.text, "https://cdn.example.com/master.m3u8");
        assert_eq!(r.file_name.as_deref(), Some("Bölüm 1"));
        assert_eq!(r.source.as_deref(), Some("Dizi"));
        assert_eq!(r.options.cookies.as_deref(), Some("a=1; b=2"));
        assert_eq!(r.options.referer.as_deref(), Some("https://site.example/watch"));
        assert_eq!(r.options.user_agent.as_deref(), Some("Mozilla/5.0 Firefox/150.0"));
        let s = r.stream.unwrap_or_default();
        assert_eq!(
            (s.video_bandwidth, s.audio),
            (2_400_000, Some(vec!["Türkçe".to_owned()]))
        );
        assert_eq!(s.subtitles.len(), 1);
        assert_eq!(r.subtitle_options.len(), 2);
    }

    #[test]
    fn cookies_stay_with_their_own_server() {
        let add = AddMessage {
            items: vec![
                Item {
                    url: "https://a.example/1".into(),
                    cookies: Some("x=1".into()),
                    ..Item::default()
                },
                Item {
                    url: "https://b.example/2".into(),
                    cookies: Some("y=2".into()),
                    ..Item::default()
                },
            ],
            ..AddMessage::default()
        };
        let r = add.request().unwrap_or_default();
        assert_eq!(r.options.cookies, None);
        assert_eq!(r.file_name, None);
        assert!(AddMessage::default().request().is_none());
    }

    #[test]
    fn reads_the_verified_message_and_odd_numbers() {
        let json = r#"{"type":"verified","token":"t1","url":"https://x.example/f","cookies":"cf=1","userAgent":"UA"}"#;
        let m: Message = serde_json::from_str(json).unwrap_or(Message::Ping);
        assert_eq!(
            m,
            Message::Verified {
                token: "t1".into(),
                url: Some("https://x.example/f".into()),
                cookies: Some("cf=1".into()),
                user_agent: Some("UA".into()),
            }
        );
        let s: ItemStream = serde_json::from_str(r#"{"bandwidth":"1200"}"#).unwrap_or_default();
        assert_eq!(s.bandwidth, 1200);
        let s: ItemStream = serde_json::from_str(r#"{"bandwidth":null}"#).unwrap_or_default();
        assert_eq!(s.bandwidth, 0);
        assert_eq!(
            serde_json::to_string(&Reply::ok()).unwrap_or_default(),
            r#"{"ok":true}"#
        );
    }

    #[test]
    fn carries_output_settings_and_pages() {
        let json = r#"{"type":"add","items":[{"url":"https://cdn.example.com/v.m3u8","thumbnail":"https://x/p.jpg",
            "duration":95.5,"output":{"container":"MP3","audio_bitrate":320,
            "clip":{"start_ms":1000,"end_ms":5000}}}]}"#;
        let Ok(Message::Add(add)) = serde_json::from_str::<Message>(json) else {
            panic!("not an add message")
        };
        let r = add.request().unwrap_or_default();
        let output = r.output.unwrap_or_default();
        assert_eq!(output.container, Some(saganak_domain::output::Container::Mp3));
        assert_eq!(output.audio_bitrate, Some(320));
        assert_eq!(output.clip.map(|c| c.length_ms()), Some(4000));
        assert_eq!(
            (r.thumbnail.as_deref(), r.duration_ms),
            (Some("https://x/p.jpg"), Some(95_500))
        );

        let page = r#"{"type":"openPage","page":"https://site.example/watch","title":"Film","focus":"clip",
            "items":[{"url":"https://cdn.example.com/v.m3u8"}]}"#;
        let Ok(Message::OpenPage(p)) = serde_json::from_str::<Message>(page) else {
            panic!("not a page message")
        };
        assert_eq!(p.focus.as_deref(), Some("clip"));
        assert_eq!(
            p.add().request().map(|r| r.text),
            Some("https://cdn.example.com/v.m3u8".into())
        );

        let reply = Reply {
            capabilities: Some(Capabilities {
                ffmpeg: true,
                containers: vec!["MP3".into()],
                precise_cut: true,
                ..Capabilities::default()
            }),
            ..Reply::ok()
        };
        let text = serde_json::to_string(&reply).unwrap_or_default();
        assert!(
            text.contains(r#""capabilities":{"ffmpeg":true,"containers":["MP3"],"preciseCut":true}"#),
            "{text}"
        );
    }

    #[test]
    fn reads_what_goes_to_another_device() {
        let json =
            r#"{"type":"sendTo","device":"ab12","add":{"items":[{"url":"https://example.org/a.zip"}],"title":null}}"#;
        let Ok(Message::SendTo { device, add }) = serde_json::from_str(json) else {
            panic!("not read")
        };
        assert_eq!((device.as_str(), add.items.len(), add.direct), ("ab12", 1, false));
    }
}
