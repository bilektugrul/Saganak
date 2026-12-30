//! Sends downloads to paired devices and waits for the ones that can't be reached.

use std::sync::Arc;
use std::time::{Duration, Instant};

use saganak_domain::download::{Download, DownloadId};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::requests::{RequestState, SentRequest, SentState};
use saganak_engine::now_ms;
use saganak_ipc::{AddMessage, Item, ItemStream};
use tokio::task::JoinSet;

use super::book::Device;
use super::messages::{Letter, Note, Outcome, Told, VERSION};
use super::received::FileNews;
use super::{DAY_MS, MESSAGE, client, find, to_hex};
use crate::requests::{RefusedRequest, RequestPayload, sent_parts};
use crate::service::{DownloadService, lock};

/// How long something waits for its device.
const GIVE_UP_MS: i64 = 7 * DAY_MS;
/// How long an offer stays open while nobody asks for its files; a request waits a day less for its answer.
const OFFER_MS: i64 = 8 * DAY_MS;
/// How long sent links are kept, a little longer than the other device remembers its answers. Sent files stay until
/// they are removed.
const HISTORY_MS: i64 = 9 * DAY_MS;
const MAX_HISTORY: usize = 100;
pub(super) const MAX_QUEUED: usize = 100;
/// The most one message carries, with room for what goes along.
const MAX_LETTER: usize = 15 * 1024 * 1024;
/// How often a device that doesn't know yet what became of files is tried.
const NEWS_EVERY_MS: i64 = 15 * 60_000;
const ANSWER: Duration = Duration::from_secs(10);
const LARGE_ANSWER: Duration = Duration::from_secs(70);
const LARGE: usize = 4 * 1024 * 1024;
const MAX_TORRENT: usize = 10 * 1024 * 1024;
/// How often a device that isn't where it was is looked for.
const LOOK_EVERY: Duration = Duration::from_mins(10);

pub(super) enum WriteError {
    Unreachable,
    /// The device answered with this error.
    Refused(String),
}

/// When to try again after `tries` failures.
fn next_try(tries: u32, now: i64) -> i64 {
    let minutes = match tries {
        0 | 1 => 1,
        2 => 5,
        3 => 15,
        _ => 60,
    };
    now + minutes * 60_000
}

fn sent_state(state: RequestState) -> SentState {
    match state {
        RequestState::Waiting => SentState::Delivered,
        RequestState::Accepted => SentState::Accepted,
        RequestState::Rejected => SentState::Rejected,
        RequestState::Expired => SentState::Expired,
    }
}

pub(super) fn told_state(told: &Told) -> SentState {
    let state = told.state.as_deref().and_then(|s| s.parse().ok());
    state.map_or(SentState::Delivered, sent_state)
}

/// What the download is made of, without a torrent's file.
pub fn sendable_item(d: Download) -> Item {
    Item {
        url: d.url,
        file_name: Some(d.file_name).filter(|n| !n.is_empty() && d.torrent.is_none()),
        referer: d.options.referer,
        cookies: d.options.cookies,
        stream: d.stream.as_ref().map(ItemStream::from),
        output: (!d.output.is_default()).then_some(d.output),
        thumbnail: None,
        duration_ms: None,
        user_agent: d.options.user_agent,
        basic_auth: d.options.basic_auth,
        headers: d.options.headers,
        mirrors: d.mirrors,
        checksum: d.checksum.map(|c| c.expected),
        page: d.page,
        torrent: None,
    }
}

/// A torrent's file as it is sent; `None` when it is too large to go along.
pub fn sendable_torrent(bytes: &[u8]) -> Option<String> {
    use base64::Engine as _;
    (bytes.len() <= MAX_TORRENT).then(|| base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Cuts a long list until each piece has at most `most` bytes; `None` when a single link is too large.
fn fitting(add: AddMessage, most: usize) -> Option<Vec<(AddMessage, String)>> {
    let text = serde_json::to_string(&add).ok()?;
    if text.len() <= most {
        return Some(vec![(add, text)]);
    }
    if add.items.len() < 2 {
        return None;
    }
    let mut first = add;
    let rest = first.items.split_off(first.items.len() / 2);
    let second = AddMessage {
        items: rest,
        ..first.clone()
    };
    let mut all = fitting(first, most)?;
    all.extend(fitting(second, most)?);
    Some(all)
}

impl DownloadService {
    /// Sends links to a paired device, where they wait to be accepted. Returns at once; what can't be delivered now is
    /// tried again for a week.
    pub fn send_to_device(&self, device: &str, add: AddMessage) -> Result<Vec<i64>, RefusedRequest> {
        let device = self
            .devices()
            .into_iter()
            .find(|d| d.id == device)
            .ok_or(RefusedRequest::Device)?;
        let queued = self
            .inner
            .db
            .sent()
            .queued(&device.id)
            .map_err(|e| self.sent_failed(&e))?;
        let mut new = Vec::new();
        for part in sent_parts(add) {
            for (part, text) in fitting(part, MAX_LETTER).ok_or(RefusedRequest::Items)? {
                let summary = RequestPayload {
                    add: part,
                    ..RequestPayload::default()
                };
                let (title, items) = summary.title_and_count();
                let now = now_ms();
                let request = SentRequest {
                    id: 0,
                    uid: to_hex(&super::pair::random().map_err(|_| RefusedRequest::Store)?),
                    device_id: device.id.clone(),
                    device_name: device.name.clone(),
                    created_at: now,
                    title,
                    items,
                    state: SentState::Queued,
                    tries: 0,
                    next_try: Some(now),
                    error: None,
                    offer: None,
                };
                new.push((request, text));
            }
        }
        if new.is_empty() {
            return Err(RefusedRequest::Items);
        }
        if queued.len() + new.len() > MAX_QUEUED {
            return Err(RefusedRequest::Full);
        }
        let ids = self
            .inner
            .db
            .sent()
            .insert_all(&new)
            .map_err(|e| self.sent_failed(&e))?;
        self.devices_changed();
        self.inner.devices.wake.notify_one();
        Ok(ids)
    }

    /// What the downloads are made of, to download them on another device.
    pub fn sendable(&self, ids: &[DownloadId]) -> AddMessage {
        let downloads = ids.iter().filter_map(|id| self.download(*id));
        let items = downloads.filter(|d| !d.from_device()).map(|d| Item {
            torrent: self.torrent_file(&d),
            ..sendable_item(d)
        });
        AddMessage {
            items: items.collect(),
            ..AddMessage::default()
        }
    }

    fn torrent_file(&self, d: &Download) -> Option<String> {
        let key = d.torrent.as_ref()?.hash.as_ref()?.key();
        let bytes = self.inner.db.torrents().blob(&key).ok()??;
        sendable_torrent(&bytes)
    }

    /// What was sent lately and what still waits, newest first.
    pub fn sent(&self) -> Vec<SentRequest> {
        self.inner.db.sent().all().unwrap_or_else(|e| {
            self.sent_failed(&e);
            Vec::new()
        })
    }

    /// Tries at once to send what waits for the same device.
    pub fn retry_sent(&self, id: i64) {
        if let Some(sent) = self.sent().into_iter().find(|s| s.id == id) {
            self.hurry_sent(&sent.device_id);
        }
    }

    /// Takes back something not sent yet.
    pub fn cancel_sent(&self, id: i64) -> bool {
        let offer = self.sent().into_iter().find(|s| s.id == id && s.offer.is_some());
        let sending = lock(&self.inner.devices.sending);
        if let Some(offer) = &offer
            && (offer.tries > 0 || offer.state != SentState::Queued || sending.contains(&id))
        {
            // Its device may have it, though the answer was lost.
            drop(sending);
            return self.stop_sent(id);
        }
        if sending.contains(&id) {
            return false;
        }
        let places = offer.map_or_default(|o| self.places(&o.uid));
        let cancelled = self.inner.db.sent().cancel(id).unwrap_or_else(|e| {
            self.sent_failed(&e);
            false
        });
        drop(sending);
        if cancelled {
            self.release_files(places.iter().map(String::as_str));
            self.devices_changed();
        }
        cancelled
    }

    /// Asks the devices whose answers are missing.
    pub fn refresh_sent(&self) {
        let missing: Vec<String> = self
            .sent()
            .into_iter()
            .filter(|s| s.state == SentState::Delivered)
            .map(|s| s.device_id)
            .collect();
        if !missing.is_empty() {
            lock(&self.inner.devices.greet).extend(missing.into_iter().map(|id| (id, true)));
            self.inner.devices.wake.notify_one();
        }
    }

    /// Sends what waits for the device now rather than at its time.
    pub(super) fn hurry_sent(&self, device: &str) {
        match self.inner.db.sent().hurry(device) {
            Ok(0) => {}
            Ok(_) => self.inner.devices.wake.notify_one(),
            Err(e) => {
                self.sent_failed(&e);
            }
        }
    }

    pub(crate) fn sent_failed(&self, e: &saganak_store::Error) -> RefusedRequest {
        self.inner.log.log(
            LogLevel::Error,
            LogCategory::Storage,
            None,
            "Could not save what is sent to a device",
            Some(&e.to_string()),
        );
        RefusedRequest::Store
    }

    /// Notes what became of something sent and tells the log.
    pub(super) fn settle_sent(&self, device: &Device, uid: &str, state: SentState, error: Option<&str>) {
        let sent = self.inner.db.sent();
        let changed = sent.settle(&device.id, uid, state, error).unwrap_or_else(|e| {
            self.sent_failed(&e);
            false
        });
        if !changed {
            return;
        }
        if !matches!(state, SentState::Queued | SentState::Delivered | SentState::Accepted) {
            let places = self.places(uid);
            self.release_files(places.iter().map(String::as_str));
        }
        let key = match state {
            SentState::Delivered => "log_request_sent",
            SentState::Accepted => "log_request_answered",
            SentState::Rejected => "log_request_refused",
            SentState::Queued | SentState::Expired | SentState::Failed | SentState::Done | SentState::Stopped => return,
        };
        if let Some(s) = self.sent().iter().find(|s| s.uid == uid) {
            self.inner.log.say(
                LogLevel::Info,
                LogCategory::Network,
                None,
                key,
                &[&device.name, &s.title],
                None,
            );
        }
    }

    /// What the device told about the requests sent to it.
    pub(super) fn take_answers(&self, device: &Device, answers: &[Outcome]) {
        for a in answers {
            if let Ok(state) = a.state.parse() {
                self.settle_sent(device, &a.uid, sent_state(state), None);
            }
        }
        if !answers.is_empty() {
            lock(&self.inner.devices.acks)
                .entry(device.id.clone())
                .or_default()
                .extend_from_slice(answers);
            self.devices_changed();
        }
    }

    /// Sends one message with the answers due to the device. `look` searches for the device when it isn't where it was.
    pub(super) async fn write(&self, device: &Device, note: Note, look: bool) -> Result<Told, WriteError> {
        let asks = matches!(note, Note::Hello { .. });
        let me = self.known_key().ok_or(WriteError::Unreachable)?;
        let seen = lock(&self.inner.devices.acks).remove(&device.id).unwrap_or_default();
        let news = self.due_news(&device.id);
        let letter = Letter {
            v: VERSION,
            note,
            answers: self.due_answers(&device.id),
            seen: seen.clone(),
            ended: self.due_ends(&device.id),
            news: news.iter().map(FileNews::from).collect(),
        };
        let result = self.post(&me, device, &letter, look).await;
        if result.is_err() {
            lock(&self.inner.devices.acks)
                .entry(device.id.clone())
                .or_default()
                .splice(..0, seen);
        }
        let told = result?;
        self.answers_seen(&device.id, &letter.answers);
        self.ends_told(&device.id, &letter.ended);
        self.news_told(&news);
        self.take_answers(device, &told.answers);
        if asks {
            self.note_files(&device.id, told.takes_files());
        }
        Ok(told)
    }

    async fn post(
        &self,
        me: &super::tls::Identity,
        device: &Device,
        letter: &Letter,
        look: bool,
    ) -> Result<Told, WriteError> {
        let body = serde_json::to_vec(letter).map_err(|_| WriteError::Refused("message".into()))?;
        let wait = if body.len() > LARGE { LARGE_ANSWER } else { ANSWER };
        let mut answer = None;
        if let Some(address) = device.address {
            answer = client::send(me, address, Some(&device.id), MESSAGE, Some(&body), wait)
                .await
                .ok();
        }
        if answer.is_none()
            && look
            && let Some(address) = self.find_again(me, &device.id, LOOK_EVERY).await
        {
            answer = client::send(me, address, Some(&device.id), MESSAGE, Some(&body), wait)
                .await
                .ok();
        }
        let answer = answer.ok_or(WriteError::Unreachable)?;
        Told::read(&answer).map_err(WriteError::Refused)
    }

    /// Looks for a paired device at a new address, not too often. Its key tells it apart, so nobody else is taken for it.
    pub(super) async fn find_again(
        &self,
        me: &super::tls::Identity,
        id: &str,
        every: Duration,
    ) -> Option<std::net::SocketAddrV4> {
        {
            let mut looked = lock(&self.inner.devices.looked);
            if looked.get(id).is_some_and(|at| at.elapsed() < every) {
                return None;
            }
            looked.insert(id.to_owned(), Instant::now());
        }
        let own = self.inner.platform.local_address()?;
        let mut at = None;
        find::scan(me, find::neighbours(own), |f| {
            if f.id == id {
                at = Some(f.address);
            }
        })
        .await;
        let address = at?;
        self.change_book(|b| {
            if let Some(d) = b.devices.iter_mut().find(|d| d.id == id) {
                d.address = Some(address);
            }
        });
        Some(address)
    }

    /// `look` is for a hello; a device that something waits for is always looked for.
    async fn deliver(&self, device: Device, look: bool) {
        let rows = self.inner.db.sent().queued(&device.id).unwrap_or_default();
        if rows.is_empty() {
            let _ = self.write(&device, self.hello(), look).await;
            return;
        }
        let mut left = rows.into_iter();
        while let Some(row) = left.next() {
            lock(&self.inner.devices.sending).insert(row.id);
            let error = self.deliver_one(&device, &row).await;
            lock(&self.inner.devices.sending).remove(&row.id);
            let Err(error) = error else {
                continue;
            };
            match error {
                WriteError::Refused(e) if e == "unpaired" => {
                    for row in std::iter::once(row).chain(left) {
                        self.settle_sent(&device, &row.uid, SentState::Failed, Some("unpaired"));
                    }
                    break;
                }
                WriteError::Refused(e) if matches!(e.as_str(), "items" | "files" | "message" | "version") => {
                    self.settle_sent(&device, &row.uid, SentState::Failed, Some(&e));
                }
                WriteError::Refused(_) => self.postpone(&device, &row),
                WriteError::Unreachable => {
                    for row in std::iter::once(row).chain(left) {
                        self.postpone(&device, &row);
                    }
                    break;
                }
            }
        }
        self.devices_changed();
    }

    async fn deliver_one(&self, device: &Device, row: &SentRequest) -> Result<(), WriteError> {
        if row.offer.is_some() {
            return self.deliver_offer(device, row).await;
        }
        let payload = self.inner.db.sent().payload(row.id).ok().flatten();
        // Taken back meanwhile.
        let Some(add) = payload.and_then(|p| serde_json::from_str(&p).ok()) else {
            return Ok(());
        };
        let note = Note::Request {
            uid: row.uid.clone(),
            add: Box::new(add),
        };
        let told = self.write(device, note, true).await?;
        self.settle_sent(device, &row.uid, told_state(&told), None);
        Ok(())
    }

    fn postpone(&self, device: &Device, row: &SentRequest) {
        let now = now_ms();
        if row.created_at + GIVE_UP_MS <= now {
            self.settle_sent(device, &row.uid, SentState::Failed, Some("timeout"));
            return;
        }
        let tries = row.tries + 1;
        if let Err(e) = self.inner.db.sent().postpone(row.id, tries, next_try(tries, now)) {
            self.sent_failed(&e);
        }
    }

    /// Ends the offers nobody asked for in a long time.
    fn end_stale(&self, now: i64) {
        let stale = self.inner.db.sent().stale(now - OFFER_MS).unwrap_or_else(|e| {
            self.sent_failed(&e);
            Vec::new()
        });
        for uid in stale {
            self.end_offer(&uid, SentState::Failed, Some("timeout"));
        }
    }

    /// Contacts every device something is due for, all of them when `all`; returns when it is next needed.
    async fn deliver_due(&self, all: bool) -> Option<i64> {
        let now = now_ms();
        self.end_stale(now);
        if let Err(e) = self.inner.db.sent().prune(now - HISTORY_MS, MAX_HISTORY) {
            self.sent_failed(&e);
        }
        if let Err(e) = self.inner.db.received().prune(now - HISTORY_MS) {
            self.inner.received_failed(&e);
        }
        let greet = std::mem::take(&mut *lock(&self.inner.devices.greet));
        let queued = |s: &SentRequest| s.state == SentState::Queued;
        let sent = self.sent();
        let mut asked = JoinSet::new();
        for device in self.devices() {
            let due = sent
                .iter()
                .any(|s| queued(s) && s.device_id == device.id && (all || s.next_try.is_none_or(|at| at <= now)));
            let greeted = greet.get(&device.id).copied();
            let answers = !self.due_answers(&device.id).is_empty() || self.has_news(&device.id);
            if due || greeted.is_some() || answers {
                let service = self.clone();
                let look = answers || greeted == Some(true);
                asked.spawn(async move { service.deliver(device, look).await });
            }
        }
        while asked.join_next().await.is_some() {}
        let news_left = self.devices().iter().any(|d| self.has_news(&d.id));
        self.sent()
            .iter()
            .filter(|s| queued(s))
            .filter_map(|s| s.next_try)
            .chain(news_left.then(|| now_ms() + NEWS_EVERY_MS))
            .min()
    }

    pub(crate) fn watch_outbox(&self) {
        if self.inner.devices.file.is_none() {
            return;
        }
        self.lose_held();
        let service = self.downgrade();
        let wake = Arc::clone(&self.inner.devices.wake);
        let mut network = self.inner.network.clone();
        let task = tokio::spawn(async move {
            let mut all = true;
            let mut follows = true;
            loop {
                let Some(service) = service.upgrade() else { return };
                let next = service.deliver_due(all).await;
                drop(service);
                let wait = next.map_or(DAY_MS, |at| (at - now_ms()).clamp(1_000, DAY_MS));
                all = false;
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_millis(wait.unsigned_abs())) => {}
                    () = wake.notified() => {}
                    changed = network.changed(), if follows => {
                        follows = changed.is_ok();
                        all = true;
                    }
                }
            }
        });
        *lock(&self.inner.devices.outbox) = Some(task.abort_handle());
    }

    pub(crate) fn close_outbox(&self) {
        if let Some(task) = lock(&self.inner.devices.outbox).take() {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_longer_after_each_failure() {
        let minutes: Vec<i64> = (1..7).map(|n| next_try(n, 0) / 60_000).collect();
        assert_eq!(minutes, [1, 5, 15, 60, 60, 60]);
    }

    #[test]
    fn a_long_list_is_sent_in_pieces() {
        let most = 15_000;
        let link = |n: usize| format!("https://example.com/{n}?{}", "x".repeat(15));
        let all = fitting(AddMessage::of_urls((0..2500).map(link)), most).unwrap();
        assert!(all.len() > 1 && all.iter().all(|(_, text)| text.len() <= most));
        assert_eq!(all.iter().map(|(add, _)| add.items.len()).sum::<usize>(), 2500);
        let huge = Item {
            torrent: Some("x".repeat(most)),
            ..Item::default()
        };
        assert!(
            fitting(
                AddMessage {
                    items: vec![huge],
                    ..AddMessage::default()
                },
                most
            )
            .is_none()
        );
    }
}
