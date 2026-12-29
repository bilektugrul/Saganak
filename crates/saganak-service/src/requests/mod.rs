//! Download requests from the browser extension, the network and other devices. They are kept until the person answers
//! them, and nothing is fetched for them before that.

mod accept;
mod intake;

pub use accept::{AcceptHow, AcceptQueue, Accepted};
pub(crate) use intake::clean_text;

use std::sync::Arc;
use std::time::{Duration, Instant};

use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::requests::{IncomingRequest, RequestId, RequestKind, RequestState, Sender, SenderKind};
use saganak_engine::now_ms;
use saganak_ipc::AddMessage;
use saganak_store::NewRequest;
use serde::{Deserialize, Serialize};

use crate::events::ServiceEvent;
use crate::service::{DownloadService, Inner, lock};

const DAY_MS: i64 = 86_400_000;
/// How long a request waits for an answer.
const WAIT_MS: i64 = 7 * DAY_MS;
/// How long a rejected request can be brought back.
pub const UNDO_MS: i64 = 10 * 60_000;
const HISTORY_MS: i64 = 7 * DAY_MS;
/// Longer than another device keeps sending the same request.
const DEVICE_HISTORY_MS: i64 = 8 * DAY_MS;
const TELL_EVERY: Duration = Duration::from_secs(10);
const MAX_HISTORY: usize = 100;
const MAX_WAITING_EACH: usize = 100;
const MAX_WAITING: usize = 300;
const MAX_NAME: usize = 60;

/// A file another device offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferedFile {
    pub no: u32,
    pub name: String,
    pub size: u64,
    /// Its `ETag`, quotes included.
    pub tag: String,
}

/// Files the sender gives itself, by the number it gave the request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub uid: String,
    pub files: Vec<OfferedFile>,
}

/// What a request carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestPayload {
    pub add: AddMessage,
    /// The page to download from, when the sender asked for the page rather than its links.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Open the page with its part picker.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub clip: bool,
    /// Files instead of links.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offer: Option<Offer>,
}

impl RequestPayload {
    pub(crate) fn title_and_count(&self) -> (String, u32) {
        let s = intake::summary(self, SENDING);
        (s.title, s.items)
    }

    /// The names of its first `max` links or files, for a request with several.
    pub fn names(&self, max: usize) -> Vec<String> {
        if let Some(offer) = &self.offer {
            return offer.files.iter().take(max).map(|f| f.name.clone()).collect();
        }
        self.add.items.iter().take(max).map(intake::shown_name).collect()
    }
}

/// What a device sends is sorted further where it arrives, by the settings there.
const SENDING: intake::Rules = intake::Rules {
    torrents: true,
    as_files: true,
};

/// What links to send to another device become there: one request per torrent and per video page, and one for the rest.
pub(crate) fn sent_parts(add: AddMessage) -> Vec<AddMessage> {
    let whole = RequestPayload {
        add,
        ..RequestPayload::default()
    };
    intake::parts(whole, SENDING).into_iter().map(|p| p.add).collect()
}

/// Why nothing was kept; the text is what the sender gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RefusedRequest {
    /// Nothing in it can be downloaded.
    #[error("items")]
    Items,
    #[error("full")]
    Full,
    #[error("store")]
    Store,
    /// Not a paired device.
    #[error("device")]
    Device,
}

struct Received {
    ids: Vec<RequestId>,
    /// The sender's number was seen before, so nothing changed.
    known: bool,
}

struct Fresh {
    request: IncomingRequest,
    link_key: String,
    text: String,
}

struct Sorted {
    /// Those that already wait: the request, its new content and whether it has cookies.
    again: Vec<(RequestId, String, bool)>,
    new: Vec<Fresh>,
}

#[cfg(feature = "torrent")]
fn decoded(file: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(file).ok()
}

/// When the request is next due for something: its end while it waits, its removal once answered.
fn due(r: &IncomingRequest) -> i64 {
    match (r.state, r.sender.kind) {
        (RequestState::Waiting, _) => r.received_at + WAIT_MS,
        (_, SenderKind::Device) => r.answered_at.unwrap_or(r.received_at) + DEVICE_HISTORY_MS,
        _ => r.answered_at.unwrap_or(r.received_at) + HISTORY_MS,
    }
}

fn part_uid(uid: &str, part: usize) -> String {
    if part == 0 {
        uid.to_owned()
    } else {
        format!("{uid}#{part}")
    }
}

impl DownloadService {
    /// Keeps what was sent until the person answers. Nothing is fetched. Returns the requests it became.
    pub fn receive_request(
        &self,
        sender: Sender,
        uid: Option<&str>,
        payload: RequestPayload,
    ) -> Result<Vec<RequestId>, RefusedRequest> {
        let Received { ids, known } = self.inner.receive_request(sender, uid, payload)?;
        self.inner.requests_due.notify_one();
        if !known {
            let settings = self.inner.settings();
            let at_once = |r: &IncomingRequest| {
                if r.kind == RequestKind::Files {
                    settings.accept_files
                } else {
                    settings.accept_requests && !r.choose && !r.local()
                }
            };
            let plain: Vec<RequestId> = ids
                .iter()
                .copied()
                .filter(|id| self.request(*id).as_ref().is_some_and(at_once))
                .collect();
            if !plain.is_empty() {
                self.accept_requests(&plain, &AcceptHow::default());
            }
            self.tell_request(&ids);
        }
        Ok(ids)
    }

    /// Notifies of what another device sent, not too often; the browser extension's requests open the page instead.
    fn tell_request(&self, ids: &[RequestId]) {
        let list = lock(&self.inner.requests).clone();
        let waiting: Vec<&IncomingRequest> = list.iter().filter(|r| r.state == RequestState::Waiting).collect();
        let Some(request) = waiting
            .iter()
            .find(|r| ids.contains(&r.id) && r.sender.kind != SenderKind::Extension)
        else {
            return;
        };
        let now = Instant::now();
        let earlier = lock(&self.inner.request_told).filter(|t| now.saturating_duration_since(*t) < TELL_EVERY);
        if earlier.is_none() {
            *lock(&self.inner.request_told) = Some(now);
            self.inner.notifier.request_waiting(request, waiting.len());
        }
    }

    /// The waiting and the answered requests, newest first.
    pub fn requests(&self) -> Vec<IncomingRequest> {
        let now = now_ms();
        let overdue = lock(&self.inner.requests)
            .iter()
            .any(|r| r.state == RequestState::Waiting && due(r) <= now);
        if overdue {
            self.inner.tidy_requests(now);
        }
        lock(&self.inner.requests).clone()
    }

    pub fn request(&self, id: RequestId) -> Option<IncomingRequest> {
        lock(&self.inner.requests).iter().find(|r| r.id == id).cloned()
    }

    /// The ones of `ids` that weren't answered yet.
    pub fn still_waiting(&self, mut ids: Vec<RequestId>) -> Vec<RequestId> {
        let list = lock(&self.inner.requests);
        ids.retain(|id| list.iter().any(|r| r.id == *id && r.state == RequestState::Waiting));
        ids
    }

    pub fn request_payload(&self, id: RequestId) -> Option<RequestPayload> {
        self.inner.request_payload(id)
    }

    /// What a waiting request carries, for the add window. A torrent file in it is ready when its magnet is looked up.
    pub fn open_request(&self, id: RequestId) -> Option<RequestPayload> {
        if self.still_waiting(vec![id]).is_empty() {
            return None;
        }
        let payload = self.request_payload(id)?;
        #[cfg(feature = "torrent")]
        for item in &payload.add.items {
            if let Some(file) = item.torrent.as_deref().and_then(decoded)
                && let Ok(p) = self.preview_torrent(&file)
            {
                self.inner.remember_torrent(p.meta.hash.key(), Arc::new(file));
            }
        }
        Some(payload)
    }

    /// Makes the magnets of the torrent files that came along from the files, so that a request can't show one torrent
    /// and add another; `None` when a file can't be read.
    #[cfg(feature = "torrent")]
    pub(crate) fn with_magnets(&self, mut add: AddMessage) -> Option<AddMessage> {
        for item in &mut add.items {
            if let Some(file) = &item.torrent {
                item.url = self.preview_torrent(&decoded(file)?).ok()?.magnet;
            }
        }
        Some(add)
    }

    /// Rejects the ones still waiting and returns how many there were.
    pub fn reject_requests(&self, ids: &[RequestId]) -> usize {
        let inner = &self.inner;
        let mut list = lock(&inner.requests);
        let mut rejected = 0;
        for id in ids {
            if inner.answer_request(*id, RequestState::Waiting, RequestState::Rejected) {
                rejected += 1;
                if let Some(r) = list.iter().find(|r| r.id == *id) {
                    inner.say_request("log_request_rejected", &[&r.title]);
                }
            }
        }
        if rejected > 0 {
            inner.reload_requests(&mut list);
            inner.requests_due.notify_one();
        }
        rejected
    }

    /// Lets a rejected or expired request wait again, as long as it is still known what it carried.
    pub fn restore_request(&self, id: RequestId) -> bool {
        let inner = &self.inner;
        let mut list = lock(&inner.requests);
        let Some(r) = list.iter().find(|r| r.id == id).cloned() else {
            return false;
        };
        let Some(payload) = inner.request_text(id) else {
            return false;
        };
        if !matches!(r.state, RequestState::Rejected | RequestState::Expired)
            || !inner.answer_request(id, r.state, RequestState::Waiting)
        {
            return false;
        }
        let now = now_ms();
        if r.received_at + WAIT_MS <= now
            && let Err(e) = inner.db.requests().refresh(id, &payload, r.cookies, now)
        {
            inner.requests_failed(&e);
        }
        inner.reload_requests(&mut list);
        inner.requests_due.notify_one();
        true
    }

    /// Ends a waiting request whose sender took it back; it can't be brought back either.
    pub(crate) fn withdraw_request(&self, sender_key: &str, uid: &str) {
        let inner = &self.inner;
        let mut list = lock(&inner.requests);
        let Ok(Some(id)) = inner.db.requests().by_uid(sender_key, uid) else {
            return;
        };
        if inner.answer_request(id, RequestState::Waiting, RequestState::Expired) {
            if let Err(e) = inner.db.requests().wipe(id) {
                inner.requests_failed(&e);
            }
            inner.reload_requests(&mut list);
            inner.requests_due.notify_one();
        }
    }

    /// Marks a request the add window took as accepted.
    pub fn finish_request(&self, id: RequestId) -> bool {
        let inner = &self.inner;
        let mut list = lock(&inner.requests);
        let done = inner.answer_request(id, RequestState::Waiting, RequestState::Accepted);
        if done {
            if let Err(e) = inner.db.requests().wipe(id) {
                inner.requests_failed(&e);
            }
            inner.reload_requests(&mut list);
        }
        done
    }
}

impl Inner {
    fn receive_request(
        &self,
        mut sender: Sender,
        uid: Option<&str>,
        payload: RequestPayload,
    ) -> Result<Received, RefusedRequest> {
        sender.name = intake::clean_text(&sender.name, MAX_NAME);
        let now = now_ms();
        self.tidy_requests(now);
        let mut list = lock(&self.requests);
        if let Some(uid) = uid {
            let known = self.known_parts(&sender.key, uid)?;
            if !known.is_empty() {
                return Ok(Received {
                    ids: known,
                    known: true,
                });
            }
        }
        let settings = self.settings();
        let rules = intake::Rules {
            torrents: cfg!(feature = "torrent") && settings.torrent_enabled,
            as_files: settings.torrent_links_as_files,
        };
        let parts = intake::parts(payload, rules);
        if parts.is_empty() {
            return Err(RefusedRequest::Items);
        }
        let Sorted { again, new } = self.sort_parts(&parts, &sender, uid, rules, now)?;
        let waiting = || list.iter().filter(|r| r.state == RequestState::Waiting);
        if !new.is_empty()
            && (waiting().count() + new.len() > MAX_WAITING
                || waiting().filter(|r| r.sender.key == sender.key).count() + new.len() > MAX_WAITING_EACH)
        {
            return Err(RefusedRequest::Full);
        }
        let mut ids = Vec::new();
        for (id, text, cookies) in again {
            self.db
                .requests()
                .refresh(id, &text, cookies, now)
                .map_err(|e| self.requests_failed(&e))?;
            ids.push(id);
        }
        let rows: Vec<NewRequest<'_>> = new
            .iter()
            .map(|n| NewRequest {
                request: &n.request,
                link_key: &n.link_key,
                payload: &n.text,
            })
            .collect();
        ids.extend(
            self.db
                .requests()
                .insert_all(&rows)
                .map_err(|e| self.requests_failed(&e))?,
        );
        for Fresh { request: r, .. } in &new {
            self.say_request("log_request_received", &[&r.sender.name, &r.items, &r.hosts]);
        }
        self.reload_requests(&mut list);
        Ok(Received { ids, known: false })
    }

    /// Tells the parts that already wait from the new ones.
    fn sort_parts(
        &self,
        parts: &[RequestPayload],
        sender: &Sender,
        uid: Option<&str>,
        rules: intake::Rules,
        now: i64,
    ) -> Result<Sorted, RefusedRequest> {
        let mut again: Vec<(RequestId, String, bool)> = Vec::new();
        let mut new: Vec<Fresh> = Vec::new();
        for part in parts {
            let link_key = intake::link_key(part);
            if new.iter().any(|n| n.link_key == link_key) {
                continue;
            }
            let text = serde_json::to_string(part).map_err(|_| RefusedRequest::Store)?;
            let s = intake::summary(part, rules);
            // Each request of a device is answered to it by its number.
            let waiting = if sender.kind == SenderKind::Device {
                None
            } else {
                self.db
                    .requests()
                    .waiting_with(&sender.key, &link_key)
                    .map_err(|e| self.requests_failed(&e))?
            };
            if let Some(id) = waiting {
                again.push((id, text, s.cookies));
                continue;
            }
            let request = IncomingRequest {
                id: RequestId(0),
                sender: sender.clone(),
                uid: uid.map(|u| part_uid(u, new.len())),
                received_at: now,
                answered_at: None,
                state: RequestState::Waiting,
                kind: s.kind,
                title: s.title,
                hosts: s.hosts,
                items: s.items,
                cookies: s.cookies,
                choose: s.choose,
            };
            new.push(Fresh {
                request,
                link_key,
                text,
            });
        }
        Ok(Sorted { again, new })
    }

    /// The requests a sender's number was already given to.
    fn known_parts(&self, sender_key: &str, uid: &str) -> Result<Vec<RequestId>, RefusedRequest> {
        let mut known = Vec::new();
        loop {
            let id = self
                .db
                .requests()
                .by_uid(sender_key, &part_uid(uid, known.len()))
                .map_err(|e| self.requests_failed(&e))?;
            match id {
                Some(id) => known.push(id),
                None => return Ok(known),
            }
        }
    }

    fn request_text(&self, id: RequestId) -> Option<String> {
        self.db
            .requests()
            .payload(id)
            .map_err(|e| self.requests_failed(&e))
            .ok()?
    }

    fn request_payload(&self, id: RequestId) -> Option<RequestPayload> {
        serde_json::from_str(&self.request_text(id)?).ok()
    }

    fn answer_request(&self, id: RequestId, from: RequestState, to: RequestState) -> bool {
        let at = (to != RequestState::Waiting).then(now_ms);
        self.db.requests().answer(id, from, to, at).unwrap_or_else(|e| {
            self.requests_failed(&e);
            false
        })
    }

    /// Reads the list again after a change; the caller holds it.
    fn reload_requests(&self, list: &mut Vec<IncomingRequest>) {
        match self.db.requests().all() {
            Ok(all) => *list = all,
            Err(e) => {
                self.requests_failed(&e);
            }
        }
        let _ = self.events.send(ServiceEvent::RequestsChanged);
        self.devices.answers_changed();
    }

    fn requests_failed(&self, e: &saganak_store::Error) -> RefusedRequest {
        self.log.log(
            LogLevel::Error,
            LogCategory::Storage,
            None,
            "Could not save a download request",
            Some(&e.to_string()),
        );
        RefusedRequest::Store
    }

    fn say_request(&self, key: &str, args: &[&dyn std::fmt::Display]) {
        self.log.say(LogLevel::Info, LogCategory::Queue, None, key, args, None);
    }

    /// Reads the saved requests; one that was being accepted when the app stopped waits again.
    pub(crate) fn load_requests(&self) {
        let mut list = lock(&self.requests);
        match self.db.requests().unwiped(RequestState::Accepted) {
            Ok(ids) => {
                for id in ids {
                    self.answer_request(id, RequestState::Accepted, RequestState::Waiting);
                }
            }
            Err(e) => {
                self.requests_failed(&e);
            }
        }
        self.reload_requests(&mut list);
    }

    /// Ends the requests that waited too long, forgets what rejected ones carried and drops old answers. Returns when
    /// it is next needed.
    fn tidy_requests(&self, now: i64) -> Option<i64> {
        let mut list = lock(&self.requests);
        let requests = self.db.requests();
        let mut changed = false;
        for r in list
            .iter()
            .filter(|r| r.state == RequestState::Waiting && due(r) <= now)
        {
            if let Some(mut payload) = self.request_payload(r.id) {
                intake::strip(&mut payload);
                let text = serde_json::to_string(&payload).unwrap_or_default();
                if let Err(e) = requests.set_payload(r.id, &text, false) {
                    self.requests_failed(&e);
                    continue;
                }
            }
            if self.answer_request(r.id, RequestState::Waiting, RequestState::Expired) {
                changed = true;
                self.say_request("log_request_expired", &[&r.title]);
            }
        }
        let mut next = self.forget_rejected(&list, now);
        let mut answered: Vec<&IncomingRequest> = list.iter().filter(|r| r.state != RequestState::Waiting).collect();
        answered.sort_by_key(|r| std::cmp::Reverse(r.answered_at));
        let extra = answered
            .iter()
            .filter(|r| r.sender.kind != SenderKind::Device)
            .skip(MAX_HISTORY);
        let mut old: Vec<RequestId> = extra.map(|r| r.id).collect();
        old.extend(answered.iter().filter(|r| due(r) <= now).map(|r| r.id));
        if !old.is_empty() {
            match requests.delete(&old) {
                Ok(()) => changed = true,
                Err(e) => {
                    self.requests_failed(&e);
                }
            }
        }
        if changed {
            self.reload_requests(&mut list);
        }
        for r in list.iter() {
            let at = due(r);
            next = Some(next.map_or(at, |n| n.min(at)));
        }
        next
    }

    /// Forgets what the requests rejected long enough ago carried; returns when the next one is due.
    fn forget_rejected(&self, list: &[IncomingRequest], now: i64) -> Option<i64> {
        let requests = self.db.requests();
        if !list.iter().any(|r| r.state == RequestState::Rejected) {
            return None;
        }
        let carrying = match requests.unwiped(RequestState::Rejected) {
            Ok(ids) => ids,
            Err(e) => {
                self.requests_failed(&e);
                return None;
            }
        };
        let mut next: Option<i64> = None;
        for r in list.iter().filter(|r| carrying.contains(&r.id)) {
            let at = r.answered_at.unwrap_or(0) + UNDO_MS;
            if at > now {
                next = Some(next.map_or(at, |n| n.min(at)));
            } else if let Err(e) = requests.wipe(r.id) {
                self.requests_failed(&e);
            }
        }
        next
    }

    pub(crate) fn watch_requests(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let changed = Arc::clone(&self.requests_due);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else { return };
                let now = now_ms();
                let next = inner.tidy_requests(now);
                drop(inner);
                let wait = next.map_or(DAY_MS, |at| (at - now).clamp(60_000, DAY_MS));
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_millis(wait.unsigned_abs())) => {}
                    () = changed.notified() => {}
                }
            }
        });
    }
}
