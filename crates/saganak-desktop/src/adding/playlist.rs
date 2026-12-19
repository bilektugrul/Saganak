//! The add window's list mode: the videos of a playlist or channel, each added as its own download.

use saganak_domain::format;
use saganak_domain::request::PageSource;
use saganak_ytdlp::{Playlist, PlaylistEntry};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::AddView;
use crate::{AddState, Pick};

pub const DEFAULT_TEMPLATE: &str = "{number} - {title}";
/// Heights the quality list offers after "Best"; then comes "Sound only".
const HEIGHTS: [u32; 6] = [2160, 1440, 1080, 720, 480, 360];

/// The file name (without extension) `template` gives the entry at `index` of `list`.
pub fn file_name(template: &str, list: &Playlist, index: usize, entry: &PlaylistEntry) -> String {
    let width = list.entries.len().max(1).to_string().len();
    let template = if template.trim().is_empty() {
        DEFAULT_TEMPLATE
    } else {
        template
    };
    let name = template
        .replace("{number}", &format!("{:0width$}", index + 1))
        .replace("{title}", entry.title.as_deref().unwrap_or(&entry.id))
        .replace(
            "{channel}",
            entry.channel.as_deref().or(list.channel.as_deref()).unwrap_or_default(),
        )
        .replace("{playlist}", &list.title)
        .replace("{id}", &entry.id);
    saganak_domain::files::sanitize(name.trim(), "video")
}

/// How the quality picked in list mode is saved: no format yet, a height cap or sound alone.
pub fn list_source(quality: usize, subtitles: Vec<String>) -> PageSource {
    let sound = quality == HEIGHTS.len() + 1;
    PageSource {
        video: String::new(),
        audio: Vec::new(),
        subtitles,
        height: quality.checked_sub(1).and_then(|i| HEIGHTS.get(i)).copied(),
        vcodec: sound.then(|| "audio".to_owned()),
    }
}

impl AddView {
    pub(super) fn show_playlist(&self, a: &AddState<'_>, list: Playlist) {
        let turkish = self.turkish;
        let mut qualities = vec![if turkish { "En iyi" } else { "Best" }.to_owned()];
        qualities.extend(HEIGHTS.iter().map(|h| format!("{h}p")));
        qualities.push(if turkish { "Yalnız ses" } else { "Sound only" }.to_owned());
        a.set_list_qualities(super::strings(qualities));
        a.set_list_quality(0);
        a.set_list_title(list.title.as_str().into());
        let count = list.count.unwrap_or(list.entries.len() as u64);
        let info = match (&list.channel, turkish) {
            (Some(c), true) => format!("{c} · {count} video"),
            (Some(c), false) => format!("{c} · {count} videos"),
            (None, true) => format!("{count} video"),
            (None, false) => format!("{count} videos"),
        };
        a.set_list_info(info.into());
        if a.get_list_template().is_empty() {
            a.set_list_template(DEFAULT_TEMPLATE.into());
        }
        {
            let mut s = self.state.borrow_mut();
            s.list_checked = list.entries.iter().map(|e| e.available).collect();
            s.playlist = Some(list);
        }
        self.refresh_list(a);
    }

    fn refresh_list(&self, a: &AddState<'_>) {
        let s = self.state.borrow();
        let Some(list) = &s.playlist else { return };
        let units = self.duration_units();
        let picks: Vec<Pick> = list
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let title = e.title.clone().unwrap_or_else(|| e.id.clone());
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let length = e
                    .duration
                    .filter(|d| *d > 0.0)
                    .map_or_default(|d| format!(" · {}", format::duration(d.round() as u64, units)));
                Pick {
                    text: format!("{}. {title}{length}", i + 1).into(),
                    checked: s.list_checked.get(i).copied().unwrap_or(false),
                }
            })
            .collect();
        let chosen = s.list_checked.iter().filter(|c| **c).count();
        a.set_list_entries(ModelRc::new(VecModel::from(picks)));
        a.set_list_chosen(i32::try_from(chosen).unwrap_or(i32::MAX));
        let template = a.get_list_template();
        let preview = s
            .list_checked
            .iter()
            .position(|c| *c)
            .and_then(|i| list.entries.get(i).map(|e| file_name(&template, list, i, e)))
            .unwrap_or_default();
        a.set_list_preview(preview.into());
    }

    pub fn list_toggle(&self, index: usize, on: bool) {
        let Some(w) = self.window.upgrade() else { return };
        if let Some(c) = self.state.borrow_mut().list_checked.get_mut(index) {
            *c = on;
        }
        self.refresh_list(&w.global::<AddState>());
    }

    pub fn list_all(&self, on: bool) {
        let Some(w) = self.window.upgrade() else { return };
        {
            let mut s = self.state.borrow_mut();
            let available: Vec<bool> = s
                .playlist
                .as_ref()
                .map_or_default(|l| l.entries.iter().map(|e| e.available).collect());
            s.list_checked = available.into_iter().map(|a| a && on).collect();
        }
        self.refresh_list(&w.global::<AddState>());
    }

    pub fn list_template_edited(&self) {
        if let Some(w) = self.window.upgrade() {
            self.refresh_list(&w.global::<AddState>());
        }
    }

    /// The chosen entries' addresses and file names, with the saved quality; empty outside list mode.
    pub(super) fn list_items(&self, a: &AddState<'_>) -> Vec<(String, String, PageSource)> {
        let s = self.state.borrow();
        let Some(list) = &s.playlist else { return Vec::new() };
        let quality = usize::try_from(a.get_list_quality()).unwrap_or(0);
        let ext = if quality == HEIGHTS.len() + 1 { "m4a" } else { "mp4" };
        let template = a.get_list_template();
        let languages: Vec<String> = self
            .settings()
            .video_subtitle_languages
            .split([',', ' ', ';'])
            .map(|l| l.trim().to_lowercase())
            .filter(|l| !l.is_empty())
            .collect();
        list.entries
            .iter()
            .enumerate()
            .filter(|(i, _)| s.list_checked.get(*i).copied().unwrap_or(false))
            .map(|(i, e)| {
                (
                    e.url.clone(),
                    format!("{}.{ext}", file_name(&template, list, i, e)),
                    list_source(quality, languages.clone()),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Playlist {
        let entry = |id: &str, title: &str| PlaylistEntry {
            number: None,
            id: id.into(),
            url: format!("https://www.youtube.com/watch?v={id}"),
            title: Some(title.into()),
            duration: Some(65.0),
            channel: None,
            available: true,
        };
        Playlist {
            id: "PL1".into(),
            title: "Ders: Rust".into(),
            channel: Some("Kanal".into()),
            count: Some(12),
            entries: (0..12)
                .map(|i| entry(&format!("id{i}"), &format!("Bölüm {i}")))
                .collect(),
        }
    }

    #[test]
    fn names_entries_by_the_template() {
        let l = list();
        assert_eq!(file_name(DEFAULT_TEMPLATE, &l, 0, &l.entries[0]), "01 - Bölüm 0");
        assert_eq!(
            file_name("{playlist} / {channel} {id}", &l, 3, &l.entries[3]),
            "Ders_ Rust _ Kanal id3"
        );
        assert_eq!(file_name("", &l, 11, &l.entries[11]), "12 - Bölüm 11");
    }

    #[test]
    fn saves_the_list_quality_without_a_format() {
        let best = list_source(0, Vec::new());
        assert_eq!(
            (best.video.as_str(), best.height, best.vcodec.as_deref()),
            ("", None, None)
        );
        assert_eq!(list_source(3, Vec::new()).height, Some(1080));
        assert_eq!(list_source(7, Vec::new()).vcodec.as_deref(), Some("audio"));
    }
}
