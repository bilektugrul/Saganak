//! Files for paired devices: whether they may go now, offering them and taking them back.

use std::net::Ipv4Addr;
use std::time::Duration;

use saganak_domain::download::{DownloadId, Status};
use saganak_domain::files;
use saganak_domain::network::TransferKind;
use saganak_domain::requests::{FileState, SentFile, SentRequest, SentState};
use saganak_domain::torrent::names::{NameRules, check_component};
use saganak_engine::now_ms;

use super::book::Device;
use super::messages::Note;
use super::outbox::{MAX_QUEUED, WriteError, told_state};
use super::{HELLO, client, to_hex};
use crate::network_rules::Hold;
use crate::requests::{OfferedFile, clean_text};
use crate::service::{DownloadService, Inner, lock};

/// The most files one offer has.
const MAX_FILES: usize = 100;
/// How long the way back to the sender may take.
const REACH: Duration = Duration::from_secs(3);

/// A file to send: where it is and what it is called there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareFile {
    /// A path, a document address on Android, or what [`DownloadService::hold_file`] returned.
    pub place: String,
    pub name: String,
}

/// Why no files were offered; the text is a code for the interfaces.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RefusedFiles {
    /// Not a paired device.
    #[error("device")]
    Device,
    /// Its version can't receive files.
    #[error("old")]
    Old,
    #[error("many")]
    TooMany,
    #[error("full")]
    Full,
    /// This file can't be read.
    #[error("unreadable")]
    Unreadable(String),
    #[error("store")]
    Store,
}

/// A file name from another device as it is saved here: one plain part of a path that shows all it is.
fn clean_name(name: &str) -> String {
    let shown: String = clean_text(name, usize::MAX)
        .chars()
        .filter(|c| !matches!(c, '\u{00AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}'))
        .collect();
    let name = files::sanitize(&shown, "file");
    let name = name.trim_end_matches(['.', ' ']);
    let name = if name.is_empty() { "file" } else { name };
    let windows = NameRules {
        windows: true,
        case_insensitive: true,
        max_component: files::MAX_NAME_BYTES,
    };
    if check_component(name, &windows).is_ok() {
        return name.to_owned();
    }
    let mut safe = format!("_{name}");
    while safe.len() > files::MAX_NAME_BYTES {
        safe.pop();
    }
    safe
}

/// Whether it looks like the tags this app makes; it is written into the headers of requests.
fn is_tag(tag: &str) -> bool {
    let hex = |text: &str, most: usize| {
        (1..=most).contains(&text.len()) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    tag.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"')?.split_once('-'))
        .is_some_and(|(size, changed)| hex(size, 16) && hex(changed, 32))
}

/// The offered files with names that can be used here; `None` when something about them can't be right.
pub(super) fn checked_files(offered: Vec<OfferedFile>) -> Option<Vec<OfferedFile>> {
    if !(1..=MAX_FILES).contains(&offered.len()) {
        return None;
    }
    let mut total = 0_u64;
    let checked = offered.into_iter().zip(0_u32..).map(|(f, no)| {
        total = total.checked_add(f.size).filter(|t| i64::try_from(*t).is_ok())?;
        let name = clean_name(&f.name);
        (f.no == no && is_tag(&f.tag)).then_some(OfferedFile { name, ..f })
    });
    checked.collect()
}

impl Inner {
    /// What keeps files from going to or coming from the device at `peer` on this network.
    pub(super) fn device_files_hold(&self, kind: TransferKind, peer: Option<Ipv4Addr>) -> Hold {
        let hold = self.transfer_hold(kind);
        let over_hotspot = hold != Hold::None && self.settings.borrow().local_over_hotspot;
        if over_hotspot && peer.is_some_and(|ip| self.platform.on_hotspot(ip)) {
            return Hold::None;
        }
        hold
    }
}

impl DownloadService {
    pub(super) fn device(&self, id: &str) -> Option<Device> {
        self.devices().into_iter().find(|d| d.id == id)
    }

    /// Offers files to a paired device, which fetches them once they are accepted there. All of them or none. Reads
    /// their sizes from the disk.
    pub fn send_files(&self, device: &str, files: Vec<ShareFile>) -> Result<i64, RefusedFiles> {
        let device = self.device(device).ok_or(RefusedFiles::Device)?;
        if device.files == Some(false) {
            return Err(RefusedFiles::Old);
        }
        if files.len() > MAX_FILES {
            return Err(RefusedFiles::TooMany);
        }
        let store = |e| {
            self.sent_failed(&e);
            RefusedFiles::Store
        };
        let sent = self.inner.db.sent();
        if sent.queued(&device.id).map_err(store)?.len() >= MAX_QUEUED {
            return Err(RefusedFiles::Full);
        }
        let mut total = 0_u64;
        let mut rows = Vec::with_capacity(files.len());
        for (file, no) in files.into_iter().zip(0..) {
            let shared = self.inner.open_to_send(&file.place);
            let read = shared.ok().and_then(|shared| {
                total = total.checked_add(shared.size())?;
                Some((shared.size(), shared.tag().to_owned()))
            });
            let Some((size, tag)) = read else {
                return Err(RefusedFiles::Unreadable(file.name));
            };
            rows.push(SentFile {
                no,
                name: file.name,
                size,
                tag,
                place: file.place,
                state: FileState::Waiting,
                done: 0,
                error: None,
            });
        }
        let title = rows.first().map(|f| f.name.clone());
        let now = now_ms();
        let request = SentRequest {
            id: 0,
            uid: to_hex(&super::pair::random().map_err(|_| RefusedFiles::Store)?),
            device_id: device.id,
            device_name: device.name,
            created_at: now,
            title: title.ok_or_else(|| RefusedFiles::Unreadable(String::new()))?,
            items: u32::try_from(rows.len()).unwrap_or(u32::MAX),
            state: SentState::Queued,
            tries: 0,
            next_try: Some(now),
            error: None,
            offer: None,
        };
        let id = sent.insert_offer(&request, &rows).map_err(store)?;
        self.devices_changed();
        self.inner.devices.wake.notify_one();
        Ok(id)
    }

    /// The files of finished downloads; one that isn't whole, or is a torrent with a folder, can't be read.
    pub fn shareable(&self, ids: &[DownloadId]) -> Result<Vec<ShareFile>, RefusedFiles> {
        let downloads = ids.iter().filter_map(|id| self.download(*id));
        let files = downloads.map(|d| {
            let whole = matches!(d.status, Status::Completed | Status::Seeding);
            let place = d.file_ref.filter(|p| whole && self.inner.open_to_send(p).is_ok());
            let Some(place) = place else {
                return Err(RefusedFiles::Unreadable(d.file_name));
            };
            let path = std::path::Path::new(&place);
            let own = path.is_absolute().then(|| path.file_name()).flatten();
            let name = own.map_or(d.file_name, |n| n.to_string_lossy().into_owned());
            Ok(ShareFile { place, name })
        });
        files.collect()
    }

    /// The files of something sent, in the order they were chosen, as far as they are now.
    pub fn sent_files(&self, id: i64) -> Vec<SentFile> {
        let sent = self.sent().into_iter().find(|s| s.id == id);
        sent.map_or_default(|s| {
            let mut files = self.files_of(&s.uid);
            self.add_flow(&s.uid, &mut files);
            files
        })
    }

    pub(super) fn files_of(&self, uid: &str) -> Vec<SentFile> {
        self.inner.db.sent().files(uid).unwrap_or_else(|e| {
            self.sent_failed(&e);
            Vec::new()
        })
    }

    pub(super) fn places(&self, uid: &str) -> Vec<String> {
        self.files_of(uid).into_iter().map(|f| f.place).collect()
    }

    /// Takes offered files back; what is already there stays there. False when they were all sent.
    pub fn stop_sent(&self, id: i64) -> bool {
        let sent = self.sent().into_iter().find(|s| s.id == id && s.offer.is_some());
        sent.is_some_and(|s| self.end_offer(&s.uid, SentState::Stopped, None))
    }

    /// Holds the files of an accepted offer back until [`Self::resume_sent`]; the device waits meanwhile.
    pub fn pause_sent(&self, id: i64) -> bool {
        let paused = self.hold_sent(id, true);
        if paused {
            self.recheck_files();
        }
        paused
    }

    /// Lets the files go again and greets the device, which then asks for them at once.
    pub fn resume_sent(&self, id: i64) -> bool {
        let resumed = self.hold_sent(id, false);
        let device = self.sent().into_iter().find(|s| s.id == id).map(|s| s.device_id);
        if resumed && let Some(device) = device {
            lock(&self.inner.devices.greet).insert(device, true);
            self.inner.devices.wake.notify_one();
        }
        resumed
    }

    fn hold_sent(&self, id: i64, on: bool) -> bool {
        let changed = self.inner.db.sent().set_on_hold(id, on, now_ms());
        let changed = changed.unwrap_or_else(|e| {
            self.sent_failed(&e);
            false
        });
        if changed {
            self.devices_changed();
        }
        changed
    }

    pub(crate) fn pause_all_sent(&self) {
        for sent in self.sent().iter().filter(|s| s.state == SentState::Accepted) {
            self.pause_sent(sent.id);
        }
    }

    pub(crate) fn resume_all_sent(&self) {
        for sent in self.sent().iter().filter(|s| s.offer.is_some_and(|o| o.on_hold)) {
            self.resume_sent(sent.id);
        }
    }

    /// Takes sent files out of the list, ending what isn't over. The files themselves are never touched.
    pub fn remove_sent(&self, ids: &[i64]) {
        let sent = self.sent();
        for sent in sent.iter().filter(|s| s.offer.is_some() && ids.contains(&s.id)) {
            let places = self.places(&sent.uid);
            self.cancel_sent(sent.id);
            if let Err(e) = self.inner.db.sent().hide(sent.id, now_ms()) {
                self.sent_failed(&e);
            }
            self.release_files(places.iter().map(String::as_str));
        }
        self.inner.devices.wake.notify_one();
        self.devices_changed();
    }

    /// Ends an offer that isn't over and has its device told.
    pub(super) fn end_offer(&self, uid: &str, state: SentState, error: Option<&str>) -> bool {
        let ended = self.inner.db.sent().end(uid, state, error, now_ms());
        let ended = ended.unwrap_or_else(|e| {
            self.sent_failed(&e);
            false
        });
        if ended {
            let places = self.places(uid);
            self.release_files(places.iter().map(String::as_str));
            self.recheck_files();
            self.inner.devices.wake.notify_one();
            self.devices_changed();
        }
        ended
    }

    /// Whether the rule of this network keeps files from going to a device.
    pub fn sending_held(&self, device: &str) -> bool {
        let ip = self.device(device).and_then(|d| Some(*d.address?.ip()));
        self.inner.device_files_hold(TransferKind::Send, ip) != Hold::None
    }

    /// Offers the files of something sent once more, without those that arrived; the earlier offer ends.
    pub fn send_again(&self, id: i64) -> Result<i64, RefusedFiles> {
        let sent = self.sent().into_iter().find(|s| s.id == id);
        let sent = sent.ok_or(RefusedFiles::Device)?;
        let files = self.sent_files(id).into_iter();
        let files = files.filter(|f| f.state != FileState::Done).map(|f| ShareFile {
            place: f.place,
            name: f.name,
        });
        let again = self.send_files(&sent.device_id, files.collect())?;
        self.end_offer(&sent.uid, SentState::Stopped, None);
        Ok(again)
    }

    /// Whether files of an offer that is over have to be picked again, as they were kept open and no longer are.
    pub fn must_pick(&self, sent: &SentRequest) -> bool {
        let over = sent.offer.is_some_and(|o| o.failed) || sent.state == SentState::Failed;
        let mut files = if over && sent.offer.is_some() {
            self.files_of(&sent.uid)
        } else {
            Vec::new()
        };
        files.retain(|f| f.state != FileState::Done);
        files.iter().any(|f| self.inner.was_held(&f.place))
    }

    /// The files kept open for offers are gone after a restart; an offer with nothing else left ends.
    pub(super) fn lose_held(&self) {
        let open = |s: &SentRequest| matches!(s.state, SentState::Queued | SentState::Delivered | SentState::Accepted);
        for sent in self.sent().iter().filter(|s| s.offer.is_some() && open(s)) {
            let mut files = self.files_of(&sent.uid);
            files.retain(|f| !f.state.is_final());
            let (lost, left): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| self.inner.was_held(&f.place));
            for file in &lost {
                self.note_file(&sent.uid, file.no, FileState::Lost, Some("reselect"));
            }
            if !lost.is_empty() && left.is_empty() {
                self.end_offer(&sent.uid, SentState::Failed, Some("reselect"));
            }
        }
    }

    /// Whether files are offered to a device that hasn't fetched them all.
    pub fn offers_open(&self) -> bool {
        self.inner.db.sent().offers_open().unwrap_or_else(|e| {
            self.sent_failed(&e);
            false
        })
    }

    /// The offers that ended without the device knowing.
    pub(super) fn due_ends(&self, device: &str) -> Vec<String> {
        self.inner.db.sent().ended(device).unwrap_or_else(|e| {
            self.sent_failed(&e);
            Vec::new()
        })
    }

    pub(super) fn ends_told(&self, device: &str, uids: &[String]) {
        if !uids.is_empty()
            && let Err(e) = self.inner.db.sent().end_told(device, uids)
        {
            self.sent_failed(&e);
        }
    }

    /// Whether this device can connect to the other one, which files are fetched through. Any answer will do.
    pub(super) async fn reaches(&self, id: &str) -> bool {
        let (Some(me), Some(address)) = (self.known_key(), self.device(id).and_then(|d| d.address)) else {
            return false;
        };
        client::send(&me, address, Some(id), HELLO, None, REACH).await.is_ok()
    }

    pub(super) async fn deliver_offer(&self, device: &Device, row: &SentRequest) -> Result<(), WriteError> {
        if device.files != Some(true) {
            let told = self.write(device, self.hello(), true).await?;
            if !told.takes_files() {
                self.settle_sent(device, &row.uid, SentState::Failed, Some("old"));
                return Ok(());
            }
        }
        let port = self.ensure_receiver().await;
        let port = port.ok_or_else(|| WriteError::Refused("port".into()))?;
        // It may have been found at another address, and the offer taken back meanwhile.
        let Some(device) = self.device(&device.id) else {
            return Ok(());
        };
        let sent = self.inner.db.sent();
        if !matches!(sent.offered(&device.id, &row.uid), Ok(Some((_, SentState::Queued)))) {
            return Ok(());
        }
        let files = self.files_of(&row.uid).into_iter().map(|f| OfferedFile {
            no: f.no,
            name: f.name,
            size: f.size,
            tag: f.tag,
        });
        let note = Note::Offer {
            uid: row.uid.clone(),
            port,
            files: files.collect(),
        };
        let told = self.write(&device, note, true).await?;
        self.touch_offer(&row.uid);
        // The person there may have answered before this answer came.
        let now = self.inner.db.sent().offered(&device.id, &row.uid);
        if !matches!(now, Ok(Some((_, SentState::Queued)))) {
            return Ok(());
        }
        let blocked = (told.reachable == Some(false)).then_some("blocked");
        self.settle_sent(&device, &row.uid, told_state(&told), blocked);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(no: u32, name: &str, size: u64, tag: &str) -> OfferedFile {
        OfferedFile {
            no,
            name: name.into(),
            size,
            tag: tag.into(),
        }
    }

    #[test]
    fn a_name_from_another_device_is_one_plain_part_of_a_path() {
        for (name, clean) in [
            ("Report 1.pdf", "Report 1.pdf"),
            (r"..\a", "_a"),
            ("../../etc/passwd", "_.._etc_passwd"),
            (r"C:\x.txt", "C__x.txt"),
            ("CON.txt", "_CON.txt"),
            ("a\u{202E}gpj.exe", "agpj.exe"),
            ("a\u{200B}b.txt", "ab.txt"),
            ("a\nb.txt", "a b.txt"),
            ("name. . .", "name"),
            ("\u{200B}", "file"),
            ("..", "file"),
            ("", "file"),
        ] {
            assert_eq!(clean_name(name), clean, "{name:?}");
        }
        let long = clean_name(&format!("{}.iso", "a".repeat(300)));
        assert_eq!((long.len(), long.ends_with("a.iso")), (files::MAX_NAME_BYTES, true));
        let endless = clean_name(&format!("a.{}", "b".repeat(300)));
        assert_eq!(endless.len(), files::MAX_NAME_BYTES);
    }

    #[test]
    fn an_offer_that_cant_be_right_is_refused() {
        const TAG: &str = "\"1a-2b\"";
        let good = offered(0, "a.txt", 5, TAG);
        assert_eq!(checked_files(vec![good.clone()]), Some(vec![good.clone()]));
        assert_eq!(checked_files(Vec::new()), None);
        let many = |n: u32| (0..n).map(|no| offered(no, "a", 1, TAG)).collect();
        assert_eq!(checked_files(many(100)).map(|f| f.len()), Some(100));
        assert_eq!(checked_files(many(101)), None);
        for second in [
            offered(0, "b", 1, TAG),
            offered(2, "b", 1, TAG),
            offered(1, "b", u64::MAX, TAG),
            offered(1, "b", i64::MAX.unsigned_abs(), TAG),
        ] {
            assert_eq!(checked_files(vec![good.clone(), second]), None);
        }
        for tag in [
            "",
            "1-1",
            "W/\"1-1\"",
            "\"1\"",
            "\"-1\"",
            "\"1-\"",
            "\"1-1-1\"",
            "\"A-1\"",
            "\"1-1\"\r\nX: 1",
            "\"1-1\r\nX: 1\"",
            "\"12345678123456781-1\"",
        ] {
            assert_eq!(checked_files(vec![offered(0, "a", 1, tag)]), None, "{tag:?}");
        }
    }
}
