//! The files and the paired devices in the window that sends them.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use saganak_domain::download::DownloadId;
use saganak_domain::files;
use saganak_i18n::texts;
use saganak_service::{Device, RefusedFiles, ShareFile};
use slint::{ComponentHandle, SharedString};

use super::devices::system;
use super::pick::{Ask, pick_all};
use super::requests::when;
use super::undo::SnackAction;
use super::{Presenter, later};
use crate::adding::now_ms;
use crate::calendar::Names;
use crate::{SendDeviceRow, SendFileRow, SendFilesState, list};

const MOST: usize = 100;
/// A device heard from this lately can be reached most probably.
const NEAR_MS: i64 = 5 * 60_000;

struct Chosen {
    file: ShareFile,
    size: u64,
}

/// Why a file wasn't taken.
#[derive(Debug, PartialEq, Eq)]
enum Left {
    Folder,
    Unreadable(String),
}

#[derive(Default)]
struct Open {
    /// Counts the times it opened, so what was read for an earlier one is dropped.
    times: u64,
    files: Vec<Chosen>,
    devices: BTreeSet<String>,
    /// How many devices were paired when it was last painted.
    paired: usize,
    /// How many times files are being read or offered now.
    work: usize,
}

thread_local! {
    static OPEN: RefCell<Open> = RefCell::default();
}

/// The file with its size.
fn read(file: ShareFile) -> Result<Chosen, Left> {
    match std::fs::metadata(&file.place) {
        Ok(m) if m.is_file() => Ok(Chosen { size: m.len(), file }),
        Ok(m) if m.is_dir() => Err(Left::Folder),
        _ => Err(Left::Unreadable(file.name)),
    }
}

/// Adds those not there yet.
fn add_new(files: &mut Vec<Chosen>, more: Vec<Chosen>) {
    let mut known: BTreeSet<String> = files.iter().map(|c| c.file.place.clone()).collect();
    files.extend(more.into_iter().filter(|c| known.insert(c.file.place.clone())));
}

pub fn device_choice(d: &Device, chosen: bool, seen: String, now: i64) -> SendDeviceRow {
    let old = d.files == Some(false);
    SendDeviceRow {
        id: d.id.as_str().into(),
        name: d.name.as_str().into(),
        system: system(d.kind),
        seen: seen.into(),
        near: now - d.seen_at < NEAR_MS,
        old,
        chosen: chosen && !old,
    }
}

fn at_paths(paths: Vec<PathBuf>) -> Vec<ShareFile> {
    let file = |p: PathBuf| {
        let place = p.to_string_lossy().into_owned();
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
        ShareFile {
            name: name.unwrap_or_else(|| place.clone()),
            place,
        }
    };
    paths.into_iter().map(file).collect()
}

impl Presenter {
    /// Opens the window with these files, or adds them to it when it is open.
    pub(super) fn send_paths(self: &Rc<Self>, paths: Vec<PathBuf>) {
        self.send_box(at_paths(paths));
    }

    /// Opens the window with the files of finished downloads.
    pub(super) fn choose_devices(&self, ids: &[DownloadId]) {
        let (service, ids) = (self.service.clone(), ids.to_vec());
        self.rt.spawn_blocking(move || {
            let files = service.shareable(&ids);
            later(move |p| match files {
                Ok(files) => p.send_box(files),
                Err(e) => p.snack(&p.refused_text("", &e), SnackAction::None),
            });
        });
    }

    /// Starts with no file, and with the device when there is only one.
    pub(super) fn start_sending_anew(&self) {
        Self::forget_files_to_send();
        self.paint_send_box();
    }

    pub(super) fn forget_files_to_send() {
        OPEN.with_borrow_mut(|o| {
            *o = Open {
                times: o.times + 1,
                ..Open::default()
            };
        });
    }

    fn send_box(self: &Rc<Self>, files: Vec<ShareFile>) {
        self.show_share();
        self.add_to_box(files);
    }

    fn add_to_box(&self, files: Vec<ShareFile>) {
        let Some(w) = self.share_window().filter(|_| !files.is_empty()) else {
            return;
        };
        let st = w.global::<SendFilesState>();
        st.set_error(SharedString::new());
        st.set_sent(SharedString::new());
        begin_work(&st);
        let times = OPEN.with_borrow(|o| o.times);
        self.rt.spawn_blocking(move || {
            let read: Vec<_> = files.into_iter().map(read).collect();
            later(move |p| p.files_read(times, read));
        });
    }

    fn files_read(&self, times: u64, read: Vec<Result<Chosen, Left>>) {
        let Some(w) = self.share_window().filter(|_| still_open(times)) else {
            return;
        };
        let st = w.global::<SendFilesState>();
        let (mut unread, mut folders) = (None, false);
        let mut more = Vec::new();
        for file in read {
            match file {
                Ok(file) => more.push(file),
                Err(Left::Folder) => folders = true,
                Err(Left::Unreadable(name)) => unread = unread.or(Some(name)),
            }
        }
        OPEN.with_borrow_mut(|o| add_new(&mut o.files, more));
        end_work(&st);
        if let Some(name) = unread {
            st.set_error(texts().get("send_unreadable", &[&name]).into());
        } else if folders {
            st.set_error(texts().get("send_no_folders", &[]).into());
        }
        self.paint_send_box();
    }

    pub(super) fn paint_send_box(&self) {
        let Some(w) = self.share_window() else { return };
        let st = w.global::<SendFilesState>();
        let (names, now) = (Names::new(&texts()), now_ms());
        let devices = self.service.devices();
        OPEN.with_borrow_mut(|o| {
            let before = std::mem::replace(&mut o.paired, devices.len());
            if before == 0
                && let [one] = devices.as_slice()
            {
                o.devices.insert(one.id.clone());
            }
            o.devices
                .retain(|id| devices.iter().any(|d| d.id == *id && d.files != Some(false)));
            let files = o.files.iter().map(|c| SendFileRow {
                name: c.file.name.as_str().into(),
                size: self.bytes(c.size).into(),
                category: list::category_index(files::category_of(&c.file.name, None)),
            });
            super::keep_rows(&st.get_files(), files.collect(), |m| st.set_files(m));
            let rows = devices.iter().map(|d| {
                let seen = when(d.seen_at, now, &names, &texts());
                device_choice(d, o.devices.contains(&d.id), seen, now)
            });
            super::keep_rows(&st.get_devices(), rows.collect(), |m| st.set_devices(m));
            st.set_size(self.bytes(o.files.iter().map(|c| c.size).sum()).into());
            st.set_too_many(o.files.len() > MOST);
            st.set_any_chosen(!o.devices.is_empty());
        });
    }

    pub(super) fn add_files_to_send(&self) {
        let Some(w) = self.share_window() else { return };
        pick_all(w.window(), rfd::AsyncFileDialog::new(), Ask::Files, |p, files| {
            p.add_to_box(at_paths(files));
        });
    }

    pub(super) fn remove_file_to_send(&self, index: i32) {
        OPEN.with_borrow_mut(|o| {
            if let Some(i) = usize::try_from(index).ok().filter(|i| *i < o.files.len()) {
                o.files.remove(i);
            }
        });
        self.paint_send_box();
    }

    pub(super) fn toggle_send_device(&self, id: &str) {
        OPEN.with_borrow_mut(|o| {
            if !o.devices.remove(id) {
                o.devices.insert(id.to_owned());
            }
        });
        self.paint_send_box();
    }

    /// Offers the files to each chosen device by itself.
    pub(super) fn send_box_files(&self) {
        let Some(w) = self.share_window() else { return };
        let st = w.global::<SendFilesState>();
        if st.get_busy() {
            return;
        }
        begin_work(&st);
        st.set_error(SharedString::new());
        st.set_sent(SharedString::new());
        let service = self.service.clone();
        let (times, files, devices) = OPEN.with_borrow(|o| {
            let files: Vec<ShareFile> = o.files.iter().map(|c| c.file.clone()).collect();
            (o.times, files, o.devices.clone())
        });
        self.rt.spawn_blocking(move || {
            let sent: Vec<_> = devices
                .into_iter()
                .map(|id| {
                    let sent = service.send_files(&id, files.clone());
                    (id, sent.err())
                })
                .collect();
            later(move |p| p.box_sent(times, &files, &sent));
        });
    }

    fn box_sent(&self, times: u64, files: &[ShareFile], sent: &[(String, Option<RefusedFiles>)]) {
        let refused = sent.iter().find_map(|(id, e)| Some(self.refused_text(id, e.as_ref()?)));
        let taken = sent.iter().filter(|(_, e)| e.is_none());
        let taken: Vec<&String> = taken.map(|(id, _)| id).collect();
        let names: Vec<String> = taken.iter().map(|id| self.device_named(id)).collect();
        let names = names.join(", ");
        let Some(w) = self.share_window().filter(|_| still_open(times)) else {
            let text = refused.unwrap_or_else(|| texts().get("req_sending", &[&names]));
            self.snack(&text, SnackAction::None);
            return;
        };
        let st = w.global::<SendFilesState>();
        end_work(&st);
        if let Some(text) = refused {
            OPEN.with_borrow_mut(|o| o.devices.retain(|id| !taken.contains(&id)));
            st.set_error(text.into());
        } else {
            OPEN.with_borrow_mut(|o| o.files.retain(|c| !files.iter().any(|f| f.place == c.file.place)));
            st.set_sent(texts().get("send_on_way", &[&names, &files.len()]).into());
        }
        self.paint_send_box();
    }

    /// Why a device wasn't sent files.
    pub(super) fn refused_text(&self, device: &str, refused: &RefusedFiles) -> String {
        let key = match refused {
            RefusedFiles::Unreadable(file) => return texts().get("send_unreadable", &[file]),
            RefusedFiles::Full => "req_send_full",
            _ => "req_send_failed",
        };
        texts().get(key, &[&self.device_named(device)])
    }
}

/// Whether the window is still the one that was opened the given time.
fn still_open(times: u64) -> bool {
    OPEN.with_borrow(|o| o.times == times)
}

/// Nothing can be sent until everything that began has ended.
fn begin_work(st: &SendFilesState<'_>) {
    OPEN.with_borrow_mut(|o| o.work += 1);
    st.set_busy(true);
}

fn end_work(st: &SendFilesState<'_>) {
    let left = OPEN.with_borrow_mut(|o| {
        o.work = o.work.saturating_sub(1);
        o.work
    });
    st.set_busy(left > 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_added_once() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let file = |name: &str| ShareFile {
            place: dir.path().join(name).to_string_lossy().into_owned(),
            name: name.into(),
        };
        std::fs::write(dir.path().join("a.txt"), "text").unwrap();
        std::fs::write(dir.path().join("b.txt"), "").unwrap();
        std::fs::create_dir(dir.path().join("c")).unwrap();
        for name in ["c", "missing"] {
            let left = if name == "c" {
                Left::Folder
            } else {
                Left::Unreadable(name.to_owned())
            };
            assert_eq!(read(file(name)).map(|c| c.size), Err(left));
        }
        let more = |names: &[&str]| names.iter().filter_map(|n| read(file(n)).ok()).collect();
        let mut files = Vec::new();
        add_new(&mut files, more(&["a.txt", "a.txt"]));
        add_new(&mut files, more(&["a.txt", "b.txt"]));
        let sizes: Vec<(&str, u64)> = files.iter().map(|c| (c.file.name.as_str(), c.size)).collect();
        assert_eq!(sizes, [("a.txt", 4), ("b.txt", 0)]);
    }
}
