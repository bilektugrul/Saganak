//! What yt-dlp's `-J` answer says about a page: one video with its formats, or a list of videos.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Video(Box<VideoInfo>),
    Playlist(Playlist),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveStatus {
    #[default]
    NotLive,
    Live,
    Upcoming,
    WasLive,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VideoInfo {
    pub id: String,
    pub title: String,
    pub extractor: String,
    pub page_url: String,
    pub duration: Option<f64>,
    pub channel: Option<String>,
    pub thumbnail: Option<String>,
    pub live: LiveStatus,
    pub formats: Vec<Format>,
    pub subtitles: Vec<SubtitleTrack>,
    pub chapters: Vec<Chapter>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Https,
    Hls,
    Dash,
    /// One yt-dlp has to fetch itself (RTMP, a site's own protocol...).
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatKind {
    Video,
    Audio,
    /// Video and sound in one file.
    Muxed,
    /// A storyboard or something else with neither.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    pub id: String,
    pub ext: String,
    pub protocol: Protocol,
    pub kind: FormatKind,
    pub url: Option<String>,
    pub manifest_url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    /// Kilobits a second, video and audio together.
    pub bitrate: Option<f64>,
    pub size: Option<u64>,
    /// `size` is yt-dlp's estimate, not the server's.
    pub size_estimated: bool,
    pub language: Option<String>,
    pub note: Option<String>,
    pub hdr: bool,
    pub drm: bool,
    pub headers: BTreeMap<String, String>,
    /// Cookies the site set while yt-dlp read the page, as a `Cookie` header ("a=1; b=2"); `TikTok` needs them.
    pub cookies: Option<String>,
    /// A DASH format's segments, when yt-dlp lists them.
    pub fragments: Vec<Fragment>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fragment {
    pub url: String,
    pub duration: Option<f64>,
}

impl Format {
    pub const fn has_video(&self) -> bool {
        matches!(self.kind, FormatKind::Video | FormatKind::Muxed)
    }

    pub const fn has_audio(&self) -> bool {
        matches!(self.kind, FormatKind::Audio | FormatKind::Muxed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleFile {
    pub ext: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleTrack {
    pub language: String,
    pub name: Option<String>,
    /// Made by the site's speech recognition or translation.
    pub automatic: bool,
    pub files: Vec<SubtitleFile>,
}

impl SubtitleTrack {
    /// The file to fetch: SRT, else `WebVTT`, else the first.
    pub fn best(&self) -> Option<&SubtitleFile> {
        ["srt", "vtt"]
            .iter()
            .find_map(|ext| self.files.iter().find(|f| f.ext == *ext))
            .or_else(|| self.files.first())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    pub id: String,
    pub title: String,
    pub channel: Option<String>,
    pub count: Option<u64>,
    pub entries: Vec<PlaylistEntry>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistEntry {
    /// The entry's place in the whole list (1 based), when yt-dlp says it.
    pub number: Option<u64>,
    pub id: String,
    pub url: String,
    pub title: Option<String>,
    pub duration: Option<f64>,
    pub channel: Option<String>,
    /// False for private, removed or members-only entries.
    pub available: bool,
}

#[derive(Deserialize)]
struct RawFormat {
    format_id: Option<String>,
    ext: Option<String>,
    protocol: Option<String>,
    url: Option<String>,
    manifest_url: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
    vcodec: Option<String>,
    acodec: Option<String>,
    tbr: Option<f64>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    language: Option<String>,
    format_note: Option<String>,
    dynamic_range: Option<String>,
    #[serde(default)]
    has_drm: Value,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
    cookies: Option<String>,
    fragment_base_url: Option<String>,
    #[serde(default)]
    fragments: Vec<RawFragment>,
}

/// The name=value pairs of yt-dlp's per-format cookies ("a=1; Domain=.x.com; Path=/; b=2"), without the attributes.
fn cookie_header(text: &str) -> Option<String> {
    const ATTRIBUTES: [&str; 7] = ["domain", "path", "expires", "max-age", "secure", "httponly", "samesite"];
    let pairs: Vec<&str> = text
        .split(';')
        .map(str::trim)
        .filter(|p| {
            let name = p.split('=').next().unwrap_or_default().trim().to_ascii_lowercase();
            !p.is_empty() && p.contains('=') && !ATTRIBUTES.contains(&name.as_str())
        })
        .collect();
    (!pairs.is_empty()).then(|| pairs.join("; "))
}

#[derive(Deserialize)]
struct RawFragment {
    url: Option<String>,
    path: Option<String>,
    duration: Option<f64>,
}

fn fragments(base: Option<&str>, raw: Vec<RawFragment>) -> Vec<Fragment> {
    raw.into_iter()
        .filter_map(|f| {
            let url = match (f.url, f.path, base) {
                (Some(url), _, _) => url,
                (None, Some(path), Some(base)) if !path.starts_with("http") => format!("{base}{path}"),
                (None, Some(path), _) => path,
                _ => return None,
            };
            Some(Fragment {
                url,
                duration: f.duration,
            })
        })
        .collect()
}

fn real_codec(codec: Option<String>) -> Option<String> {
    codec.filter(|c| !c.is_empty() && c != "none")
}

fn protocol(name: Option<&str>) -> Protocol {
    match name.unwrap_or("https").split('+').next().unwrap_or_default() {
        "https" | "http" => Protocol::Https,
        "m3u8" | "m3u8_native" => Protocol::Hls,
        "http_dash_segments" | "dash" => Protocol::Dash,
        _ => Protocol::Other,
    }
}

impl From<RawFormat> for Format {
    fn from(raw: RawFormat) -> Self {
        let none = |c: &Option<String>| c.as_deref() == Some("none");
        let (video_none, audio_none) = (none(&raw.vcodec), none(&raw.acodec));
        let vcodec = real_codec(raw.vcodec);
        let acodec = real_codec(raw.acodec);
        let kind = match (
            vcodec.is_some() || (!video_none && raw.height.is_some()),
            acodec.is_some(),
        ) {
            (true, false) if audio_none => FormatKind::Video,
            (true, _) => FormatKind::Muxed,
            (false, true) => FormatKind::Audio,
            (false, false) if video_none && !audio_none => FormatKind::Audio,
            (false, false) => FormatKind::Other,
        };
        let size = raw.filesize.or(raw.filesize_approx);
        let fragments = fragments(raw.fragment_base_url.as_deref(), raw.fragments);
        Self {
            id: raw.format_id.unwrap_or_default(),
            ext: raw.ext.unwrap_or_default(),
            protocol: protocol(raw.protocol.as_deref()),
            kind,
            url: raw.url,
            manifest_url: raw.manifest_url,
            width: raw.width,
            height: raw.height,
            fps: raw.fps,
            vcodec,
            acodec,
            bitrate: raw.tbr,
            size,
            size_estimated: raw.filesize.is_none() && size.is_some(),
            language: raw.language,
            note: raw.format_note,
            hdr: raw.dynamic_range.as_deref().is_some_and(|r| r != "SDR"),
            drm: raw.has_drm.as_bool().unwrap_or(false) || raw.has_drm.as_str() == Some("maybe"),
            headers: raw.http_headers,
            cookies: raw.cookies.as_deref().and_then(cookie_header),
            fragments,
        }
    }
}

#[derive(Deserialize)]
struct RawSubtitle {
    ext: Option<String>,
    url: Option<String>,
    name: Option<String>,
}

fn subtitle_tracks(map: Option<&Value>, automatic: bool) -> Vec<SubtitleTrack> {
    let Some(Value::Object(map)) = map else {
        return Vec::new();
    };
    map.iter()
        .filter(|(lang, _)| lang.as_str() != "live_chat")
        .filter_map(|(lang, files)| {
            let files: Vec<RawSubtitle> = serde_json::from_value(files.clone()).ok()?;
            let name = files.iter().find_map(|f| f.name.clone());
            let files: Vec<SubtitleFile> = files
                .into_iter()
                .filter_map(|f| {
                    Some(SubtitleFile {
                        ext: f.ext?,
                        url: f.url?,
                    })
                })
                .collect();
            (!files.is_empty()).then(|| SubtitleTrack {
                language: lang.clone(),
                name,
                automatic,
                files,
            })
        })
        .collect()
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn live_status(v: &Value) -> LiveStatus {
    match v.get("live_status").and_then(Value::as_str) {
        Some("is_live") => LiveStatus::Live,
        Some("is_upcoming") => LiveStatus::Upcoming,
        Some("was_live" | "post_live") => LiveStatus::WasLive,
        _ if v.get("is_live").and_then(Value::as_bool) == Some(true) => LiveStatus::Live,
        _ => LiveStatus::NotLive,
    }
}

fn video(v: &Value) -> VideoInfo {
    let formats = match v.get("formats") {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|f| serde_json::from_value::<RawFormat>(f.clone()).ok())
            .map(Format::from)
            .collect(),
        _ => serde_json::from_value::<RawFormat>(v.clone()).map_or_default(|f| vec![Format::from(f)]),
    };
    let chapters = v.get("chapters").and_then(Value::as_array).map_or_default(|list| {
        list.iter()
            .filter_map(|c| {
                Some(Chapter {
                    start: c.get("start_time")?.as_f64()?,
                    end: c.get("end_time")?.as_f64()?,
                    title: text(c, "title").unwrap_or_default(),
                })
            })
            .collect()
    });
    let mut subtitles = subtitle_tracks(v.get("subtitles"), false);
    subtitles.extend(subtitle_tracks(v.get("automatic_captions"), true));
    VideoInfo {
        id: text(v, "id").unwrap_or_default(),
        title: text(v, "title").or_else(|| text(v, "fulltitle")).unwrap_or_default(),
        extractor: text(v, "extractor_key")
            .or_else(|| text(v, "extractor"))
            .unwrap_or_default(),
        page_url: text(v, "webpage_url")
            .or_else(|| text(v, "original_url"))
            .unwrap_or_default(),
        duration: v.get("duration").and_then(Value::as_f64),
        channel: text(v, "channel").or_else(|| text(v, "uploader")),
        thumbnail: text(v, "thumbnail"),
        live: live_status(v),
        formats,
        subtitles,
        chapters,
    }
}

/// Titles flat lists give entries that can't be watched, which often come without an `availability`.
const HIDDEN_TITLES: [&str; 4] = [
    "[Private video]",
    "[Deleted video]",
    "[Unavailable video]",
    "[Removed video]",
];

/// One entry of a flat list: an item of `-J`'s `entries`, or one line of `-j`.
pub fn playlist_entry(e: &Value) -> Option<PlaylistEntry> {
    let url = text(e, "url").or_else(|| text(e, "webpage_url"))?;
    let availability = e.get("availability").and_then(Value::as_str);
    let title = text(e, "title");
    Some(PlaylistEntry {
        number: e.get("playlist_index").and_then(Value::as_u64),
        id: text(e, "id").unwrap_or_default(),
        url,
        duration: e.get("duration").and_then(Value::as_f64),
        channel: text(e, "channel").or_else(|| text(e, "uploader")),
        available: !matches!(
            availability,
            Some("private" | "premium_only" | "subscriber_only" | "needs_auth")
        ) && !title.as_deref().is_some_and(|t| HIDDEN_TITLES.contains(&t)),
        title,
    })
}

fn playlist(v: &Value) -> Playlist {
    let entries = v.get("entries").and_then(Value::as_array).map_or_default(|list| {
        list.iter()
            .filter(|e| !e.is_null())
            .filter_map(playlist_entry)
            .collect()
    });
    Playlist {
        id: text(v, "id").unwrap_or_default(),
        title: text(v, "title").unwrap_or_default(),
        channel: text(v, "channel").or_else(|| text(v, "uploader")),
        count: v.get("playlist_count").and_then(Value::as_u64),
        entries,
    }
}

/// Reads yt-dlp's `-J` answer.
pub fn parse(json: &str) -> Result<Page, serde_json::Error> {
    let v: Value = serde_json::from_str(json)?;
    Ok(match v.get("_type").and_then(Value::as_str) {
        Some("playlist" | "multi_video") => Page::Playlist(playlist(&v)),
        _ => Page::Video(Box::new(video(&v))),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_cookie_pairs_without_attributes() {
        let text = "ttwid=1%7Cx; Domain=.tiktok.com; Path=/; Expires=1797; HttpOnly; tt_chain_token=abc; Secure";
        assert_eq!(
            super::cookie_header(text).as_deref(),
            Some("ttwid=1%7Cx; tt_chain_token=abc")
        );
        assert_eq!(super::cookie_header("Path=/"), None);
    }

    use super::*;

    fn youtube() -> VideoInfo {
        match parse(include_str!("../tests/data/youtube.json")).unwrap() {
            Page::Video(v) => *v,
            Page::Playlist(_) => panic!("a video"),
        }
    }

    #[test]
    fn reads_a_youtube_video() {
        let v = youtube();
        assert_eq!(v.id, "jNQXAC9IVRw");
        assert_eq!(v.title, "Me at the zoo");
        assert_eq!(v.extractor, "Youtube");
        assert_eq!(v.channel.as_deref(), Some("jawed"));
        assert_eq!(v.duration, Some(19.0));
        assert_eq!(v.live, LiveStatus::NotLive);
        assert_eq!(v.chapters.len(), 3);
        assert!(v.chapters[0].start < v.chapters[0].end);
        assert!(v.subtitles.iter().any(|s| s.language == "en" && !s.automatic));
        assert!(v.subtitles.iter().any(|s| s.automatic));
    }

    #[test]
    fn tells_video_audio_and_protocol_apart() {
        let v = youtube();
        let audio = v.formats.iter().find(|f| f.id == "140").unwrap();
        assert_eq!(audio.kind, FormatKind::Audio);
        assert_eq!(audio.protocol, Protocol::Https);
        assert_eq!(audio.size, Some(309_288));
        assert!(!audio.size_estimated);
        let video = v.formats.iter().find(|f| f.id == "133").unwrap();
        assert_eq!(video.kind, FormatKind::Video);
        assert_eq!(video.height, Some(240));
        assert!(!video.hdr);
        let hls = v.formats.iter().find(|f| f.id == "229").unwrap();
        assert_eq!(hls.protocol, Protocol::Hls);
        assert!(!hls.headers.is_empty());
        assert!(v.formats.iter().all(|f| !f.drm));
        let sb = v.formats.iter().filter(|f| f.kind == FormatKind::Other).count();
        assert!(v.formats.len() - sb >= 20);
    }

    #[test]
    fn reads_a_channel_list() {
        let Page::Playlist(p) = parse(include_str!("../tests/data/channel.json")).unwrap() else {
            panic!("a list")
        };
        assert_eq!(p.title, "YouTube - Videos");
        assert_eq!(p.entries.len(), 5);
        assert!(p.entries.iter().all(|e| e.url.contains("youtube.com/") && e.available));
        assert!(p.entries[0].duration.is_some());
    }

    #[test]
    fn joins_dash_fragments_to_their_base() {
        let Page::Video(v) = parse(r#"{"id":"x","formats":[{"format_id":"d","protocol":"http_dash_segments","vcodec":"avc1","acodec":"none","height":720,
            "fragment_base_url":"https://cdn/v/","fragments":[{"path":"init.mp4"},{"path":"s1.m4s","duration":4.0},{"url":"https://other/s2.m4s","duration":4.0}]}]}"#).unwrap() else {
            panic!()
        };
        let f = &v.formats[0];
        assert_eq!(f.protocol, Protocol::Dash);
        let urls: Vec<&str> = f.fragments.iter().map(|x| x.url.as_str()).collect();
        assert_eq!(
            urls,
            ["https://cdn/v/init.mp4", "https://cdn/v/s1.m4s", "https://other/s2.m4s"]
        );
    }

    #[test]
    fn prefers_srt_then_vtt_subtitles() {
        let t = SubtitleTrack {
            language: "en".into(),
            name: None,
            automatic: false,
            files: vec![
                SubtitleFile {
                    ext: "json3".into(),
                    url: "a".into(),
                },
                SubtitleFile {
                    ext: "vtt".into(),
                    url: "b".into(),
                },
            ],
        };
        assert_eq!(t.best().unwrap().url, "b");
    }

    #[test]
    fn reads_a_single_file_answer_without_formats() {
        let Page::Video(v) = parse(r#"{"id":"x","title":"T","url":"https://a/b.mp4","ext":"mp4","vcodec":"h264","acodec":"aac","has_drm":"maybe"}"#).unwrap() else {
            panic!()
        };
        assert_eq!(v.formats.len(), 1);
        assert_eq!(v.formats[0].kind, FormatKind::Muxed);
        assert!(v.formats[0].drm);
    }
}
