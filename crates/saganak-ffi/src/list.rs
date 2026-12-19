//! A playlist or channel being read and picked from on Android: the Rust side keeps the entries and the selection,
//! Kotlin draws the snapshot each call returns and waits for the next one with [`FfiListPicker::changed`].

use std::sync::{Arc, Mutex, PoisonError};

use saganak_service::list_picker::{ListPicker, Nav, PageCheck, RangeError};
use saganak_service::video_offer::error_text;
use saganak_service::{DownloadService, ListUpdate};
use tokio::sync::Notify;

use crate::Core;
use crate::video::{FfiVideoPage, seconds, video_page};

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiListRow {
    /// The entry's place in the whole list, for [`FfiListPicker::toggle`].
    pub index: u32,
    pub number: u64,
    pub title: String,
    /// Seconds; 0 when unknown.
    pub duration: i64,
    pub available: bool,
    pub checked: bool,
}

/// What the list card shows, as of `revision`.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiListView {
    pub revision: u64,
    pub title: String,
    pub channel: Option<String>,
    /// The list's length when known.
    pub count: Option<u64>,
    pub rows: Vec<FfiListRow>,
    /// The page bar: page numbers from 0, -1 for a gap.
    pub nav: Vec<i32>,
    pub page: u32,
    pub pages: u32,
    /// The first and last place (1 based) the page shows, among `shown`.
    pub span_from: u32,
    pub span_to: u32,
    pub shown: u32,
    pub loaded: u32,
    pub checked: u32,
    pub checked_pages: u32,
    /// 0 none, 1 some, 2 all of the page's entries are picked.
    pub page_check: u8,
    /// Everything loaded is picked as a rule; later entries come picked too.
    pub all_loaded: bool,
    pub filtering: bool,
    pub hide_unavailable: bool,
    pub reading: bool,
    pub more: bool,
    /// A read that failed after giving entries.
    pub error: Option<String>,
    /// The read failed before any entry: the list can't be shown.
    pub failed: Option<String>,
    /// The address is a single video after all.
    pub video: Option<FfiVideoPage>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiListItem {
    pub url: String,
    pub file_name: String,
}

#[derive(Default)]
struct State {
    picker: ListPicker,
    revision: u64,
    reading: bool,
    cancelled: bool,
    error: Option<String>,
    failed: Option<String>,
    video: Option<FfiVideoPage>,
}

#[derive(uniffi::Object)]
pub struct FfiListPicker {
    url: String,
    cookies: Option<String>,
    service: DownloadService,
    turkish: bool,
    handle: tokio::runtime::Handle,
    state: Mutex<State>,
    notify: Notify,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl FfiListPicker {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, f: impl FnOnce(&mut State)) -> FfiListView {
        let mut s = self.lock();
        f(&mut s);
        s.revision += 1;
        let view = view(&s);
        drop(s);
        self.notify.notify_waiters();
        view
    }

    fn read_from(self: &Arc<Self>, first: u64) {
        let me = Arc::clone(self);
        self.change(|s| {
            s.reading = true;
            s.error = None;
        });
        let task = self.handle.spawn(async move {
            let mut read = me.service.read_list(&me.url, first, me.cookies.clone());
            while let Some(update) = read.next().await {
                me.apply(update);
            }
            me.change(|s| s.reading = false);
        });
        if let Some(old) = self.task.lock().unwrap_or_else(PoisonError::into_inner).replace(task) {
            old.abort();
        }
    }

    fn apply(&self, update: ListUpdate) {
        let turkish = self.turkish;
        let video = match &update {
            ListUpdate::Video(info) => Some(video_page(info, &self.service, turkish)),
            _ => None,
        };
        self.change(|s| match update {
            ListUpdate::List { title, channel, count } => {
                if s.picker.title.is_empty() {
                    s.picker.title = title;
                }
                s.picker.channel = s.picker.channel.take().or(channel);
                s.picker.count = s.picker.count.or(count);
            }
            ListUpdate::Entries(entries) => {
                s.picker.append(entries);
            }
            ListUpdate::Done { more } => {
                s.picker.more = more;
                s.reading = false;
                if s.picker.is_empty() {
                    s.failed = Some(error_text(&saganak_ytdlp::ExtractError::Unavailable, turkish));
                }
            }
            ListUpdate::Failed(e) => {
                s.reading = false;
                if s.picker.is_empty() {
                    s.failed = Some(error_text(&e, turkish));
                } else {
                    s.error = Some(error_text(&e, turkish));
                }
            }
            ListUpdate::Video(_) => {
                s.reading = false;
                s.video = video;
            }
        });
    }
}

fn view(s: &State) -> FfiListView {
    let p = &s.picker;
    let n = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    let (span_from, span_to) = p.page_span();
    let (checked, checked_pages) = p.summary();
    FfiListView {
        revision: s.revision,
        title: p.title.clone(),
        channel: p.channel.clone(),
        count: p.count,
        rows: p
            .page_rows()
            .into_iter()
            .map(|r| FfiListRow {
                index: n(r.index),
                number: r.number,
                title: r.title,
                duration: seconds(r.duration),
                available: r.available,
                checked: r.checked,
            })
            .collect(),
        nav: p
            .nav()
            .into_iter()
            .map(|x| match x {
                Nav::Page(i) => i32::try_from(i).unwrap_or(i32::MAX),
                Nav::Gap => -1,
            })
            .collect(),
        page: n(p.page()),
        pages: n(p.pages()),
        span_from: n(span_from),
        span_to: n(span_to),
        shown: n(p.visible().len()),
        loaded: n(p.len()),
        checked: n(checked),
        checked_pages: n(checked_pages),
        page_check: match p.page_check() {
            PageCheck::None => 0,
            PageCheck::Some => 1,
            PageCheck::All => 2,
        },
        all_loaded: p.all_loaded(),
        filtering: !p.filter().is_empty() || p.hides_unavailable(),
        hide_unavailable: p.hides_unavailable(),
        reading: s.reading,
        more: p.more,
        error: s.error.clone(),
        failed: s.failed.clone(),
        video: s.video.clone(),
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl FfiListPicker {
    pub fn view(&self) -> FfiListView {
        view(&self.lock())
    }

    /// Waits for a view newer than `after`; `None` once the picker was cancelled.
    pub async fn changed(&self, after: u64) -> Option<FfiListView> {
        loop {
            let notified = self.notify.notified();
            {
                let s = self.lock();
                if s.cancelled {
                    return None;
                }
                if s.revision > after {
                    return Some(view(&s));
                }
            }
            notified.await;
        }
    }

    pub fn toggle(&self, index: u32, on: bool) -> FfiListView {
        self.change(|s| s.picker.toggle(index as usize, on))
    }

    pub fn set_all(&self, on: bool) -> FfiListView {
        self.change(|s| s.picker.set_all(on))
    }

    pub fn set_page_checked(&self, on: bool) -> FfiListView {
        self.change(|s| s.picker.set_page_checked(on))
    }

    pub fn go(&self, page: u32) -> FfiListView {
        self.change(|s| s.picker.set_page(page as usize))
    }

    pub fn set_filter(&self, filter: String) -> FfiListView {
        self.change(|s| s.picker.set_filter(&filter))
    }

    pub fn set_hide_unavailable(&self, hide: bool) -> FfiListView {
        self.change(|s| s.picker.set_hide_unavailable(hide))
    }

    /// Picks the entries `text` names ("1-20, 45, 60-"); the error to show when it can't be read.
    pub fn select_range(&self, text: String) -> Option<String> {
        let turkish = self.turkish;
        let mut error = None;
        self.change(|s| {
            error = match s.picker.select_range(&text) {
                Ok(_) => None,
                Err(RangeError::Empty) if turkish => Some("Numara ya da aralık yazın, örneğin 1-20, 45".to_owned()),
                Err(RangeError::Empty) => Some("Type numbers or ranges, such as 1-20, 45".to_owned()),
                Err(RangeError::Invalid(part)) if turkish => Some(format!("“{part}” bir numara ya da aralık değil")),
                Err(RangeError::Invalid(part)) => Some(format!("“{part}” isn't a number or a range")),
            };
        });
        error
    }

    /// Reads the entries after the loaded ones.
    pub fn load_more(self: Arc<Self>) {
        let next = self.lock().picker.items().iter().map(|i| i.number).max().unwrap_or(0) + 1;
        self.read_from(next);
    }

    /// Ends the read, keeping what was read.
    pub fn stop(&self) {
        if let Some(task) = self.task.lock().unwrap_or_else(PoisonError::into_inner).take() {
            task.abort();
        }
        self.change(|s| s.reading = false);
    }

    /// Ends the read and wakes whoever waits in [`Self::changed`]; the picker is done with.
    pub fn cancel(&self) {
        if let Some(task) = self.task.lock().unwrap_or_else(PoisonError::into_inner).take() {
            task.abort();
        }
        self.change(|s| {
            s.reading = false;
            s.cancelled = true;
        });
    }

    /// The picked entries' addresses and file names (without extension) by `template`.
    pub fn items(&self, template: String) -> Vec<FfiListItem> {
        let s = self.lock();
        s.picker
            .checked()
            .into_iter()
            .map(|i| FfiListItem {
                url: s.picker.items()[i].entry.url.clone(),
                file_name: s.picker.file_name(&template, i),
            })
            .collect()
    }

    pub fn preview(&self, template: String) -> String {
        self.lock().picker.preview(&template)
    }
}

impl Drop for FfiListPicker {
    fn drop(&mut self) {
        if let Some(task) = self.task.get_mut().unwrap_or_else(PoisonError::into_inner).take() {
            task.abort();
        }
    }
}

#[uniffi::export]
impl Core {
    /// Starts reading the playlist or channel at `url`; the browser's `cookies` are used only when needed.
    pub fn open_list(&self, url: String, cookies: Option<String>) -> Arc<FfiListPicker> {
        let picker = Arc::new(FfiListPicker {
            url,
            cookies: cookies.filter(|c| !c.trim().is_empty()),
            service: self.service.clone(),
            turkish: self.turkish,
            handle: self.rt.handle().clone(),
            state: Mutex::new(State::default()),
            notify: Notify::new(),
            task: Mutex::new(None),
        });
        picker.read_from(1);
        picker
    }
}
