//! The add window's list mode: the videos of a playlist or channel, read entry by entry and shown in pages of 50,
//! each picked one added as its own download.

use saganak_domain::format;
use saganak_domain::request::PageSource;
use saganak_service::ListUpdate;
use saganak_service::list_picker::{DEFAULT_TEMPLATE, ListPicker, Nav, PageCheck, RangeError};
use saganak_ytdlp::{ExtractError, Playlist};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::AddView;
use crate::app::later;
use crate::{AddState, ListNav, ListRow};

/// Heights the quality list offers after "Best"; then comes "Sound only".
const HEIGHTS: [u32; 6] = [2160, 1440, 1080, 720, 480, 360];
/// Above this many downloads the window asks before adding them.
const CONFIRM_ABOVE: usize = 100;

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

/// A list on show: its entries and selection, and the read still filling it.
pub(super) struct ListMode {
    picker: ListPicker,
    url: String,
    reading: Option<tokio::task::AbortHandle>,
    error: Option<String>,
    /// The person said yes to adding while reading, or to adding many.
    confirmed: bool,
    asking: bool,
    /// The entry ticked last, where a Shift range starts.
    anchor: Option<usize>,
}

impl ListMode {
    fn stop(&mut self) {
        if let Some(r) = self.reading.take() {
            r.abort();
        }
    }
}

impl Drop for ListMode {
    fn drop(&mut self) {
        self.stop();
    }
}

impl AddView {
    /// Starts reading the list at `url` into the window.
    pub(super) fn start_list(&self, a: &AddState<'_>, url: &str, cookies: Option<String>) {
        self.prepare_list_form(a);
        self.state.borrow_mut().list = Some(ListMode {
            picker: ListPicker::default(),
            url: url.to_owned(),
            reading: None,
            error: None,
            confirmed: false,
            asking: false,
            anchor: None,
        });
        a.set_list_title("".into());
        a.set_list_filter("".into());
        a.set_list_range("".into());
        a.set_list_hide_unavailable(false);
        self.read_list_from(1, cookies);
        a.set_probe_state(7);
        self.refresh_list(a);
    }

    /// A list read some other way (a whole `Playlist` answer), shown without a read behind it.
    pub(super) fn show_playlist(&self, a: &AddState<'_>, list: Playlist) {
        self.prepare_list_form(a);
        let mut picker = ListPicker::new(list.title.clone(), list.channel.clone(), list.count);
        picker.append(list.entries);
        self.state.borrow_mut().list = Some(ListMode {
            picker,
            url: String::new(),
            reading: None,
            error: None,
            confirmed: false,
            asking: false,
            anchor: None,
        });
        a.set_list_title(list.title.as_str().into());
        self.refresh_list(a);
    }

    fn prepare_list_form(&self, a: &AddState<'_>) {
        let turkish = self.turkish;
        let mut qualities = vec![if turkish { "En iyi" } else { "Best" }.to_owned()];
        qualities.extend(HEIGHTS.iter().map(|h| format!("{h}p")));
        qualities.push(if turkish { "Yalnız ses" } else { "Sound only" }.to_owned());
        a.set_list_qualities(super::strings(qualities));
        a.set_list_quality(0);
        if a.get_list_template().is_empty() {
            a.set_list_template(DEFAULT_TEMPLATE.into());
        }
    }

    fn read_list_from(&self, first: u64, cookies: Option<String>) {
        let generation = self.generation.get();
        let mut s = self.state.borrow_mut();
        let Some(list) = s.list.as_mut() else { return };
        list.stop();
        list.error = None;
        let service = self.service.clone();
        let url = list.url.clone();
        let task = self.rt.spawn(async move {
            let mut read = service.read_list(&url, first, cookies);
            while let Some(update) = read.next().await {
                later(move |app| app.adding().list_update(generation, update));
            }
        });
        list.reading = Some(task.abort_handle());
    }

    fn list_update(&self, generation: u64, update: ListUpdate) {
        if generation != self.generation.get() {
            return;
        }
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        {
            let mut s = self.state.borrow_mut();
            let Some(list) = s.list.as_mut() else { return };
            match update {
                ListUpdate::List { title, channel, count } => {
                    if list.picker.title.is_empty() {
                        a.set_list_title(title.as_str().into());
                        list.picker.title = title;
                    }
                    list.picker.channel = list.picker.channel.take().or(channel);
                    list.picker.count = list.picker.count.or(count);
                }
                ListUpdate::Entries(entries) => {
                    list.picker.append(entries);
                }
                ListUpdate::Done { more } => {
                    list.reading = None;
                    list.picker.more = more;
                }
                ListUpdate::Failed(e) => {
                    list.reading = None;
                    if list.picker.is_empty() {
                        drop(s);
                        self.list_failed(&a, &e);
                        return;
                    }
                    list.error = Some(self.video_error(&e));
                }
                ListUpdate::Video(info) => {
                    s.list = None;
                    drop(s);
                    self.show_video(&a, *info, '.');
                    a.set_single_reason(0);
                    a.set_probe_state(5);
                    return;
                }
            }
            if list.reading.is_none() && list.picker.is_empty() && list.error.is_none() {
                drop(s);
                self.list_failed(&a, &ExtractError::Unavailable);
                return;
            }
        }
        self.refresh_list(&a);
    }

    fn list_failed(&self, a: &AddState<'_>, e: &ExtractError) {
        self.state.borrow_mut().list = None;
        a.set_probe_error_kind(0);
        a.set_probe_code(0);
        a.set_probe_error(self.video_error(e).into());
        a.set_challenge(false);
        a.set_probe_state(2);
    }

    fn count_text(&self, n: usize, more: bool) -> String {
        let plus = if more { "+" } else { "" };
        if self.turkish {
            format!("{n}{plus} video")
        } else if n == 1 && !more {
            "1 video".to_owned()
        } else {
            format!("{n}{plus} videos")
        }
    }

    fn refresh_list(&self, a: &AddState<'_>) {
        let s = self.state.borrow();
        let Some(list) = &s.list else { return };
        let p = &list.picker;
        let turkish = self.turkish;
        let reading = list.reading.is_some();
        let known = p.count.and_then(|c| usize::try_from(c).ok());
        let total = known.unwrap_or(p.len());
        let count = self.count_text(total, known.is_none() && (p.more || reading));
        let info = match &p.channel {
            Some(c) => format!("{c} · {count}"),
            None => count,
        };
        a.set_list_info(info.into());

        let units = self.duration_units();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rows: Vec<ListRow> = p
            .page_rows()
            .into_iter()
            .map(|r| ListRow {
                index: i32::try_from(r.index).unwrap_or(i32::MAX),
                number: r.number.to_string().into(),
                title: r.title.into(),
                duration: r
                    .duration
                    .filter(|d| *d > 0.0)
                    .map_or_default(|d| format::duration(d.round() as u64, units))
                    .into(),
                available: r.available,
                checked: r.checked,
            })
            .collect();
        a.set_list_rows(ModelRc::new(VecModel::from(rows)));
        let page = p.page();
        let nav: Vec<ListNav> = p
            .nav()
            .into_iter()
            .map(|n| match n {
                Nav::Page(i) => ListNav {
                    page: i32::try_from(i).unwrap_or(0),
                    current: i == page,
                },
                Nav::Gap => ListNav {
                    page: -1,
                    current: false,
                },
            })
            .collect();
        a.set_list_nav(ModelRc::new(VecModel::from(nav)));
        a.set_list_page(i32::try_from(page).unwrap_or(0));
        let (from, to) = p.page_span();
        let shown = p.visible().len();
        let of = if p.filter().is_empty() && !p.hides_unavailable() {
            self.count_text(shown, p.more || reading)
        } else if turkish {
            format!("{shown} eşleşme")
        } else {
            format!("{shown} matches")
        };
        a.set_list_page_label(
            if shown == 0 {
                String::new()
            } else {
                format!("{from}–{to} / {of}")
            }
            .into(),
        );
        a.set_list_page_check(match p.page_check() {
            PageCheck::None => 0,
            PageCheck::Some => 1,
            PageCheck::All => 2,
        });
        self.set_list_texts(a, list, shown);
    }

    fn set_list_texts(&self, a: &AddState<'_>, list: &ListMode, shown: usize) {
        let p = &list.picker;
        let turkish = self.turkish;
        let reading = list.reading.is_some();
        let (chosen, spread) = p.summary();
        let chosen_text = match (turkish, spread > 1) {
            (true, true) => format!("{chosen} seçili ({spread} sayfada)"),
            (true, false) => format!("{chosen} seçili"),
            (false, true) => format!("{chosen} chosen (on {spread} pages)"),
            (false, false) => format!("{chosen} chosen"),
        };
        a.set_list_chosen_text(chosen_text.into());
        let filtering = !p.filter().is_empty() || p.hides_unavailable();
        let all_label = match (turkish, filtering) {
            (true, true) => format!("Eşleşen {shown}'ün tümü"),
            (false, true) => format!("All {shown} matches"),
            (true, false) if reading || p.more => format!("Yüklenenlerin tümü ({})", p.len()),
            (false, false) if reading || p.more => format!("All loaded ({})", p.len()),
            (true, false) => "Tümü".to_owned(),
            (false, false) => "All".to_owned(),
        };
        a.set_list_all_label(all_label.into());
        a.set_list_loading(reading);
        a.set_list_loading_text(
            if turkish {
                format!("Okunuyor: {}", self.count_text(p.len(), true))
            } else {
                format!("Reading: {}", self.count_text(p.len(), true))
            }
            .into(),
        );
        a.set_list_more(p.more);
        a.set_list_more_text(
            if turkish {
                format!("Listenin ilk {} videosu gösteriliyor.", p.len())
            } else {
                format!("The first {} videos of the list are shown.", p.len())
            }
            .into(),
        );
        a.set_list_error(list.error.clone().unwrap_or_default().into());
        a.set_list_preview(p.preview(&a.get_list_template()).into());
        if !list.asking {
            a.set_list_confirm("".into());
        }
    }

    fn with_list(&self, f: impl FnOnce(&mut ListMode)) {
        let Some(w) = self.window.upgrade() else { return };
        {
            let mut s = self.state.borrow_mut();
            let Some(list) = s.list.as_mut() else { return };
            f(list);
        }
        self.refresh_list(&w.global::<AddState>());
    }

    pub fn list_toggle(&self, index: usize, on: bool, shift: bool) {
        self.with_list(|l| {
            match l.anchor.filter(|_| shift) {
                Some(from) => l.picker.toggle_range(from, index, on),
                None => l.picker.toggle(index, on),
            }
            l.anchor = Some(index);
        });
    }

    pub fn list_all(&self, on: bool) {
        self.with_list(|l| l.picker.set_all(on));
    }

    pub fn list_page_checked(&self, on: bool) {
        self.with_list(|l| l.picker.set_page_checked(on));
    }

    pub fn list_go(&self, page: usize) {
        self.with_list(|l| l.picker.set_page(page));
    }

    pub fn list_filter_edited(&self) {
        let Some(w) = self.window.upgrade() else { return };
        let filter = w.global::<AddState>().get_list_filter();
        self.with_list(|l| l.picker.set_filter(&filter));
    }

    pub fn list_hide_edited(&self) {
        let Some(w) = self.window.upgrade() else { return };
        let hide = w.global::<AddState>().get_list_hide_unavailable();
        self.with_list(|l| l.picker.set_hide_unavailable(hide));
    }

    pub fn list_range_applied(&self) {
        let Some(w) = self.window.upgrade() else { return };
        let a = w.global::<AddState>();
        let text = a.get_list_range();
        let mut result = Ok(0);
        self.with_list(|l| result = l.picker.select_range(&text));
        let turkish = self.turkish;
        a.set_list_range_error(
            match result {
                Ok(_) => String::new(),
                Err(RangeError::Empty) if turkish => "Numara ya da aralık yazın, örneğin 1-20, 45".to_owned(),
                Err(RangeError::Empty) => "Type numbers or ranges, such as 1-20, 45".to_owned(),
                Err(RangeError::Invalid(part)) if turkish => format!("“{part}” bir numara ya da aralık değil"),
                Err(RangeError::Invalid(part)) => format!("“{part}” isn't a number or a range"),
            }
            .into(),
        );
    }

    pub fn list_load_more(&self) {
        let next = {
            let s = self.state.borrow();
            let Some(list) = &s.list else { return };
            list.picker.items().iter().map(|i| i.number).max().unwrap_or(0) + 1
        };
        let cookies = self
            .window
            .upgrade()
            .map(|w| w.global::<AddState>().get_cookies().to_string());
        self.read_list_from(next, cookies.filter(|c| !c.trim().is_empty()));
        if let Some(w) = self.window.upgrade() {
            self.refresh_list(&w.global::<AddState>());
        }
    }

    pub fn list_template_edited(&self) {
        if let Some(w) = self.window.upgrade() {
            self.refresh_list(&w.global::<AddState>());
        }
    }

    /// Whether the window should ask before adding `count` downloads; sets the question when so.
    pub(super) fn list_needs_confirm(&self, a: &AddState<'_>, count: usize) -> bool {
        let turkish = self.turkish;
        let mut s = self.state.borrow_mut();
        let Some(list) = s.list.as_mut() else { return false };
        let reading = list.reading.is_some();
        if list.confirmed || !(reading || count > CONFIRM_ABOVE) {
            return false;
        }
        let text = match (reading, turkish) {
            (true, true) => format!("Liste hâlâ okunuyor. Şimdi seçili {count} video eklensin mi?"),
            (true, false) => format!("The list is still being read. Add the {count} videos picked so far?"),
            (false, true) => format!("{count} ayrı indirme eklenecek. Devam edilsin mi?"),
            (false, false) => format!("This adds {count} separate downloads. Go on?"),
        };
        list.asking = true;
        a.set_list_confirm(text.into());
        a.set_list_confirm_waits(reading);
        true
    }

    pub fn list_confirm(&self, yes: bool) {
        let Some(w) = self.window.upgrade() else { return };
        {
            let mut s = self.state.borrow_mut();
            let Some(list) = s.list.as_mut() else { return };
            list.asking = false;
            list.confirmed = yes;
            if yes {
                list.stop();
            }
        }
        w.global::<AddState>().set_list_confirm("".into());
        if yes {
            self.submit();
        }
    }

    /// Whether a list is on show for `url` (options changing shouldn't read it again).
    pub(super) fn showing_list(&self) -> bool {
        self.state.borrow().list.is_some()
    }

    /// The chosen entries' addresses and file names, with the saved quality; empty outside list mode.
    pub(super) fn list_items(&self, a: &AddState<'_>) -> Vec<(String, String, PageSource)> {
        let s = self.state.borrow();
        let Some(list) = &s.list else { return Vec::new() };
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
        list.picker
            .checked()
            .into_iter()
            .map(|i| {
                (
                    list.picker.items()[i].entry.url.clone(),
                    format!("{}.{ext}", list.picker.file_name(&template, i)),
                    list_source(quality, languages.clone()),
                )
            })
            .collect()
    }

    /// Ends the list read, if one is running.
    pub(super) fn stop_list(&self) {
        if let Some(list) = self.state.borrow_mut().list.as_mut() {
            list.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_the_list_quality_as_a_cap() {
        assert_eq!(list_source(0, vec![]).height, None);
        assert_eq!(list_source(3, vec![]).height, Some(1080));
        let sound = list_source(HEIGHTS.len() + 1, vec!["tr".into()]);
        assert_eq!((sound.height, sound.vcodec.as_deref()), (None, Some("audio")));
        assert_eq!(sound.subtitles, vec!["tr".to_owned()]);
    }
}
