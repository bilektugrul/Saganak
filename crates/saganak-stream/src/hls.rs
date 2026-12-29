use std::sync::LazyLock;

use regex::Regex;

use crate::model::{ByteRange, Init, Key, Media, Segment};

pub const MIME: &str = "application/vnd.apple.mpegurl";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub url: String,
    pub bandwidth: u64,
    pub resolution: Option<String>,
    pub codecs: Option<String>,
    pub audio_group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendition {
    pub kind: String,
    pub group_id: Option<String>,
    pub name: Option<String>,
    pub url: Option<String>,
    pub language: Option<String>,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Master {
    pub variants: Vec<Variant>,
    pub renditions: Vec<Rendition>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Playlist {
    Master(Master),
    Media(Media),
}

/// Playlists often wear other names (".txt", no extension); the text starts with `#EXTM3U`.
pub fn is_playlist(text: &str) -> bool {
    text.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n'])
        .starts_with("#EXTM3U")
}

#[allow(clippy::case_sensitive_file_extension_comparisons)]
pub fn looks_like_hls(url: &str, mime: Option<&str>) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    path.ends_with(".m3u8")
        || path.ends_with(".m3u")
        || mime.is_some_and(|m| m.to_ascii_lowercase().contains("mpegurl"))
}

static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([A-Z0-9-]+)=("[^"]*"|[^,]*)"#).expect("valid pattern"));

fn attrs(line: &str) -> Vec<(String, String)> {
    let body = line.split_once(':').map_or("", |(_, b)| b);
    ATTR.captures_iter(body)
        .map(|c| (c[1].to_owned(), c[2].trim_matches('"').to_owned()))
        .collect()
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

pub(crate) fn resolve(base: &str, reference: &str) -> String {
    let reference = reference.trim();
    url::Url::parse(base)
        .and_then(|b| b.join(reference))
        .map_or_else(|_| reference.to_owned(), String::from)
}

fn hex_iv(text: &str) -> Option<[u8; 16]> {
    let h = text.trim_start_matches("0x").trim_start_matches("0X");
    if h.is_empty() || !h.len().is_multiple_of(2) || h.len() > 32 {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok())
        .collect();
    let bytes = bytes?;
    let mut iv = [0u8; 16];
    iv[16 - bytes.len()..].copy_from_slice(&bytes);
    Some(iv)
}

pub fn parse(text: &str, base: &str) -> Playlist {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.iter().any(|l| l.starts_with("#EXT-X-STREAM-INF")) {
        Playlist::Master(parse_master(&lines, base))
    } else {
        Playlist::Media(parse_media(&lines, base))
    }
}

fn parse_master(lines: &[&str], base: &str) -> Master {
    let mut variants = Vec::new();
    let mut renditions = Vec::new();
    let mut pending: Option<Vec<(String, String)>> = None;
    for line in lines {
        if line.starts_with("#EXT-X-STREAM-INF") {
            pending = Some(attrs(line));
        } else if line.starts_with("#EXT-X-MEDIA:") {
            let a = attrs(line);
            renditions.push(Rendition {
                kind: attr(&a, "TYPE").unwrap_or_default().to_owned(),
                group_id: attr(&a, "GROUP-ID").map(str::to_owned),
                name: attr(&a, "NAME").map(str::to_owned),
                url: attr(&a, "URI").map(|u| resolve(base, u)),
                language: attr(&a, "LANGUAGE").map(str::to_owned),
                is_default: attr(&a, "DEFAULT").is_some_and(|d| d.eq_ignore_ascii_case("YES")),
            });
        } else if line.starts_with('#') {
        } else if let Some(a) = pending.take() {
            variants.push(Variant {
                url: resolve(base, line),
                bandwidth: attr(&a, "BANDWIDTH")
                    .or_else(|| attr(&a, "AVERAGE-BANDWIDTH"))
                    .and_then(|b| b.parse().ok())
                    .unwrap_or(0),
                resolution: attr(&a, "RESOLUTION").map(str::to_owned),
                codecs: attr(&a, "CODECS").map(str::to_owned),
                audio_group: attr(&a, "AUDIO").map(str::to_owned),
            });
        }
    }
    drop_false_qualities(&mut variants);
    Master { variants, renditions }
}

fn height(v: &Variant) -> Option<u32> {
    v.resolution.as_deref()?.split(['x', 'X']).nth(1)?.trim().parse().ok()
}

/// Whether the address names the height: `…/720p.m3u8`.
fn names_height(url: &str, height: u32) -> bool {
    let name = format!("{height}p");
    url.match_indices(&name)
        .any(|(at, _)| !url[..at].ends_with(|c: char| c.is_ascii_digit()))
}

/// Some sites list one file as several qualities; the one its address names is the true one.
fn drop_false_qualities(variants: &mut Vec<Variant>) {
    let named: Vec<(String, u32)> = variants
        .iter()
        .filter_map(|v| Some((v.url.clone(), height(v)?)))
        .filter(|(url, h)| names_height(url, *h))
        .collect();
    variants.retain(|v| {
        let truth = named.iter().find(|(url, _)| *url == v.url);
        truth.is_none_or(|(_, h)| height(v) == Some(*h))
    });
}

/// `length@offset`; without an offset the range follows the previous one.
fn parse_range(value: &str, previous_end: u64) -> Option<ByteRange> {
    let (length, offset) = match value.split_once('@') {
        Some((l, o)) => (l.trim().parse::<u64>().ok()?, o.trim().parse().ok()?),
        None => (value.trim().parse::<u64>().ok()?, previous_end),
    };
    (length > 0).then(|| (offset, offset + length - 1))
}

fn parse_media(lines: &[&str], base: &str) -> Media {
    let mut segments = Vec::new();
    let mut sequence = 0u64;
    let mut duration = 0.0;
    let mut key: Option<Key> = None;
    let mut init: Option<Init> = None;
    let mut range = None;
    let mut last_range_end = 0;
    let mut end_list = false;
    let mut mirrors: Vec<String> = Vec::new();
    for line in lines {
        let value = line.split_once(':').map_or("", |(_, v)| v);
        if line.starts_with("#NP-HOSTS:") || line.starts_with("#NP-FB:") {
            for host in value.split('|').map(str::trim).filter(|h| h.starts_with("http")) {
                if !mirrors.iter().any(|m| m == host) {
                    mirrors.push(host.to_owned());
                }
            }
        } else if line.starts_with("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = value.trim().parse().unwrap_or(0);
        } else if line.starts_with("#EXTINF:") {
            duration = value
                .split(',')
                .next()
                .and_then(|d| d.trim().parse().ok())
                .unwrap_or(0.0);
        } else if line.starts_with("#EXT-X-KEY:") {
            let a = attrs(line);
            let method = attr(&a, "METHOD").unwrap_or_default().to_ascii_uppercase();
            key = (!method.is_empty() && method != "NONE").then(|| Key {
                method,
                uri: attr(&a, "URI").map(|u| resolve(base, u)),
                iv: attr(&a, "IV").and_then(hex_iv),
            });
        } else if line.starts_with("#EXT-X-MAP:") {
            let a = attrs(line);
            if let Some(uri) = attr(&a, "URI") {
                init = Some(Init {
                    url: resolve(base, uri),
                    range: attr(&a, "BYTERANGE").and_then(|r| parse_range(r, 0)),
                });
            }
        } else if line.starts_with("#EXT-X-BYTERANGE:") {
            range = parse_range(value, last_range_end);
        } else if line.starts_with("#EXT-X-ENDLIST") {
            end_list = true;
        } else if !line.starts_with('#') {
            segments.push(Segment {
                url: resolve(base, line),
                duration,
                sequence,
                key: key.clone(),
                range,
            });
            if let Some((_, last)) = range {
                last_range_end = last + 1;
            }
            sequence += 1;
            duration = 0.0;
            range = None;
        }
    }
    let extension = if init.is_some() { "mp4" } else { "ts" }.to_owned();
    if mirrors.len() < 2 {
        mirrors.clear();
    }
    Media {
        segments,
        end_list,
        init,
        extension,
        mirrors,
    }
}

/// The quality's audio group has audio tracks with their own playlists; audio then comes from those.
pub fn has_separate_audio(v: &Variant, master: &Master) -> bool {
    let Some(group) = &v.audio_group else { return false };
    master
        .renditions
        .iter()
        .any(|r| r.kind == "AUDIO" && r.group_id.as_ref() == Some(group) && r.url.is_some())
}

/// With separate audio, whether the quality may lack its own audio. The codec list doesn't prove it (some sites write
/// "mp4a" for silent video); it only picks a quality that may hold audio when there's no ffmpeg.
pub fn needs_separate_audio(v: &Variant, master: &Master) -> bool {
    if !has_separate_audio(v, master) {
        return false;
    }
    let Some(codecs) = &v.codecs else { return true };
    let codecs = codecs.to_ascii_lowercase();
    !["mp4a", "ac-3", "ec-3", "opus", "mp3"]
        .iter()
        .any(|c| codecs.contains(c))
}

/// The quality's separate audio tracks, the default first.
pub fn audio_tracks(v: &Variant, master: &Master) -> Vec<Rendition> {
    let Some(group) = &v.audio_group else { return Vec::new() };
    let mut out: Vec<Rendition> = Vec::new();
    for r in &master.renditions {
        if r.kind == "AUDIO"
            && r.group_id.as_ref() == Some(group)
            && r.url.is_some()
            && !out.iter().any(|o| o.url == r.url)
        {
            out.push(r.clone());
        }
    }
    out.sort_by_key(|r| !r.is_default);
    out
}

/// The highest-bandwidth quality with its own audio.
pub fn best_variant(master: &Master) -> Option<&Variant> {
    master
        .variants
        .iter()
        .filter(|v| !needs_separate_audio(v, master))
        .max_by_key(|v| v.bandwidth)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_master_and_media_details() {
        let Playlist::Master(master) = parse(
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Turkish\",URI=\"aud.m3u8\"\n\
             #EXT-X-STREAM-INF:BANDWIDTH=9000000,CODECS=\"avc1.640028\",AUDIO=\"a\"\nvideo-only.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS=\"avc1.4d401f,mp4a.40.2\",AUDIO=\"a\"\nmuxed.m3u8\n",
            "https://cdn.example/path/master.m3u8",
        ) else {
            panic!("a master playlist")
        };
        assert_eq!(master.variants.len(), 2);
        assert_eq!(
            best_variant(&master).unwrap().url,
            "https://cdn.example/path/muxed.m3u8"
        );

        let Playlist::Media(media) = parse(
            "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\",IV=0x000000000000000000000000000000FF\n\
             #EXT-X-BYTERANGE:1000@0\n#EXTINF:6,\nall.m4s\n#EXT-X-BYTERANGE:500\n#EXTINF:6,\nall.m4s\n#EXT-X-ENDLIST",
            "https://cdn.example/v/list.m3u8",
        ) else {
            panic!("a media playlist")
        };
        assert_eq!(media.extension, "mp4");
        assert_eq!(media.segments[0].range, Some((0, 999)));
        assert_eq!(media.segments[1].range, Some((1000, 1499)));
        assert_eq!(media.segments[0].key.as_ref().unwrap().iv.unwrap()[15], 0xFF);
        assert_eq!(
            media.segments[0].key.as_ref().unwrap().uri.as_deref(),
            Some("https://cdn.example/v/k")
        );
        assert!((media.duration() - 12.0).abs() < 0.001);
        assert!(media.end_list);
    }

    #[test]
    fn one_file_listed_as_several_qualities_is_one() {
        let heights = |entries: &[(&str, &str)]| {
            let text = entries.iter().fold("#EXTM3U\n".to_owned(), |text, (size, url)| {
                format!("{text}#EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION={size}\n{url}\n")
            });
            let Playlist::Master(master) = parse(&text, "https://cdn.example/play.m3u8") else {
                panic!("a master playlist")
            };
            master.variants.iter().filter_map(height).collect::<Vec<_>>()
        };
        let all = |url| [("854x480", url), ("1280x720", url), ("1920x1080", url)];
        let own = [("854x480", "480p.m3u8"), ("1280x720", "720p.m3u8")];
        assert_eq!(
            [
                heights(&all("720p.m3u8")),
                heights(&all("v/1080p/index.m3u8")),
                heights(&all("index.m3u8")),
                heights(&all("1720p.m3u8")),
                heights(&own),
            ],
            [
                vec![720],
                vec![1080],
                vec![480, 720, 1080],
                vec![480, 720, 1080],
                vec![480, 720]
            ]
        );
    }

    #[test]
    fn reads_mirror_hosts_and_recognises_playlists() {
        let Playlist::Media(media) = parse(
            "#EXTM3U\n#NP-HOSTS:https://a/f|https://b/f\n#NP-FB:https://c/f\n#EXTINF:4,\nhttps://a/f/0.jpg\n",
            "https://a/list.txt",
        ) else {
            panic!("a media playlist")
        };
        assert_eq!(media.mirrors, ["https://a/f", "https://b/f", "https://c/f"]);
        assert!(!media.end_list);
        assert!(is_playlist("\u{feff}\n#EXTM3U\n"));
        assert!(!is_playlist("hello"));
        assert!(looks_like_hls("https://x/a.M3U8?t=1", None));
        assert!(looks_like_hls("https://x/a", Some("application/x-mpegURL")));
    }
}
