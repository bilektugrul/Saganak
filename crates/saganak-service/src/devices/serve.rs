//! Gives offered files to the device they were offered to. Nothing from the network names a file: only the number of
//! an offer and a file's place in it are taken, and what they stand for is looked up here.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use saganak_domain::network::TransferKind;
use saganak_domain::requests::{FileState, SentFile, SentState, local_ip};
use saganak_ipc::device_server::{FileAnswer, FilePart};
use tokio::sync::{mpsc, watch};

use super::WeakService;
use super::shared::Shared;
use crate::network_rules::Hold;
use crate::service::{DownloadService, lock};

/// Files going to one device at once, and to all of them.
const MAX_EACH: usize = 8;
const MAX_ALL: usize = 16;
/// Blocks read ahead of the connection.
const AHEAD: usize = 2;
const BLOCK: usize = 512 * 1024;
const SMALL_BLOCK: usize = 16 * 1024;

type Counts = Arc<Mutex<HashMap<String, usize>>>;

/// The connections that carry files now.
#[derive(Default)]
pub(super) struct Serving(Counts);

/// Room for one of them, given back when it is dropped.
struct Room {
    counts: Counts,
    device: String,
}

impl Serving {
    fn take(&self, device: &str) -> Option<Room> {
        let mut counts = lock(&self.0);
        let open = counts.get(device).copied().unwrap_or(0);
        if open >= MAX_EACH || counts.values().sum::<usize>() >= MAX_ALL {
            return None;
        }
        counts.insert(device.to_owned(), open + 1);
        Some(Room {
            counts: Arc::clone(&self.0),
            device: device.to_owned(),
        })
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let mut counts = lock(&self.counts);
        if let Some(open) = counts.get_mut(&self.device) {
            *open -= 1;
            if *open == 0 {
                counts.remove(&self.device);
            }
        }
    }
}

/// A file as one device asks for it.
#[derive(Clone)]
struct Asked {
    device: String,
    ip: IpAddr,
    uid: String,
    no: u32,
}

/// The number of an offer and of a file in it.
fn parse_path(path: &str) -> Option<(&str, u32)> {
    let (uid, no) = path.split_once('/')?;
    let digits = !no.is_empty() && no.bytes().all(|b| b.is_ascii_digit());
    (super::is_uid(uid) && digits).then_some((uid, no.parse().ok()?))
}

/// The first and the last byte asked for; only a single plain range is taken.
fn parse_range(range: &str, size: u64) -> Option<(u64, u64)> {
    let number = |text: &str| {
        let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| text.parse::<u64>().ok()).flatten()
    };
    let (first, last) = range.strip_prefix("bytes=")?.split_once('-')?;
    let first = number(first)?;
    let end = size.checked_sub(1)?;
    let last = if last.is_empty() { end } else { number(last)?.min(end) };
    (first <= last).then_some((first, last))
}

/// How much is read at once: less under a low limit, so that something passes several times a second.
fn block(rate: u64) -> usize {
    match rate {
        0 => BLOCK,
        rate => usize::try_from(rate / 4).unwrap_or(BLOCK).clamp(SMALL_BLOCK, BLOCK),
    }
}

/// What a file that can't be sent any longer is noted with.
fn reason(e: &io::Error) -> &'static str {
    if e.kind() == io::ErrorKind::UnexpectedEof {
        "changed"
    } else {
        "gone"
    }
}

/// Reads a block and makes sure that it belongs to the file as it was offered.
async fn read_block(shared: &Arc<Shared>, from: u64, size: usize) -> Result<Bytes, &'static str> {
    let shared = Arc::clone(shared);
    let read = tokio::task::spawn_blocking(move || {
        let mut buf = vec![0; size];
        shared.read_at(from, &mut buf).map_err(|e| reason(&e))?;
        if shared.unchanged() {
            Ok(Bytes::from(buf))
        } else {
            Err("changed")
        }
    });
    read.await.unwrap_or(Err("gone"))
}

/// Reads the range block by block, no faster than the limit and the connection allow.
async fn produce(
    service: &WeakService,
    shared: Arc<Shared>,
    asked: &Asked,
    range: (u64, u64),
    to: mpsc::Sender<Bytes>,
) {
    let (mut at, last) = range;
    while at <= last {
        let Some(s) = service.upgrade() else { return };
        let throttle = Arc::clone(&s.inner.local_send);
        drop(s);
        let left = usize::try_from(last - at + 1).unwrap_or(usize::MAX);
        let size = block(throttle.rate()).min(left);
        throttle.acquire(size).await;
        match read_block(&shared, at, size).await {
            Ok(bytes) => {
                if to.send(bytes).await.is_err() {
                    return;
                }
            }
            Err(why) => {
                if let Some(s) = service.upgrade() {
                    s.lose_file(asked, why);
                }
                return;
            }
        }
        at += size as u64;
    }
}

/// Returns once the device may no longer have the file.
async fn refused(service: &WeakService, asked: &Asked, mut recheck: watch::Receiver<u64>) {
    while recheck.changed().await.is_ok() {
        if service.upgrade().is_none_or(|s| s.may_have(asked).is_err()) {
            return;
        }
    }
}

impl DownloadService {
    /// Whether the device may have the file now. The checks go from who asks to what is asked, so that a stranger
    /// gets the same answer to everything.
    fn may_have(&self, asked: &Asked) -> Result<(i64, SentFile), (u16, &'static str)> {
        if !self.knows_device(&asked.device) || !local_ip(asked.ip) {
            return Err((403, "unpaired"));
        }
        let sent = self.inner.db.sent();
        let (id, state) = match sent.offered(&asked.device, &asked.uid) {
            Ok(Some(found)) => found,
            Ok(None) => return Err((404, "ended")),
            Err(e) => {
                self.sent_failed(&e);
                return Err((503, "busy"));
            }
        };
        match state {
            // A rejected request can be brought back, and its file asked for before that is told.
            SentState::Queued | SentState::Delivered | SentState::Accepted | SentState::Rejected => {}
            SentState::Stopped => return Err((410, "stopped")),
            SentState::Expired | SentState::Failed | SentState::Done => {
                return Err((410, "ended"));
            }
        }
        let file = sent.file(&asked.uid, asked.no).map_err(|e| {
            self.sent_failed(&e);
            (503, "busy")
        })?;
        let file = file.ok_or((404, "ended"))?;
        match (file.state, file.error.as_deref()) {
            (FileState::Lost, Some("changed")) => return Err((410, "changed")),
            (FileState::Lost, _) => return Err((410, "gone")),
            (FileState::Done | FileState::Cancelled, _) => return Err((410, "ended")),
            _ => {}
        }
        match sent.on_hold(&asked.uid) {
            Ok(false) => {}
            Ok(true) => return Err((503, "paused")),
            Err(e) => {
                self.sent_failed(&e);
                return Err((503, "busy"));
            }
        }
        if self.inner.closing.load(std::sync::atomic::Ordering::SeqCst) {
            return Err((503, "busy"));
        }
        let ip = match asked.ip {
            IpAddr::V4(ip) => Some(ip),
            IpAddr::V6(_) => None,
        };
        if self.inner.device_files_hold(TransferKind::Send, ip) != Hold::None {
            return Err((503, "network"));
        }
        Ok((id, file))
    }

    pub(super) async fn give_file(
        &self,
        path: &str,
        from: &str,
        ip: IpAddr,
        headers: &BTreeMap<String, String>,
    ) -> FileAnswer {
        // Asked first, so that what a stranger asks for isn't even looked at.
        if !self.knows_device(from) {
            return Err((403, "unpaired"));
        }
        let (uid, no) = parse_path(path).ok_or((404, "ended"))?;
        let asked = Asked {
            device: from.to_owned(),
            ip,
            uid: uid.to_owned(),
            no,
        };
        let recheck = self.inner.devices.recheck.subscribe();
        let (id, file) = self.may_have(&asked)?;
        let range = headers.get("range").and_then(|r| parse_range(r, file.size));
        let range = range.ok_or((416, "range"))?;
        if headers.get("if-range") != Some(&file.tag) {
            return Err((410, "changed"));
        }
        let room = self.inner.devices.serving.take(from).ok_or((503, "busy"))?;
        let shared = self.open_offered(&asked, &file).await?;
        self.note_asked(&asked);
        let had = headers.get("x-saganak-have").and_then(|h| h.parse().ok());
        let carrying = self.carry(id, uid, &file, had.unwrap_or(0));
        let (to, chunks) = mpsc::channel(AHEAD);
        let (stop, stopped) = watch::channel(false);
        let service = self.downgrade();
        tokio::spawn(async move {
            tokio::select! {
                () = produce(&service, Arc::new(shared), &asked, range, to) => {}
                () = refused(&service, &asked, recheck) => { stop.send_replace(true); }
            }
        });
        Ok(FilePart {
            first: range.0,
            last: range.1,
            total: file.size,
            tag: file.tag,
            chunks,
            sent: carrying.counter(),
            stopped,
            place: Box::new((room, carrying)),
        })
    }

    async fn open_offered(&self, asked: &Asked, file: &SentFile) -> Result<Shared, (u16, &'static str)> {
        let (inner, place) = (Arc::clone(&self.inner), file.place.clone());
        let opened = tokio::task::spawn_blocking(move || inner.open_to_send(&place)).await;
        let why = match opened {
            Ok(Ok(shared)) if shared.tag() == file.tag && shared.size() == file.size => return Ok(shared),
            Ok(Ok(_)) => "changed",
            Ok(Err(_)) | Err(_) => "gone",
        };
        self.lose_file(asked, why);
        Err((410, why))
    }

    /// The first question for a file also says that the offer was accepted, should that answer still be on its way.
    fn note_asked(&self, asked: &Asked) {
        let device = self.devices().into_iter().find(|d| d.id == asked.device);
        if let Some(device) = device {
            self.settle_sent(&device, &asked.uid, SentState::Accepted, None);
        }
        self.note_file(&asked.uid, asked.no, FileState::Running, None);
        self.touch_offer(&asked.uid);
    }

    /// Notes that a file can no longer be sent.
    fn lose_file(&self, asked: &Asked, why: &str) {
        self.note_file(&asked.uid, asked.no, FileState::Lost, Some(why));
        self.finish_offer(&asked.device, &asked.uid);
    }

    /// Notes how far a file that was offered is.
    pub(super) fn note_file(&self, uid: &str, no: u32, state: FileState, error: Option<&str>) {
        match self.inner.db.sent().set_file(uid, no, state, error) {
            Ok(true) => self.devices_changed(),
            Ok(false) => {}
            Err(e) => {
                self.sent_failed(&e);
            }
        }
    }

    /// Looks again at whether the files under way may go on.
    pub(crate) fn recheck_files(&self) {
        self.inner.devices.recheck.send_modify(|n| *n += 1);
    }

    /// Has the files under way looked at again whenever the network or the settings change.
    pub(crate) fn watch_files(&self) {
        let service = self.downgrade();
        let (mut network, mut settings) = (self.inner.network.clone(), self.inner.settings.subscribe());
        tokio::spawn(async move {
            let mut follows = true;
            loop {
                let moved = tokio::select! {
                    changed = network.changed(), if follows => {
                        follows = changed.is_ok();
                        follows
                    }
                    changed = settings.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        false
                    }
                };
                let Some(service) = service.upgrade() else { return };
                service.recheck_files();
                if moved {
                    service.inner.wake_parked(None);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_number_and_a_place_name_a_file() {
        assert_eq!(parse_path("abc1/0"), Some(("abc1", 0)));
        let long = format!("{}/0", "a".repeat(65));
        for path in [
            "",
            "abc1",
            "abc1/",
            "/0",
            "abc1/+1",
            "abc1/-1",
            "abc1/4294967296",
            "abc1/0/1",
            "../0",
            "a b/0",
            &long,
        ] {
            assert_eq!(parse_path(path), None, "{path}");
        }
    }

    #[test]
    fn only_a_plain_range_inside_the_file_is_taken() {
        assert_eq!(parse_range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(parse_range("bytes=3-5", 10), Some((3, 5)));
        assert_eq!(parse_range("bytes=9-99", 10), Some((9, 9)));
        for range in [
            "",
            "bytes=5-2",
            "bytes=-5",
            "bytes=10-",
            "bytes=0-1,3-4",
            "bytes=+1-2",
            "0-5",
            "items=0-5",
        ] {
            assert_eq!(parse_range(range, 10), None, "{range}");
        }
        assert_eq!(parse_range("bytes=0-", 0), None);
    }

    #[test]
    fn blocks_are_small_under_a_low_limit() {
        assert_eq!(
            [0, 64 * 1024, 1024 * 1024, 100_000_000].map(block),
            [BLOCK, SMALL_BLOCK, 256 * 1024, BLOCK]
        );
    }

    #[test]
    fn a_device_has_only_so_many_connections() {
        let serving = Serving::default();
        let first: Vec<Room> = (0..MAX_EACH).map(|_| serving.take("a").unwrap()).collect();
        assert!(serving.take("a").is_none());
        let second: Vec<Room> = (0..MAX_EACH).map(|_| serving.take("b").unwrap()).collect();
        assert!(serving.take("c").is_none());
        drop(first);
        assert!(serving.take("c").is_some());
        drop(second);
        assert!(lock(&serving.0).is_empty());
    }
}
