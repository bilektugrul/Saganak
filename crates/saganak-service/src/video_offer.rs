//! The qualities offered for a video page read with yt-dlp, and plain words for why a page couldn't be read.

use saganak_domain::format;
use saganak_domain::request::PageSource;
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
pub fn choices(info: &VideoInfo, pref: &Preference, turkish: bool, decimal: char) -> Vec<Choice> {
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
        push(
            choice(&s, if turkish { "Önerilen" } else { "Recommended" }, decimal),
            &mut out,
        );
    }
    let compatible = Preference {
        compatible: true,
        ..pref.clone()
    };
    if !pref.compatible
        && let Some(s) = choose(info, &compatible)
    {
        let title = if turkish { "En uyumlu" } else { "Most compatible" };
        push(choice(&s, title, decimal), &mut out);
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
        push(
            choice(&s, if turkish { "Yalnız ses" } else { "Sound only" }, decimal),
            &mut out,
        );
    }
    out
}

/// The message for a page yt-dlp couldn't read.
pub fn error_text(e: &ExtractError, turkish: bool) -> String {
    if !turkish {
        return e.to_string();
    }
    match e {
        ExtractError::Unsupported => "yt-dlp bu siteyi tanımıyor".into(),
        ExtractError::LoginRequired => "Site oturum açmanızı istiyor; videoyu tarayıcı eklentisiyle gönderin".into(),
        ExtractError::Private => "Video gizli".into(),
        ExtractError::Unavailable => "Video artık yok ya da erişilemiyor".into(),
        ExtractError::GeoBlocked => "Video bulunduğunuz ülkede açık değil".into(),
        ExtractError::AgeRestricted => "Video yaş sınırlı; tarayıcı eklentisiyle gönderin".into(),
        ExtractError::RateLimited => "Site çok fazla istek aldığını söylüyor; biraz sonra deneyin".into(),
        ExtractError::Drm => "Video kopya korumalı (DRM); indirilemez".into(),
        ExtractError::NotStarted => "Canlı yayın henüz başlamadı".into(),
        ExtractError::Outdated(_) => "yt-dlp sayfayı okuyamadı; güncellemek düzeltebilir".into(),
        ExtractError::Network(m) => format!("Ağ hatası: {m}"),
        ExtractError::Timeout => "yt-dlp zamanında yanıt vermedi".into(),
        ExtractError::Stopped => "Sistem yt-dlp'yi durdurdu; yeniden deneyin".into(),
        ExtractError::Program(m) => format!("yt-dlp çalıştırılamadı: {m}"),
        ExtractError::Other(m) => m.clone(),
    }
}

/// Why yt-dlp couldn't be installed, updated or removed.
pub fn helper_error_text(e: &HelperError, turkish: bool) -> String {
    let pick = |en: &str, tr: &str| if turkish { tr.to_owned() } else { en.to_owned() };
    match e {
        HelperError::Unsupported => pick(
            "This build can't run yt-dlp on this device",
            "Bu yapı yt-dlp'yi bu cihazda çalıştıramıyor",
        ),
        HelperError::NoSpace => pick(
            "Not enough free space; about 60 MB is needed",
            "Yeterli boş yer yok; yaklaşık 60 MB gerekiyor",
        ),
        HelperError::Busy => pick(
            "yt-dlp is being updated; try again in a moment",
            "yt-dlp şu anda güncelleniyor; birazdan yeniden deneyin",
        ),
        HelperError::WontStart(m) if turkish => format!("yt-dlp indirildi ama çalışmıyor: {m}"),
        HelperError::WontStart(m) => format!("yt-dlp was downloaded but doesn't start: {m}"),
        HelperError::Interrupted => pick(
            "yt-dlp couldn't be prepared in time; try again",
            "yt-dlp zamanında hazırlanamadı; yeniden deneyin",
        ),
        HelperError::Verify(_) => pick(
            "The download doesn't match its signature, so it was thrown away",
            "İnen dosya imzasıyla uyuşmuyor, bu yüzden atıldı",
        ),
        HelperError::Net(DownloadError::Http { code: 403 | 429, .. }) => pick(
            "GitHub is refusing requests for now; try again later",
            "GitHub şu anda istekleri geri çeviriyor; sonra yeniden deneyin",
        ),
        HelperError::Net(e) if turkish => format!("yt-dlp indirilemedi: {e}"),
        HelperError::Net(e) => format!("Couldn't download yt-dlp: {e}"),
        HelperError::MissingAsset(_) | HelperError::Storage(_) => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_errors_read_in_both_languages() {
        let http = |code| {
            HelperError::Net(DownloadError::Http {
                code,
                message: "HTTP".into(),
            })
        };
        assert!(helper_error_text(&http(403), false).starts_with("GitHub is refusing"));
        assert!(helper_error_text(&http(429), true).starts_with("GitHub şu anda"));
        assert!(helper_error_text(&http(500), false).starts_with("Couldn't download yt-dlp: "));
        assert!(helper_error_text(&http(500), true).starts_with("yt-dlp indirilemedi: "));
        let broken = HelperError::WontStart("no such module".into());
        assert!(helper_error_text(&broken, false).ends_with("doesn't start: no such module"));
        assert!(helper_error_text(&broken, true).ends_with("çalışmıyor: no such module"));
        for e in [
            HelperError::Unsupported,
            HelperError::NoSpace,
            HelperError::Busy,
            HelperError::Interrupted,
        ] {
            assert_ne!(helper_error_text(&e, false), helper_error_text(&e, true));
        }
        assert_eq!(helper_error_text(&HelperError::Storage("disk".into()), true), "disk");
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
        let list = choices(&youtube(), &pref, true, ',');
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
