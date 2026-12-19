//! The add window's video mode: the qualities offered for a page read with yt-dlp.

use saganak_domain::format;
use saganak_domain::format::DurationUnits;
use saganak_domain::output::Container;
use saganak_domain::request::PageSource;
use saganak_domain::request::Subtitle;
use saganak_service::page_source;
use saganak_ytdlp::Page;
use saganak_ytdlp::choose::{Preference, Selection, choose, usable};
use saganak_ytdlp::{ExtractError, Format, VideoInfo};
use slint::{ComponentHandle, SharedString};

use super::{AddView, Found};
use crate::AddState;
use crate::app::later;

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
        ExtractError::Program(m) => format!("yt-dlp çalıştırılamadı: {m}"),
        ExtractError::Other(m) => m.clone(),
    }
}

/// The subtitles whose language is in `languages` ("tr, en"), for ticking by default; `tr` also takes `tr-TR`.
fn default_subtitles(options: &[Subtitle], languages: &str) -> Vec<Subtitle> {
    let wanted: Vec<String> = languages
        .split([',', ' ', ';'])
        .map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty())
        .collect();
    let mut picked: Vec<Subtitle> = Vec::new();
    for code in &wanted {
        let found = options.iter().find(|o| {
            o.language.as_deref().is_some_and(|l| {
                let l = l.to_lowercase();
                l == *code || l.split(['-', '_']).next() == Some(code.as_str())
            })
        });
        if let Some(sub) = found.filter(|s| !picked.contains(s)) {
            picked.push(sub.clone());
        }
    }
    picked
}

/// What reading a page with yt-dlp found, for the add window.
pub(super) fn found(page: Result<Page, ExtractError>) -> Found {
    match page {
        Ok(Page::Video(v)) if v.formats.iter().any(usable) => Found::Video(v),
        Ok(Page::Video(_)) => Found::VideoFailed(ExtractError::Drm),
        Ok(Page::Playlist(list)) if list.entries.is_empty() => Found::VideoFailed(ExtractError::Unavailable),
        Ok(Page::Playlist(list)) => Found::Playlist(list),
        Err(e) => Found::VideoFailed(e),
    }
}

impl AddView {
    pub(super) fn duration_units(&self) -> DurationUnits<'static> {
        if self.turkish {
            DurationUnits {
                day: "g",
                hour: "sa",
                minute: "dk",
                second: "sn",
            }
        } else {
            DurationUnits {
                day: "d",
                hour: "h",
                minute: "m",
                second: "s",
            }
        }
    }

    pub(super) fn video_error(&self, e: &ExtractError) -> String {
        match e {
            ExtractError::Other(m) if m == "playlist" => {
                if self.turkish {
                    "Bu bir oynatma listesi ya da kanal; listeler bir sonraki sürümde gelecek".into()
                } else {
                    "This is a playlist or channel; lists come in the next version".into()
                }
            }
            other => error_text(other, self.turkish),
        }
    }

    pub(super) fn show_video(&self, a: &AddState<'_>, info: VideoInfo, decimal: char) {
        let pref = self.service.video_preference(false);
        let list = choices(&info, &pref, self.turkish, decimal);
        a.set_video_title(info.title.as_str().into());
        a.set_video_channel(info.channel.clone().unwrap_or_default().into());
        a.set_video_site(info.extractor.as_str().into());
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let secs = info.duration.map_or(0, |d| d.round() as u64);
        a.set_video_duration(
            if secs > 0 {
                format::duration(secs, self.duration_units())
            } else {
                String::new()
            }
            .into(),
        );
        a.set_video_live(info.live == saganak_ytdlp::LiveStatus::Live);
        a.set_video_chapters(i32::try_from(info.chapters.len()).unwrap_or(0));
        a.set_can_mux(pref.can_mux);
        a.set_video_qualities(super::strings(list.iter().map(|c| c.label.clone())));
        a.set_video_quality(0);
        let settings = self.settings();
        let automatic = if self.turkish { "otomatik" } else { "automatic" };
        let mut subs: Vec<&saganak_ytdlp::SubtitleTrack> = info.subtitles.iter().collect();
        subs.sort_by_key(|t| t.automatic);
        let options: Vec<Subtitle> = subs
            .iter()
            .filter(|t| !t.automatic || settings.video_auto_subtitles)
            .filter(|t| !t.automatic || !info.subtitles.iter().any(|o| !o.automatic && o.language == t.language))
            .filter(|t| !t.automatic || t.language.split('-').count() == 1)
            .take(60)
            .filter_map(|t| {
                let name = t.name.clone().unwrap_or_else(|| t.language.clone());
                Some(Subtitle {
                    url: t.best()?.url.clone(),
                    label: Some(if t.automatic {
                        format!("{name} ({automatic})")
                    } else {
                        name
                    }),
                    language: Some(t.language.clone()),
                    is_default: false,
                })
            })
            .collect();
        let wanted = default_subtitles(&options, &settings.video_subtitle_languages);
        if settings.video_container == saganak_domain::settings::VideoContainer::Mkv {
            let at = self.state.borrow().formats.iter().position(|c| *c == Container::Mkv);
            if let Some(i) = at {
                a.set_format(i32::try_from(i + 1).unwrap_or(0));
            }
        }
        a.set_embed_subs(!settings.video_subtitles_beside);
        self.show_format(a);
        {
            let mut s = self.state.borrow_mut();
            s.subtitles = wanted;
            s.subtitle_options = options;
            s.video_choices = list;
            s.video_pick = 0;
            s.video = Some(info);
        }
        self.refresh_subtitle_picks(a);
        self.show_video_pick(a);
    }

    fn show_video_pick(&self, a: &AddState<'_>) {
        let s = self.state.borrow();
        let Some(c) = s.video_choices.get(s.video_pick) else {
            return;
        };
        if !s.name_edited
            && let Some(info) = &s.video
        {
            let title = saganak_domain::files::sanitize(&info.title, "video");
            let ext = self
                .container(a)
                .map_or_else(|| c.ext.clone(), |k| k.extension().to_owned());
            a.set_file_name(format!("{title}.{ext}").into());
        }
        a.set_video_separate(!c.source.audio.is_empty());
    }

    pub fn video_quality_picked(&self) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        self.state.borrow_mut().video_pick = usize::try_from(a.get_video_quality()).unwrap_or(0);
        self.show_video_pick(&a);
    }

    /// The chosen quality's saved form, with the chosen subtitle languages; `None` outside video mode.
    pub(super) fn page_choice(&self) -> Option<PageSource> {
        let s = self.state.borrow();
        s.video.as_ref()?;
        let c = s.video_choices.get(s.video_pick)?;
        let mut source = c.source.clone();
        source.subtitles = s.subtitles.iter().filter_map(|x| x.language.clone()).collect();
        Some(source)
    }

    /// Installs Sağanak's own yt-dlp, then reads the link again.
    pub fn install_ytdlp(&self, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        a.set_helper_busy(true);
        a.set_helper_progress(SharedString::new());
        let service = self.service.clone();
        let turkish = self.turkish;
        self.rt.spawn(async move {
            let result = service
                .install_own_ytdlp(move |done, total| {
                    let text = if total > 0 {
                        format!("{} / {}", format::bytes(done, decimal), format::bytes(total, decimal))
                    } else {
                        format::bytes(done, decimal)
                    };
                    later(move |app| {
                        if let Some(w) = app.adding().window.upgrade() {
                            w.global::<AddState>().set_helper_progress(text.into());
                        }
                    });
                })
                .await;
            later(move |app| {
                let Some(w) = app.adding().window.upgrade() else { return };
                let a = w.global::<AddState>();
                a.set_helper_busy(false);
                match result {
                    Ok(_) => {
                        a.set_helper_progress(SharedString::new());
                        app.adding().options_edited(decimal);
                    }
                    Err(e) => {
                        let prefix = if turkish { "Kurulamadı" } else { "Could not install" };
                        a.set_helper_progress(format!("{prefix}: {e}").into());
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn youtube() -> VideoInfo {
        let json = include_str!("../../../saganak-ytdlp/tests/data/youtube.json");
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
        let labels: Vec<&str> = list.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels.len(), list.len());
    }

    #[test]
    fn names_codecs_plainly() {
        assert_eq!(codec_name(Some("avc1.4D400C")), "H.264");
        assert_eq!(codec_name(Some("vp09.00.10.08")), "VP9");
        assert_eq!(codec_name(Some("av01.0.00M.08")), "AV1");
        assert_eq!(codec_name(Some("mp4a.40.2")), "AAC");
    }

    #[test]
    fn ticks_the_wanted_subtitle_languages() {
        let sub = |lang: &str| Subtitle {
            url: format!("https://s/{lang}.vtt"),
            label: None,
            language: Some(lang.into()),
            is_default: false,
        };
        let options = [sub("en"), sub("tr-TR"), sub("de")];
        let picked = default_subtitles(&options, "TR, en ,fr");
        assert_eq!(picked, [sub("tr-TR"), sub("en")]);
        assert_eq!(default_subtitles(&options, "").len(), 0);
    }
}
