//! What becomes of the files a device offered: the receiver tells how far each one is, and the sender keeps it.

use std::sync::Arc;

use saganak_domain::download::{Download, DownloadId, ErrorKind, Status};
use saganak_domain::requests::{FileState, ReceivedFile, RequestKind, RequestState, SentState};
use saganak_engine::now_ms;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;

use super::book::Device;
use super::is_uid;
use super::messages::sender_key;
use crate::events::ServiceEvent;
use crate::service::{DownloadService, Inner};

/// Why files are no longer offered, from the failure of their download; `None` when nothing more is known.
pub fn offer_ended_text(d: &Download) -> Option<String> {
    let failure = d.failure.as_ref().filter(|f| f.kind == ErrorKind::OfferEnded)?;
    let key = match failure.message.as_deref()? {
        "stopped" => "offer_stopped",
        "changed" => "offer_changed",
        "gone" => "offer_gone",
        "unpaired" => "offer_unpaired",
        _ => return None,
    };
    Some(saganak_i18n::texts().get(key, &[]))
}

/// The most news one message carries.
const MAX_NEWS: usize = 1000;

/// How far a file is, by the numbers its sender gave.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FileNews {
    uid: String,
    no: u32,
    state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl From<&ReceivedFile> for FileNews {
    fn from(f: &ReceivedFile) -> Self {
        Self {
            uid: f.uid.clone(),
            no: f.no,
            state: f.state.as_str().to_owned(),
            error: f.error.clone(),
        }
    }
}

/// How far the file is, and why it failed. One the sender ended itself is lost, which needn't be told.
fn state_of(d: Option<&Download>) -> (FileState, Option<&'static str>) {
    let Some(d) = d else {
        return (FileState::Cancelled, None);
    };
    match d.status {
        Status::Completed => (FileState::Done, None),
        Status::Paused | Status::Scheduled => (FileState::Paused, None),
        Status::Failed => match d.failure.as_ref().map(|f| f.kind) {
            Some(ErrorKind::OfferEnded) => (FileState::Lost, None),
            Some(ErrorKind::Storage) => (FileState::Failed, Some("storage")),
            _ => (FileState::Failed, Some("other")),
        },
        _ => (FileState::Running, None),
    }
}

impl Inner {
    /// Notes how far a file from a device is, for its sender.
    fn follow(&self, file: &ReceivedFile) {
        if file.state.is_final() {
            return;
        }
        let (state, error) = state_of(self.repo.get(file.download).as_ref());
        let tell = state != FileState::Lost;
        match self.db.received().set(file, state, error, tell, now_ms()) {
            Ok(true) if tell => self.devices.wake.notify_one(),
            Ok(_) => {}
            Err(e) => self.received_failed(&e),
        }
    }

    pub(super) fn follow_download(&self, id: DownloadId) {
        match self.db.received().of_download(id) {
            Ok(Some(file)) => self.follow(&file),
            Ok(None) => {}
            Err(e) => self.received_failed(&e),
        }
    }

    fn follow_all(&self) {
        match self.db.received().all_open() {
            Ok(files) => {
                for file in &files {
                    self.follow(file);
                }
            }
            Err(e) => self.received_failed(&e),
        }
    }
}

impl DownloadService {
    pub(crate) fn watch_received(&self) {
        if self.inner.devices.file.is_none() {
            return;
        }
        let service = self.downgrade();
        let mut events = self.subscribe();
        self.inner.follow_all();
        tokio::spawn(async move {
            loop {
                let event = events.recv().await;
                let Some(service) = service.upgrade() else { return };
                match event {
                    Ok(ServiceEvent::Changed(d)) if d.from_device() => service.inner.follow_download(d.id),
                    Ok(ServiceEvent::Removed(ids)) => {
                        for id in ids {
                            service.inner.follow_download(id);
                        }
                    }
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => service.inner.follow_all(),
                    Err(RecvError::Closed) => return,
                }
            }
        });
    }

    /// What the device is still to be told about its files.
    pub(super) fn due_news(&self, device: &str) -> Vec<ReceivedFile> {
        self.inner.db.received().due(device, MAX_NEWS).unwrap_or_else(|e| {
            self.inner.received_failed(&e);
            Vec::new()
        })
    }

    pub(super) fn news_told(&self, news: &[ReceivedFile]) {
        if !news.is_empty()
            && let Err(e) = self.inner.db.received().told(news)
        {
            self.inner.received_failed(&e);
        }
    }

    /// Whether the device is still to be told something about files, in either direction.
    pub(super) fn has_news(&self, device: &str) -> bool {
        !self.due_ends(device).is_empty() || !self.due_news(device).is_empty()
    }

    /// Notes what the device told about files offered to it. Only its own offers are looked at.
    pub(super) fn take_news(&self, device: &Device, news: &[FileNews]) {
        let mut offers: Vec<&str> = Vec::new();
        for n in news.iter().take(MAX_NEWS).filter(|n| is_uid(&n.uid)) {
            let Ok(state) = n.state.parse::<FileState>() else {
                continue;
            };
            if matches!(state, FileState::Waiting | FileState::Lost) {
                continue;
            }
            if !offers.contains(&n.uid.as_str()) {
                if !self.is_open(&device.id, &n.uid) {
                    continue;
                }
                offers.push(&n.uid);
            }
            let error = match n.error.as_deref() {
                Some("storage") => Some("storage"),
                Some(_) => Some("other"),
                None => None,
            };
            self.note_file(&n.uid, n.no, state, error);
        }
        for uid in offers {
            self.settle_sent(device, uid, SentState::Accepted, None);
            self.touch_offer(uid);
            self.finish_offer(&device.id, uid);
        }
    }

    /// Whether the files of this offer to the device may still be fetched.
    fn is_open(&self, device: &str, uid: &str) -> bool {
        let state = self.inner.db.sent().offered(device, uid).unwrap_or_else(|e| {
            self.sent_failed(&e);
            None
        });
        state.is_some_and(|(_, state)| matches!(state, SentState::Queued | SentState::Delivered | SentState::Accepted))
    }

    pub(super) fn touch_offer(&self, uid: &str) {
        if let Err(e) = self.inner.db.sent().touch(uid, now_ms()) {
            self.sent_failed(&e);
        }
    }

    /// Ends an offer once nothing more can become of any of its files.
    pub(super) fn finish_offer(&self, device: &str, uid: &str) {
        let files = self.files_of(uid);
        if files.is_empty() || files.iter().any(|f| !f.state.is_final()) {
            return;
        }
        if let Some(lost) = files.iter().find(|f| f.state == FileState::Lost) {
            self.end_offer(uid, SentState::Failed, lost.error.as_deref().or(Some("gone")));
            return;
        }
        let ended = if files.iter().all(|f| f.state == FileState::Cancelled) {
            self.end_offer(uid, SentState::Failed, Some("cancelled"))
        } else {
            self.end_offer(uid, SentState::Done, None)
        };
        if ended {
            // It was the device that said so.
            self.ends_told(device, &[uid.to_owned()]);
        }
    }

    /// The device took back what it offered: requests end, and so do unfinished downloads.
    pub(super) fn take_ended(&self, device: &Device, uids: &[String]) {
        if uids.is_empty() {
            return;
        }
        for uid in uids.iter().filter(|u| is_uid(u)) {
            self.withdraw_request(&sender_key(&device.id), uid);
        }
        let mut files = self.open_files(&device.id);
        files.retain(|f| uids.contains(&f.uid));
        self.end_downloads(files, "stopped");
    }

    fn open_files(&self, device: &str) -> Vec<ReceivedFile> {
        self.inner.db.received().of_device(device).unwrap_or_else(|e| {
            self.inner.received_failed(&e);
            Vec::new()
        })
    }

    /// Fails downloads whose files are no longer offered; what arrived of them stays.
    fn end_downloads(&self, files: Vec<ReceivedFile>, reason: &'static str) {
        if files.is_empty() {
            return;
        }
        let goes_on = |d: &Download| {
            d.status != Status::Completed && d.failure.as_ref().map(|f| f.kind) != Some(ErrorKind::OfferEnded)
        };
        let inner = Arc::clone(&self.inner);
        self.inner.devices.rt.spawn(async move {
            for file in files {
                let id = file.download;
                if inner.repo.with(id, goes_on) != Some(true) {
                    continue;
                }
                let lost = inner.db.received().set(&file, FileState::Lost, None, false, now_ms());
                if let Err(e) = lost {
                    inner.received_failed(&e);
                }
                inner.stop_and_wait(id).await;
                if let Some(d) = inner.repo.get(id).filter(goes_on) {
                    inner.fail(None, &d, ErrorKind::OfferEnded, Some(reason));
                }
            }
        });
    }

    /// Ends everything about files that goes on with a device that was removed.
    pub(super) fn part_from(&self, device: &Device) {
        for sent in self.sent() {
            let open = matches!(sent.state, SentState::Delivered | SentState::Accepted);
            if sent.device_id == device.id && sent.offer.is_some() && open {
                self.settle_sent(device, &sent.uid, SentState::Failed, Some("unpaired"));
            }
        }
        let key = sender_key(&device.id);
        for r in self.requests() {
            let waits = r.state == RequestState::Waiting && r.kind == RequestKind::Files && r.sender.key == key;
            if let Some(uid) = r.uid.filter(|_| waits) {
                self.withdraw_request(&key, &uid);
            }
        }
        self.end_downloads(self.open_files(&device.id), "unpaired");
        if let Err(e) = self.inner.db.received().remove_device(&device.id) {
            self.inner.received_failed(&e);
        }
    }
}
