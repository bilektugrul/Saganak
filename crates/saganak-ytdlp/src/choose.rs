//! Picking the formats to download from a page, and finding them again when the page is read anew.

use std::cmp::Ordering;

use crate::model::{Format, FormatKind, Protocol, VideoInfo};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preference {
    /// The highest height to take; `None` for the best.
    pub max_height: Option<u32>,
    /// H.264 video and AAC sound when there is a choice.
    pub compatible: bool,
    /// The sound language to take ("tr", "en-US"); `None` for the original.
    pub audio_language: Option<String>,
    /// ffmpeg is there, so separate video and sound can be put together.
    pub can_mux: bool,
    /// Sound only.
    pub audio_only: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selection<'a> {
    /// The video (or, for sound only, the sound) format; it may hold sound itself.
    pub main: &'a Format,
    /// Separate sound to put in.
    pub audio: Vec<&'a Format>,
}

/// Whether Sağanak can fetch the format itself.
pub fn usable(f: &Format) -> bool {
    f.url.is_some()
        && !f.drm
        && match f.protocol {
            Protocol::Https | Protocol::Hls => true,
            Protocol::Dash => !f.fragments.is_empty(),
            Protocol::Other => false,
        }
}

fn is_h264(f: &Format) -> bool {
    f.vcodec
        .as_deref()
        .is_some_and(|c| c.starts_with("avc") || c.starts_with("h264"))
}

fn is_aac(f: &Format) -> bool {
    f.acodec.as_deref().is_some_and(|c| c.starts_with("mp4a") || c == "aac")
}

fn bitrate(f: &Format) -> f64 {
    f.bitrate.unwrap_or(0.0)
}

fn language_matches(f: &Format, wanted: &str) -> bool {
    f.language.as_deref().is_some_and(|l| {
        let l = l.to_ascii_lowercase();
        let w = wanted.to_ascii_lowercase();
        l == w || l.split('-').next() == w.split('-').next()
    })
}

/// Sound formats, best first: the wanted language, then the original (not dubbed, not a lowered "DRC" copy),
/// then the higher bitrate.
fn rank_audio<'a>(formats: impl Iterator<Item = &'a Format>, pref: &Preference) -> Vec<&'a Format> {
    let mut list: Vec<&Format> = formats.collect();
    let key = |f: &Format| {
        (
            pref.audio_language.as_deref().is_some_and(|w| language_matches(f, w)),
            !f.id.contains("drc"),
            f.note
                .as_deref()
                .is_none_or(|n| !n.to_ascii_lowercase().contains("dubbed")),
            !pref.compatible || is_aac(f),
        )
    };
    list.sort_by(|a, b| {
        key(b)
            .cmp(&key(a))
            .then(bitrate(b).partial_cmp(&bitrate(a)).unwrap_or(Ordering::Equal))
    });
    list
}

/// Video formats, best first, within the height limit when there are any under it.
fn rank_video<'a>(formats: impl Iterator<Item = &'a Format>, pref: &Preference) -> Vec<&'a Format> {
    let all: Vec<&Format> = formats.collect();
    let fits = |f: &&Format| fits(f, pref);
    let any_fits = all.iter().any(fits);
    let mut list: Vec<&Format> = if any_fits {
        all.iter().copied().filter(fits).collect()
    } else {
        all
    };
    let key = |f: &Format| {
        (
            f.height.unwrap_or(0),
            !pref.compatible || is_h264(f),
            !f.hdr || !pref.compatible,
        )
    };
    list.sort_by(|a, b| {
        key(b)
            .cmp(&key(a))
            .then(
                b.fps
                    .unwrap_or(0.0)
                    .partial_cmp(&a.fps.unwrap_or(0.0))
                    .unwrap_or(Ordering::Equal),
            )
            .then(bitrate(b).partial_cmp(&bitrate(a)).unwrap_or(Ordering::Equal))
    });
    if !any_fits {
        list.sort_by_key(|f| f.height.unwrap_or(0));
    }
    list
}

fn fits(f: &Format, pref: &Preference) -> bool {
    pref.max_height.is_none_or(|m| f.height.unwrap_or(0) <= m)
}

/// Whether video `v` is a better pick than muxed `m`: one within the height limit beats one over it; within it
/// the taller wins (separate video and sound on a tie, as they are better copies), over it the shorter.
fn video_beats(v: &Format, m: &Format, pref: &Preference) -> bool {
    let (hv, hm) = (v.height.unwrap_or(0), m.height.unwrap_or(0));
    match (fits(v, pref), fits(m, pref)) {
        (true, false) => true,
        (false, true) => false,
        (true, true) => hv >= hm,
        (false, false) => hv < hm,
    }
}

/// The formats to fetch from `info` by `pref`; `None` when none can be fetched.
pub fn choose<'a>(info: &'a VideoInfo, pref: &Preference) -> Option<Selection<'a>> {
    let formats = info.formats.iter().filter(|f| usable(f));
    let audio = rank_audio(formats.clone().filter(|f| f.kind == FormatKind::Audio), pref);
    if pref.audio_only {
        if let Some(best) = audio.first() {
            return Some(Selection {
                main: best,
                audio: Vec::new(),
            });
        }
        let muxed = rank_video(
            formats.filter(|f| f.kind == FormatKind::Muxed),
            &Preference {
                max_height: Some(0),
                ..pref.clone()
            },
        );
        return muxed.last().map(|f| Selection {
            main: f,
            audio: Vec::new(),
        });
    }
    let muxed = rank_video(formats.clone().filter(|f| f.kind == FormatKind::Muxed), pref);
    let video = rank_video(formats.filter(|f| f.kind == FormatKind::Video), pref);
    let separate = pref.can_mux && !audio.is_empty();
    match (video.first(), muxed.first()) {
        (Some(v), m) if separate && m.is_none_or(|m| video_beats(v, m, pref)) => {
            let sound = audio
                .iter()
                .find(|a| !pref.compatible || !is_h264(v) || is_aac(a))
                .copied()
                .unwrap_or(audio[0]);
            Some(Selection {
                main: v,
                audio: vec![sound],
            })
        }
        (_, Some(m)) => Some(Selection {
            main: m,
            audio: Vec::new(),
        }),
        (Some(v), None) => Some(Selection {
            main: v,
            audio: Vec::new(),
        }),
        (None, None) => audio.first().map(|a| Selection {
            main: a,
            audio: Vec::new(),
        }),
    }
}

/// The format with `id`, else the nearest one of the same kind: same height and codec family, then the
/// closest height (an id can change between reads, as `YouTube`'s `-drc` and language suffixes do).
pub fn find_again<'a>(info: &'a VideoInfo, id: &str, height: Option<u32>, vcodec: Option<&str>) -> Option<&'a Format> {
    let usable_formats = || info.formats.iter().filter(|f| usable(f));
    if let Some(f) = usable_formats().find(|f| f.id == id) {
        return Some(f);
    }
    let base = id.split('-').next().unwrap_or(id);
    if let Some(f) = usable_formats().find(|f| f.id.split('-').next() == Some(base)) {
        return Some(f);
    }
    let family = |c: Option<&str>| c.map(|c| c.split('.').next().unwrap_or(c).to_ascii_lowercase());
    let want = family(vcodec);
    let h = height?;
    usable_formats()
        .filter(|f| f.has_video())
        .min_by_key(|f| (f.height.unwrap_or(0).abs_diff(h), family(f.vcodec.as_deref()) != want))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Page;

    fn youtube() -> VideoInfo {
        match crate::parse(include_str!("../tests/data/youtube.json")).unwrap() {
            Page::Video(v) => *v,
            Page::Playlist(_) => panic!(),
        }
    }

    fn format(id: &str, kind: FormatKind, height: Option<u32>, vcodec: &str, acodec: &str, tbr: f64) -> Format {
        Format {
            id: id.into(),
            ext: "mp4".into(),
            protocol: Protocol::Https,
            kind,
            url: Some(format!("https://v/{id}")),
            manifest_url: None,
            width: None,
            height,
            fps: None,
            vcodec: (!vcodec.is_empty()).then(|| vcodec.into()),
            acodec: (!acodec.is_empty()).then(|| acodec.into()),
            bitrate: Some(tbr),
            size: Some(1000),
            size_estimated: false,
            language: None,
            note: None,
            hdr: false,
            drm: false,
            headers: std::collections::BTreeMap::new(),
            cookies: None,
            fragments: Vec::new(),
        }
    }

    fn info(formats: Vec<Format>) -> VideoInfo {
        VideoInfo {
            formats,
            ..VideoInfo::default()
        }
    }

    #[test]
    fn picks_the_best_video_and_sound_from_youtube() {
        let v = youtube();
        let s = choose(
            &v,
            &Preference {
                can_mux: true,
                ..Preference::default()
            },
        )
        .unwrap();
        assert_eq!(s.main.kind, FormatKind::Video);
        assert_eq!(s.main.height, Some(240));
        assert_eq!(s.audio.len(), 1);
        assert!(!s.audio[0].id.contains("drc"), "{}", s.audio[0].id);
        let c = choose(
            &v,
            &Preference {
                can_mux: true,
                compatible: true,
                ..Preference::default()
            },
        )
        .unwrap();
        assert!(is_h264(c.main), "{:?}", c.main.vcodec);
        assert!(is_aac(c.audio[0]), "{:?}", c.audio[0].acodec);
        let a = choose(
            &v,
            &Preference {
                audio_only: true,
                ..Preference::default()
            },
        )
        .unwrap();
        assert_eq!(a.main.kind, FormatKind::Audio);
        assert_eq!(a.main.id, "140");
    }

    #[test]
    fn keeps_to_the_height_limit_and_falls_back_without_ffmpeg() {
        let i = info(vec![
            format("v1080", FormatKind::Video, Some(1080), "vp9", "", 3000.0),
            format("v720", FormatKind::Video, Some(720), "avc1.4d401f", "", 1500.0),
            format("m360", FormatKind::Muxed, Some(360), "avc1", "mp4a.40.2", 600.0),
            format("a", FormatKind::Audio, None, "", "opus", 128.0),
        ]);
        let s = choose(
            &i,
            &Preference {
                can_mux: true,
                max_height: Some(720),
                ..Preference::default()
            },
        )
        .unwrap();
        assert_eq!(s.main.id, "v720");
        let s = choose(
            &i,
            &Preference {
                can_mux: true,
                max_height: Some(144),
                ..Preference::default()
            },
        )
        .unwrap();
        assert_eq!(s.main.id, "m360", "nothing fits, so the best muxed one below the video");
        let s = choose(&i, &Preference::default()).unwrap();
        assert_eq!(s.main.id, "m360");
        assert_eq!(s.audio.len(), 0);
    }

    #[test]
    fn prefers_the_wanted_sound_language() {
        let mut tr = format("a-tr", FormatKind::Audio, None, "", "mp4a.40.2", 96.0);
        tr.language = Some("tr".into());
        let mut en = format("a-en", FormatKind::Audio, None, "", "mp4a.40.2", 128.0);
        en.language = Some("en-US".into());
        let i = info(vec![
            format("v", FormatKind::Video, Some(720), "avc1", "", 1500.0),
            en,
            tr,
        ]);
        let s = choose(
            &i,
            &Preference {
                can_mux: true,
                audio_language: Some("tr".into()),
                ..Preference::default()
            },
        )
        .unwrap();
        assert_eq!(s.audio[0].id, "a-tr");
        let s = choose(
            &i,
            &Preference {
                can_mux: true,
                audio_language: Some("en".into()),
                ..Preference::default()
            },
        )
        .unwrap();
        assert_eq!(s.audio[0].id, "a-en");
    }

    #[test]
    fn skips_formats_it_cant_fetch() {
        let mut drm = format("drm", FormatKind::Muxed, Some(1080), "avc1", "mp4a", 4000.0);
        drm.drm = true;
        let mut other = format("rtmp", FormatKind::Muxed, Some(720), "avc1", "mp4a", 2000.0);
        other.protocol = Protocol::Other;
        let i = info(vec![
            drm,
            other,
            format("ok", FormatKind::Muxed, Some(480), "avc1", "mp4a", 800.0),
        ]);
        assert_eq!(choose(&i, &Preference::default()).unwrap().main.id, "ok");
        assert!(choose(&info(Vec::new()), &Preference::default()).is_none());
    }

    #[test]
    fn finds_a_format_again_by_id_or_nearest() {
        let i = info(vec![
            format("140-drc", FormatKind::Audio, None, "", "mp4a", 128.0),
            format("137", FormatKind::Video, Some(1080), "avc1.640028", "", 4000.0),
            format("248", FormatKind::Video, Some(1080), "vp9", "", 3000.0),
            format("136", FormatKind::Video, Some(720), "avc1.4d401f", "", 2000.0),
        ]);
        assert_eq!(find_again(&i, "136", None, None).unwrap().id, "136");
        assert_eq!(find_again(&i, "140", None, None).unwrap().id, "140-drc");
        assert_eq!(
            find_again(&i, "399", Some(1080), Some("av01.0.08M")).unwrap().height,
            Some(1080)
        );
        assert_eq!(find_again(&i, "999", Some(1080), Some("vp9")).unwrap().id, "248");
        assert!(find_again(&i, "999", None, None).is_none());
    }
}
