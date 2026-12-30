//! The files sent to other devices, which have entries of their own in the download list.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;

use saganak_domain::download::{Download, DownloadId};
use saganak_domain::files::category_of;
use saganak_domain::format;
use saganak_domain::requests::{FileState, SentFile, SentState};
use saganak_i18n::texts;
use saganak_service::SendingStats;
use slint::{ComponentHandle, Model, SharedString};

use super::undo::SnackAction;
use super::{ListState, Presenter, StatusFilter, desktop, keep_rows, later, ui_row};
use crate::list::sends::{Going, Sending, entry_id, sent_id};
use crate::list::{self, Between, Figures, Formats};
use crate::platform::{open_file, show_in_folder};
use crate::{AppWindow, DownloadRow, SendFile, SendState};

/// How many seconds of its speed are kept for the details.
const SAMPLES: usize = 120;

pub type Speeds = HashMap<i64, VecDeque<u64>>;

impl ListState {
    pub(super) fn send(&self, id: DownloadId) -> Option<&Sending> {
        let id = sent_id(id)?;
        self.sends.iter().find(|x| x.request.id == id)
    }

    /// The downloads and what is sent, without the deleted ones.
    pub(super) fn entries(&self) -> impl Iterator<Item = &Download> {
        self.items.iter().chain(self.sends.iter().map(|x| &x.entry))
    }

    pub(super) fn can_pause(&self, d: &Download) -> bool {
        self.send(d.id).map_or_else(|| d.status.can_pause(), Sending::can_pause)
    }

    pub(super) fn can_resume(&self, d: &Download) -> bool {
        self.send(d.id)
            .map_or_else(|| d.status.can_resume(), |x| x.is_paused() || x.retries())
    }
}

/// What it is sorted by, all of it on the side of the uploads.
pub fn figures(x: &Sending) -> Figures {
    Figures {
        up: Some(x.speed).filter(|n| *n > 0),
        eta: x.left(),
        ..Figures::default()
    }
}

pub fn row(x: &Sending, selected: bool, f: &Formats<'_>) -> DownloadRow {
    let offer = x.request.offer.unwrap_or_default();
    let mut row = ui_row(&x.entry, None, selected, false, f);
    if offer.files > 1 {
        row.name = texts().get("send_name", &[&row.name, &(offer.files - 1)]).into();
    }
    row.between = 1;
    row.device = x.request.device_name.as_str().into();
    row.site = row.device.clone();
    row.send_state = x.state;
    row.send_error = x.request.error.as_deref().unwrap_or_default().into();
    row.files = i32::try_from(offer.files).unwrap_or(i32::MAX);
    if x.speed > 0 {
        row.up_speed = format::speed(x.speed, f.bits, f.decimal).into();
    }
    if let Some(left) = x.left() {
        row.eta = format::duration(left, f.units).into();
        row.left = format::short_duration(left, f.units).into();
    }
    row
}

const fn file_state(s: FileState) -> i32 {
    match s {
        FileState::Waiting => 0,
        FileState::Running => 1,
        FileState::Paused => 2,
        FileState::Failed => 3,
        FileState::Done => 4,
        FileState::Cancelled => 5,
        FileState::Lost => 6,
    }
}

pub fn file_row(file: &SentFile, f: &Formats<'_>) -> SendFile {
    let done = if file.state == FileState::Done {
        file.size
    } else {
        file.done.min(file.size)
    };
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let progress = (done as f64 / file.size.max(1) as f64) as f32;
    SendFile {
        name: file.name.as_str().into(),
        size: format::bytes(file.size, f.decimal).into(),
        // An empty file is there as soon as it is sent.
        progress: if file.state == FileState::Done { 1.0 } else { progress },
        state: file_state(file.state),
        category: list::category_index(category_of(&file.name, None)),
    }
}

/// Puts what the details tell about it into the panel.
pub fn fill(s: &SendState<'_>, x: &Sending, files: &[SentFile], speeds: &[u64], f: &Formats<'_>) {
    let bytes = |n| format::bytes(n, f.decimal);
    let row = row(x, false, f);
    s.set_shown(true);
    s.set_name(row.name);
    s.set_sizes(
        format!(
            "{} / {}",
            bytes(x.entry.downloaded_bytes),
            bytes(x.entry.total_bytes.unwrap_or(0))
        )
        .into(),
    );
    s.set_progress(row.progress);
    s.set_state(x.state);
    s.set_error(row.send_error);
    s.set_device(row.device);
    s.set_files(row.files);
    let arrived = files.iter().filter(|f| f.state == FileState::Done).count();
    s.set_arrived(i32::try_from(arrived).unwrap_or(i32::MAX));
    s.set_added(crate::detail::date(x.request.created_at).into());
    s.set_speed(row.up_speed);
    s.set_sent(bytes(x.entry.downloaded_bytes).into());
    s.set_left(row.eta);
    let top = speeds.iter().copied().max().unwrap_or(0).max(1);
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let history: Vec<f32> = speeds.iter().map(|v| (*v as f64 / top as f64) as f32).collect();
    s.set_path(crate::detail::graph_path(&history).into());
    s.set_points(i32::try_from(history.len()).unwrap_or(0));
    let rows = files.iter().map(|file| file_row(file, f)).collect();
    keep_rows(&s.get_rows(), rows, |m| s.set_rows(m));
}

impl Presenter {
    /// Reads what was sent; whether anything about it changed.
    pub(super) fn load_sends(&self) -> bool {
        let mut offers = self.service.sent();
        offers.retain(|r| r.offer.is_some());
        let same = {
            let s = self.state.borrow();
            s.sends.iter().map(|x| &x.request).eq(&offers)
        };
        if !same {
            let sends = offers.into_iter().map(|r| Sending::new(r, Going::default())).collect();
            self.state.borrow_mut().sends = sends;
        }
        self.renew_sends() || !same
    }

    /// Works out how the files go now; whether the state of any of them changed.
    pub(super) fn renew_sends(&self) -> bool {
        let mut guard = self.state.borrow_mut();
        let s = &mut *guard;
        let mut held: HashMap<String, bool> = HashMap::new();
        let mut changed = false;
        for x in &mut s.sends {
            let device = &x.request.device_id;
            if x.request.state == SentState::Accepted && !held.contains_key(device) {
                held.insert(device.clone(), self.service.sending_held(device));
            }
            let going = Going {
                stats: s.sending.get(&x.request.id).copied(),
                held: held.get(device).copied().unwrap_or_default(),
            };
            changed |= x.go(going);
        }
        changed
    }

    pub(super) fn sending_changed(&self, sending: BTreeMap<i64, SendingStats>) {
        {
            let mut s = self.state.borrow_mut();
            for (id, now) in &sending {
                let speeds = s.send_speeds.entry(*id).or_default();
                speeds.push_back(now.speed);
                if speeds.len() > SAMPLES {
                    speeds.pop_front();
                }
            }
            s.sending = sending;
        }
        if self.renew_sends() {
            self.refresh();
            return;
        }
        self.update_taskbar();
        self.paint_status_line();
        if !desktop::unseen() {
            self.paint_sends();
        }
    }

    /// Paints the rows of what is being sent again.
    fn paint_sends(&self) {
        let rows: Vec<(usize, DownloadRow)> = {
            let s = self.state.borrow();
            self.with_formats(|f| {
                s.sending
                    .keys()
                    .filter_map(|id| {
                        let id = entry_id(*id);
                        Some((
                            *s.shown.get(&id)?,
                            super::list_row_with(&s.send(id)?.entry, &s, None, f),
                        ))
                    })
                    .collect()
            })
        };
        for (index, row) in rows {
            if index < self.rows.row_count() {
                self.rows.set_row_data(index, row);
            }
        }
        self.keep_sorted();
        if self.selected().is_some_and(|id| sent_id(id).is_some()) {
            self.show_detail();
        }
    }

    /// Fills the details of something sent, if `id` is that.
    pub(super) fn show_send(&self, w: &AppWindow, id: Option<DownloadId>) {
        let st = w.global::<SendState>();
        let s = self.state.borrow();
        let Some(x) = id.and_then(|id| s.send(id)) else {
            st.set_shown(false);
            return;
        };
        let files = self.service.sent_files(x.request.id);
        let speeds: Vec<u64> = s
            .send_speeds
            .get(&x.request.id)
            .map_or_default(|v| v.iter().copied().collect());
        self.with_formats(|f| fill(&st, x, &files, &speeds, f));
    }

    pub(super) fn pause_sends(&self, ids: &[i64]) {
        for id in ids {
            self.service.pause_sent(*id);
        }
    }

    /// Goes on with the paused ones and sends those again that couldn't be sent.
    pub(super) fn resume_sends(&self, ids: &[i64]) {
        for id in ids {
            let act = self
                .state
                .borrow()
                .send(entry_id(*id))
                .map(|x| (x.is_paused(), x.retries()));
            match act {
                Some((true, _)) => {
                    self.service.resume_sent(*id);
                }
                Some((_, true)) => self.send_again(*id),
                _ => {}
            }
        }
    }

    /// Sends what didn't arrive of these once more.
    pub(super) fn repeat_sends(&self, ids: &[i64]) {
        for id in ids {
            let repeats = self.state.borrow().send(entry_id(*id)).is_some_and(Sending::can_repeat);
            if repeats {
                self.send_again(*id);
            }
        }
    }

    fn send_again(&self, id: i64) {
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let device = service.sent().into_iter().find(|s| s.id == id).map(|s| s.device_id);
            if let Err(e) = service.send_again(id) {
                later(move |p| p.snack(&p.refused_text(&device.unwrap_or_default(), &e), SnackAction::None));
            }
        });
    }

    /// Takes them out of the list, ending those that aren't over; the files stay where they are.
    pub(super) fn remove_sends(&self, ids: &[i64]) {
        if ids.is_empty() {
            return;
        }
        self.service.remove_sent(ids);
        self.load_sends();
        let mut s = self.state.borrow_mut();
        let gone: Vec<DownloadId> = ids.iter().copied().map(entry_id).collect();
        s.undo.forget(&gone);
        for id in &gone {
            s.selection.selected.remove(id);
        }
        s.send_speeds.retain(|id, _| !ids.contains(id));
        drop(s);
        self.refresh();
    }

    /// The first file of something sent, where it is on this computer, and whether it is the only one.
    fn send_place(&self, id: i64) -> Option<(PathBuf, bool)> {
        let files = self.service.sent_files(id);
        let first = files.first().map(|f| PathBuf::from(&f.place))?;
        first.is_absolute().then_some((first, files.len() == 1))
    }

    pub(super) fn show_send_folder(&self, id: i64) {
        if let Some((path, _)) = self.send_place(id) {
            show_in_folder(&path);
        }
    }

    /// A double click: opens the file, or shows which ones there are.
    pub(super) fn send_activated(&self, id: i64) {
        match self.send_place(id) {
            Some((path, true)) => open_file(&path),
            _ => self.open_details_of(entry_id(id)),
        }
    }

    /// The button of a row in the comfortable list.
    pub(super) fn send_primary(&self, id: i64) {
        let Some(x) = self.state.borrow().send(entry_id(id)).cloned() else {
            return;
        };
        if x.can_pause() {
            self.pause_sends(&[id]);
        } else if x.is_paused() {
            self.resume_sends(&[id]);
        } else if x.can_repeat() {
            self.repeat_sends(&[id]);
        } else if x.is_over() {
            self.show_send_folder(id);
        } else {
            self.service.cancel_sent(id);
        }
    }

    pub(super) fn send_menu(&self, id: i64, action: &str) {
        match action {
            "open" => self.send_activated(id),
            "folder" => self.show_send_folder(id),
            "pause" => self.pause_sends(&[id]),
            "resume" => self.resume_sends(&[id]),
            "again" => self.repeat_sends(&[id]),
            "stop" => {
                self.service.cancel_sent(id);
            }
            "delete" => self.delete_later(vec![entry_id(id)]),
            _ => {}
        }
    }

    /// Shows only what goes to other devices or comes from them, or everything again for -1.
    pub(super) fn set_between(&self, index: i32) {
        let between = Between::from_index(index);
        let sent = between == Some(Between::Sent);
        let leaves = {
            let mut s = self.state.borrow_mut();
            s.filter.between = between;
            if sent {
                s.filter.category = None;
                s.filter.queue = None;
                #[cfg(feature = "torrent")]
                {
                    s.extra.filter = None;
                }
            }
            sent && s.filter.status == StatusFilter::Deleted
        };
        let Some(w) = self.window() else { return };
        w.set_between_filter(index);
        if sent {
            w.set_category_filter(-1);
            w.set_queue_filter(-1);
        }
        if leaves {
            self.set_status(0);
        } else {
            self.refresh();
        }
    }

    /// Another filter that nothing sent can pass takes the place of the one for them.
    pub(super) fn leave_sent(&self) {
        let mut s = self.state.borrow_mut();
        if s.filter.between == Some(Between::Sent) {
            s.filter.between = None;
            drop(s);
            if let Some(w) = self.window() {
                w.set_between_filter(-1);
            }
        }
    }

    /// Shows what is sent in the list.
    pub(super) fn open_sending(&self) {
        let Some(w) = self.window() else { return };
        w.set_section(0);
        if !w.get_query().is_empty() {
            w.set_query(SharedString::new());
            self.state.borrow_mut().filter.query.clear();
        }
        self.set_between(0);
    }
}
