//! The add window's video mode: the qualities offered for a page read with yt-dlp.

use saganak_domain::format;
use saganak_domain::format::DurationUnits;
use saganak_domain::output::Container;
use saganak_domain::request::PageSource;
use saganak_domain::request::Subtitle;
pub use saganak_service::video_offer::{Choice, choices, error_text};
use saganak_ytdlp::Page;
use saganak_ytdlp::choose::usable;
use saganak_ytdlp::{ExtractError, VideoInfo};
use slint::{ComponentHandle, SharedString};

use super::{AddView, Found};
use crate::AddState;
use crate::app::later;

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
