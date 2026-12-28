//! The add window's output section (format, audio quality, a part, subtitles, chapters, cover) and its
//! "download from a page" parts (the page's media links and the stream's qualities).

use saganak_domain::output::{ChapterMode, Clip, Container, OutputSpec, format_time, parse_time};
use saganak_i18n::texts;
use saganak_stream::Stream;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AddView, State};
use crate::app::later;
use crate::{AddState, capabilities};

const BITRATES: [u32; 4] = [320, 256, 192, 128];

pub(super) fn strings(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

/// The start and end of a part in milliseconds, no further than `length`; `None` while the times don't make a part.
fn part(start: &str, end: &str, length: Option<u64>) -> Option<(u64, u64)> {
    let start = if start.trim().is_empty() { 0 } else { parse_time(start)? };
    let end = parse_time(end)?;
    let end = length.map_or(end, |l| end.min(l));
    (end > start).then_some((start, end))
}

fn quality_label(resolution: Option<&str>, bandwidth: u64, decimal: char) -> String {
    let height = resolution
        .and_then(|r| r.split(['x', 'X']).nth(1))
        .and_then(|h| h.trim().parse::<u32>().ok());
    #[allow(clippy::cast_precision_loss)]
    let rate = if bandwidth >= 1_000_000 {
        format!("{:.1} Mbit/s", bandwidth as f64 / 1_000_000.0).replace('.', &decimal.to_string())
    } else if bandwidth > 0 {
        format!("{} kbit/s", bandwidth / 1000)
    } else {
        String::new()
    };
    match (height, rate.is_empty()) {
        (Some(h), false) => format!("{h}p · {rate}"),
        (Some(h), true) => format!("{h}p"),
        (None, false) => rate,
        (None, true) => "?".to_owned(),
    }
}

impl AddView {
    /// Puts the output section to the request's settings (or the defaults), and shows the page parts when the
    /// window opens for a page.
    pub(super) fn reset_output(&self, a: &AddState<'_>, output: &OutputSpec, page: Option<&str>, focus_clip: bool) {
        let formats = capabilities::containers();
        let mut names = vec![a.get_same_label().to_string()];
        names.extend(formats.iter().map(|c| c.as_str().to_owned()));
        a.set_formats(strings(names));
        let format = output
            .container
            .and_then(|c| formats.iter().position(|x| *x == c))
            .map_or(0, |i| i + 1);
        a.set_format(i32::try_from(format).unwrap_or(0));
        a.set_bitrate(
            output
                .audio_bitrate
                .and_then(|b| BITRATES.iter().position(|x| *x == b))
                .map_or(0, |i| i32::try_from(i + 1).unwrap_or(0)),
        );
        a.set_clip_on(output.clip.is_some() || focus_clip);
        a.set_clip_start(
            output
                .clip
                .map_or_else(SharedString::new, |c| format_time(c.start_ms).into()),
        );
        a.set_clip_end(
            output
                .clip
                .map_or_else(SharedString::new, |c| format_time(c.end_ms).into()),
        );
        a.set_clip_mode(i32::from(output.clip.is_some_and(|c| c.precise)));
        a.set_can_precise(capabilities::precise_cut());
        a.set_embed_subs(!output.separate_subtitles);
        a.set_drop_chapters(output.chapters == ChapterMode::Drop);
        a.set_cover(true);
        a.set_page(page.unwrap_or_default().into());
        a.set_page_links(strings(Vec::new()));
        a.set_page_link(0);
        a.set_searching(false);
        a.set_search_note(SharedString::new());
        a.set_qualities(strings(Vec::new()));
        a.set_quality(0);
        {
            let mut s = self.state.borrow_mut();
            s.formats = formats;
            s.qualities = Vec::new();
            s.page_links = Vec::new();
        }
        self.show_format(a);
        self.check_clip(a);
    }

    pub(super) fn container(&self, a: &AddState<'_>) -> Option<Container> {
        let index = usize::try_from(a.get_format()).ok()?.checked_sub(1)?;
        self.state.borrow().formats.get(index).copied()
    }

    pub(super) fn show_format(&self, a: &AddState<'_>) {
        let container = self.container(a);
        a.set_format_audio(container.is_some_and(Container::is_audio));
        a.set_format_lossy(container.is_some_and(Container::lossy_audio) && container != Some(Container::M4a));
        a.set_format_cover(container.is_some_and(Container::takes_cover));
        a.set_has_cover(self.state.borrow().thumbnail.is_some());
    }

    /// The format changed: the file name takes the new extension.
    pub fn format_picked(&self) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        self.show_format(&a);
        let name = a.get_file_name().to_string();
        if !name.trim().is_empty() {
            let spec = OutputSpec {
                container: self.container(&a),
                ..OutputSpec::default()
            };
            if spec.container.is_some() {
                a.set_file_name(spec.file_name(&name).into());
            }
        }
    }

    /// Checks the part's times and says how long it is.
    pub fn clip_edited(&self) {
        if let Some(w) = self.window.upgrade() {
            self.check_clip(&w.global::<AddState>());
        }
    }

    fn check_clip(&self, a: &AddState<'_>) {
        if !a.get_clip_on() {
            a.set_clip_error(false);
            a.set_clip_note(SharedString::new());
            return;
        }
        let length = self.state.borrow().duration_ms;
        if a.get_clip_end().trim().is_empty()
            && let Some(ms) = length
        {
            a.set_clip_end(format_time(ms).into());
        }
        if let Some(c) = self.clip(a) {
            a.set_clip_error(false);
            a.set_clip_note(texts().get("add_clip_length", &[&format_time(c.length_ms())]).into());
        } else {
            a.set_clip_error(true);
            a.set_clip_note(texts().get("add_clip_wrong", &[]).into());
        }
    }

    fn clip(&self, a: &AddState<'_>) -> Option<Clip> {
        let s = self.state.borrow();
        self.clip_with(a, &s)
    }

    /// The output settings as the window shows them.
    pub(super) fn output_spec(&self, a: &AddState<'_>, s: &State) -> OutputSpec {
        let container = usize::try_from(a.get_format())
            .ok()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| s.formats.get(i).copied());
        let lossy = container.is_some_and(Container::lossy_audio) && container != Some(Container::M4a);
        OutputSpec {
            container,
            audio_bitrate: usize::try_from(a.get_bitrate())
                .ok()
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| BITRATES.get(i).copied())
                .filter(|_| lossy),
            clip: if a.get_clip_on() { self.clip_with(a, s) } else { None },
            separate_subtitles: !a.get_embed_subs(),
            chapters: if a.get_drop_chapters() {
                ChapterMode::Drop
            } else {
                ChapterMode::Keep
            },
            cover_url: s
                .thumbnail
                .clone()
                .filter(|_| a.get_cover() && container.is_some_and(Container::takes_cover)),
        }
    }

    fn clip_with(&self, a: &AddState<'_>, s: &State) -> Option<Clip> {
        let _ = self;
        let (start_ms, end_ms) = part(&a.get_clip_start(), &a.get_clip_end(), s.duration_ms)?;
        let audio = usize::try_from(a.get_format())
            .ok()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| s.formats.get(i))
            .is_some_and(|c| c.is_audio());
        Some(Clip {
            start_ms,
            end_ms,
            precise: a.get_clip_mode() == 1 && !audio,
        })
    }

    /// Shows the stream's qualities and notes its length for the part fields.
    pub(super) fn show_qualities(&self, a: &AddState<'_>, stream: &Stream, decimal: char) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let length = (stream.video.media.duration() * 1000.0) as u64;
        {
            let mut s = self.state.borrow_mut();
            if length > 0 {
                s.duration_ms = Some(length);
            }
            s.qualities.clone_from(&stream.video_options);
        }
        a.set_qualities(strings(
            stream
                .video_options
                .iter()
                .map(|v| quality_label(v.resolution.as_deref(), v.bandwidth, decimal)),
        ));
        let current = stream
            .video_options
            .iter()
            .position(|v| v.url == stream.video.url)
            .unwrap_or(0);
        a.set_quality(i32::try_from(current).unwrap_or(0));
        self.check_clip(a);
    }

    /// Another quality was picked: the stream is checked again with it.
    pub fn quality_picked(&self, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        let picked = usize::try_from(a.get_quality())
            .ok()
            .and_then(|i| self.state.borrow().qualities.get(i).cloned());
        let Some(v) = picked else { return };
        {
            let mut s = self.state.borrow_mut();
            let choice = s.choice.get_or_insert_with(Default::default);
            choice.video = Some(v.url);
            choice.video_bandwidth = v.bandwidth;
        }
        self.generation.set(self.generation.get() + 1);
        self.probe(decimal);
    }

    /// Looks for video and audio links in the page; the first one is checked.
    pub fn search_page(&self, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        let page = a.get_page().trim().to_owned();
        if page.is_empty() {
            return;
        }
        a.set_searching(true);
        let options = self.form(&w).options(&self.settings().user_agents);
        let service = self.service.clone();
        self.rt.spawn(async move {
            let found = service.find_media(&page, &options).await;
            later(move |app| app.adding().page_searched(found, decimal));
        });
    }

    fn page_searched(&self, found: Result<Vec<String>, saganak_net::DownloadError>, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        a.set_searching(false);
        match found {
            Ok(links) if !links.is_empty() => {
                a.set_search_note(texts().get("add_page_links", &[&links.len()]).into());
                a.set_page_links(strings(links.clone()));
                a.set_page_link(0);
                let first = links[0].clone();
                self.state.borrow_mut().page_links = links;
                if a.get_text().trim().is_empty() {
                    a.set_text(first.into());
                    self.text_edited(decimal);
                }
            }
            Ok(_) => a.set_search_note(texts().get("add_page_no_video", &[]).into()),
            Err(e) => a.set_search_note(saganak_service::mask(&e.to_string()).into()),
        }
    }

    pub fn page_link_picked(&self, decimal: char) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        let link = usize::try_from(a.get_page_link())
            .ok()
            .and_then(|i| self.state.borrow().page_links.get(i).cloned());
        if let Some(link) = link {
            a.set_text(link.into());
            self.state.borrow_mut().choice = None;
            self.text_edited(decimal);
        }
    }

    /// Adds the download paused, to start later.
    pub fn later(&self) {
        if let Some(w) = self.window.upgrade() {
            w.global::<AddState>().set_start_paused(true);
        }
        self.submit();
    }
}

#[cfg(test)]
mod tests {
    use super::{part, quality_label};

    #[test]
    fn a_part_needs_times_that_can_be_read() {
        assert_eq!(part("0:10", "1:30", None), Some((10_000, 90_000)));
        assert_eq!(part(" ", "1:30", Some(60_000)), Some((0, 60_000)));
        assert_eq!(part("0;10", "1:30", None), None);
        assert_eq!(part("0:10", "", None), None);
        assert_eq!(part("1:30", "0:10", None), None);
        assert_eq!(part("1:30", "2:00", Some(60_000)), None);
    }

    #[test]
    fn names_qualities() {
        assert_eq!(quality_label(Some("1920x1080"), 4_200_000, '.'), "1080p · 4.2 Mbit/s");
        assert_eq!(quality_label(None, 5_200_000, ','), "5,2 Mbit/s");
        assert_eq!(quality_label(None, 800_000, '.'), "800 kbit/s");
        assert_eq!(quality_label(Some("640x360"), 0, '.'), "360p");
    }
}
