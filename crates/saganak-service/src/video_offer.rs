//! The qualities offered for a video page read with yt-dlp, and plain words for why a page couldn't be read.

use saganak_domain::format;
use saganak_domain::request::PageSource;
use saganak_i18n::Texts;
use saganak_net::DownloadError;
use saganak_ytdlp::choose::{Preference, Selection, choose, usable};
use saganak_ytdlp::{ExtractError, Format, VideoInfo};

use crate::helpers::HelperError;
use crate::pages::page_source;

/// One line of the quality list.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    pub source: PageSource,
    /// The file's extension: MP4 when video and sound are put together, else the format's own.
    pub ext: String,
    pub size: Option<u64>,
}

fn codec_name(codec: Option<&str>) -> String {
    let c = codec.unwrap_or_default().to_ascii_lowercase();
    let name = match c.split('.').next().unwrap_or_default() {
        "avc1" | "avc3" | "h264" => "H.264",
        "hev1" | "hvc1" | "h265" => "H.265",
        "vp09" | "vp9" => "VP9",
        "vp8" => "VP8",
        "av01" => "AV1",
        "mp4a" | "aac" => "AAC",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "mp3" => "MP3",
        "flac" => "FLAC",
        "ac-3" | "ac3" => "AC-3",
        "ec-3" | "eac3" => "E-AC-3",
        other => return other.to_uppercase(),
    };
    name.to_owned()
}

fn size_of(s: &Selection<'_>) -> Option<u64> {
    std::iter::once(s.main)
        .chain(s.audio.iter().copied())
        .map(|f| f.size)
        .sum()
}

fn video_text(f: &Format) -> String {
    let mut text = f.height.map_or_else(String::new, |h| format!("{h}p"));
    if let Some(fps) = f.fps.filter(|&fps| fps > 31.0) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let fps = fps.round() as u32;
        text.push_str(&fps.to_string());
    }
    if f.hdr {
        text.push_str(" HDR");
    }
    let codec = codec_name(f.vcodec.as_deref());
    if codec.is_empty() {
        text
    } else {
        format!("{text} · {codec}")
    }
}

fn audio_text(f: &Format) -> String {
    let codec = codec_name(f.acodec.as_deref());
    match f.bitrate {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(kbps) if kbps > 0.0 => format!("{codec} {} kbps", kbps.round() as u32),
        _ => codec,
    }
}

fn describe(s: &Selection<'_>, title: &str, decimal: char) -> String {
    let mut parts = vec![title.to_owned()];
    if s.main.has_video() {
        parts.push(video_text(s.main));
    }
    if let Some(a) = s.audio.first() {
        parts.push(audio_text(a));
    } else if !s.main.has_video() {
        parts.push(audio_text(s.main));
    }
    if let Some(size) = size_of(s) {
        let estimated = std::iter::once(s.main)
            .chain(s.audio.iter().copied())
            .any(|f| f.size_estimated);
        let text = format::bytes(size, decimal);
        parts.push(if estimated { format!("~{text}") } else { text });
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

fn choice(s: &Selection<'_>, title: &str, decimal: char) -> Choice {
    Choice {
        label: describe(s, title, decimal),
        source: page_source(s, Vec::new()),
        ext: if s.audio.is_empty() {
            s.main.ext.clone()
        } else {
            "mp4".to_owned()
        },
        size: size_of(s),
    }
}

/// The qualities to offer, the default (by the settings) first: then the most compatible, each height, and the
/// sound alone.
pub fn choices(info: &VideoInfo, pref: &Preference, t: &Texts) -> Vec<Choice> {
    let decimal = t.decimal();
    let mut out: Vec<Choice> = Vec::new();
    let push = |c: Choice, out: &mut Vec<Choice>| {
        if !out
            .iter()
            .any(|o| o.source.video == c.source.video && o.source.audio == c.source.audio)
        {
            out.push(c);
        }
    };
    if let Some(s) = choose(info, pref) {
        push(choice(&s, &t.get("video_recommended", &[]), decimal), &mut out);
    }
    let compatible = Preference {
        compatible: true,
        ..pref.clone()
    };
    if !pref.compatible
        && let Some(s) = choose(info, &compatible)
    {
        push(choice(&s, &t.get("video_compatible", &[]), decimal), &mut out);
    }
    let mut heights: Vec<u32> = info
        .formats
        .iter()
        .filter(|f| usable(f) && f.has_video())
        .filter_map(|f| f.height)
        .collect();
    heights.sort_unstable_by(|a, b| b.cmp(a));
    heights.dedup();
    for h in heights {
        let at = Preference {
            max_height: Some(h),
            ..pref.clone()
        };
        if let Some(s) = choose(info, &at).filter(|s| s.main.height == Some(h)) {
            push(choice(&s, "", decimal), &mut out);
        }
    }
    let audio = Preference {
        audio_only: true,
        ..pref.clone()
    };
    if let Some(s) = choose(info, &audio).filter(|s| !s.main.has_video()) {
        push(choice(&s, &t.get("video_sound_only", &[]), decimal), &mut out);
    }
    out
}

/// The message for a page yt-dlp couldn't read.
pub fn error_text(e: &ExtractError, t: &Texts) -> String {
    let key = match e {
        ExtractError::Unsupported => "video_error_unsupported",
        ExtractError::LoginRequired => "video_error_login",
        ExtractError::Private => "video_error_private",
        ExtractError::Unavailable => "video_error_unavailable",
        ExtractError::GeoBlocked => "video_error_country",
        ExtractError::AgeRestricted => "video_error_age",
        ExtractError::RateLimited => "video_error_busy",
        ExtractError::Drm => "video_error_drm",
        ExtractError::NotStarted => "video_error_not_started",
        ExtractError::Outdated(_) => "video_error_outdated",
        ExtractError::Network(m) => return t.get("video_error_network", &[m]),
        ExtractError::Timeout => "video_error_timeout",
        ExtractError::Stopped => "video_error_stopped",
        ExtractError::Program(m) => return t.get("video_error_program", &[m]),
        ExtractError::Other(m) => return m.clone(),
    };
    t.get(key, &[])
}

/// Why yt-dlp couldn't be installed, updated or removed.
pub fn helper_error_text(e: &HelperError, t: &Texts) -> String {
    let key = match e {
        HelperError::Unsupported => "helper_unsupported",
        HelperError::NoSpace => "helper_no_space",
        HelperError::Busy => "helper_busy",
        HelperError::WontStart(m) => return t.get("helper_wont_start", &[m]),
        HelperError::Interrupted => "helper_interrupted",
        HelperError::Verify(_) => "helper_signature",
        HelperError::Net(DownloadError::Http { code: 403 | 429, .. }) => "helper_refused",
        HelperError::Net(e) => return t.get("helper_network", &[e]),
        HelperError::MissingAsset(_) | HelperError::Storage(_) => return e.to_string(),
    };
    t.get(key, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_errors_read_in_both_languages() {
        let (en, tr) = (Texts::new("en"), Texts::new("tr"));
        let http = |code| {
            HelperError::Net(DownloadError::Http {
                code,
                message: "HTTP".into(),
            })
        };
        assert!(helper_error_text(&http(403), &en).starts_with("GitHub is refusing"));
        assert!(helper_error_text(&http(429), &tr).starts_with("GitHub şu anda"));
        assert!(helper_error_text(&http(500), &en).starts_with("Couldn't download yt-dlp: "));
        assert!(helper_error_text(&http(500), &tr).starts_with("yt-dlp indirilemedi: "));
        let broken = HelperError::WontStart("no such module".into());
        assert!(helper_error_text(&broken, &en).ends_with("doesn't start: no such module"));
        assert!(helper_error_text(&broken, &tr).ends_with("çalışmıyor: no such module"));
        for e in [
            HelperError::Unsupported,
            HelperError::NoSpace,
            HelperError::Busy,
            HelperError::Interrupted,
        ] {
            assert_ne!(helper_error_text(&e, &en), helper_error_text(&e, &tr));
        }
        assert_eq!(helper_error_text(&HelperError::Storage("disk".into()), &tr), "disk");
    }

    #[test]
    fn page_errors_say_what_the_program_says() {
        let (en, tr) = (Texts::new("en"), Texts::new("tr"));
        for e in [
            ExtractError::Unsupported,
            ExtractError::LoginRequired,
            ExtractError::Private,
            ExtractError::Unavailable,
            ExtractError::GeoBlocked,
            ExtractError::AgeRestricted,
            ExtractError::RateLimited,
            ExtractError::Drm,
            ExtractError::NotStarted,
            ExtractError::Outdated("x".into()),
            ExtractError::Network("x".into()),
            ExtractError::Timeout,
            ExtractError::Stopped,
            ExtractError::Program("x".into()),
        ] {
            assert_eq!(error_text(&e, &en), e.to_string());
            assert_ne!(error_text(&e, &tr), e.to_string());
        }
    }

    fn youtube() -> VideoInfo {
        let json = include_str!("../../saganak-ytdlp/tests/data/youtube.json");
        match saganak_ytdlp::parse(json).unwrap() {
            saganak_ytdlp::Page::Video(v) => *v,
            saganak_ytdlp::Page::Playlist(_) => panic!(),
        }
    }

    #[test]
    fn offers_the_default_each_height_and_sound_alone() {
        let pref = Preference {
            can_mux: true,
            ..Preference::default()
        };
        let list = choices(&youtube(), &pref, &Texts::new("tr"));
        assert!(list[0].label.starts_with("Önerilen · 240p"), "{}", list[0].label);
        assert_eq!(list[0].ext, "mp4");
        let compatible = list
            .iter()
            .find(|c| c.label.starts_with("En uyumlu"))
            .unwrap_or(&list[0]);
        assert!(compatible.label.contains("H.264"), "{}", compatible.label);
        assert!(list.iter().any(|c| c.label.starts_with("144p")));
        let sound = list.last().unwrap();
        assert!(sound.label.starts_with("Yalnız ses · AAC 130 kbps"), "{}", sound.label);
        assert_eq!(sound.source.audio.len(), 0);
        assert_eq!(sound.ext, "m4a");
        let labels: std::collections::BTreeSet<&str> = list.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels.len(), list.len(), "every choice reads differently");
    }

    #[test]
    fn names_codecs_plainly() {
        assert_eq!(codec_name(Some("avc1.4D400C")), "H.264");
        assert_eq!(codec_name(Some("vp09.00.10.08")), "VP9");
        assert_eq!(codec_name(Some("av01.0.00M.08")), "AV1");
        assert_eq!(codec_name(Some("mp4a.40.2")), "AAC");
    }
}
