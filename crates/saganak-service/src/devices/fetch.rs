//! Downloads files that paired devices offer. Such a download has an address of its own kind, which names the device,
//! the offer and the file's place in it; the engine then asks for its parts as it would ask a server.

use std::collections::BTreeMap;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use saganak_domain::download::{DEVICE_SCHEME, Download, DownloadId, ErrorKind, Failure, ResumeSupport, Status};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::network::TransferKind;
use saganak_domain::requests::{FileState, ReceivedFile};
use saganak_engine::now_ms;
use saganak_ipc::device_server::read_body;
use saganak_net::{ByteStream, DownloadError, NetCause, RangeRequest, Reply, ReplySource};
use tokio::io::{AsyncRead, ReadBuf};

use super::client::{self, Answered, Incoming};
use super::messages::Told;
use super::{WeakService, is_uid};
use crate::network_rules::Hold;
use crate::requests::Offer;
use crate::service::{DownloadService, Inner, lock};

/// The most bytes handed to the engine at once.
const GATHER: usize = 256 * 1024;
/// How often a device that isn't where it was is looked for while a file waits for it.
const LOOK_EVERY: Duration = Duration::from_mins(1);
const MAX_ERROR: usize = 64 * 1024;
/// How many connections one file gets.
const CONNECTIONS: u16 = 2;

/// How long a download stays ready for its device. After that it goes on once the device is heard from.
const PATIENCE: Duration = Duration::from_mins(10);

/// How long a download has waited for its device.
pub(crate) struct DeviceWait {
    tries: usize,
    since: Instant,
    /// What was here when it last got something.
    had: u64,
}

impl DeviceWait {
    pub fn new(had: u64) -> Self {
        Self {
            tries: 0,
            since: Instant::now(),
            had,
        }
    }

    /// Starts anew when something arrived since.
    fn note(&mut self, had: u64) {
        if had > self.had {
            *self = Self::new(had);
        }
    }

    fn pause(&mut self) -> Duration {
        let seconds = [5, 15, 60][self.tries.min(2)];
        self.tries += 1;
        Duration::from_secs(seconds)
    }
}

/// Which file of which offer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DeviceFile {
    device: String,
    uid: String,
    no: u32,
}

fn device_url(device: &str, uid: &str, no: u32) -> String {
    format!("{DEVICE_SCHEME}{device}/{uid}/{no}")
}

fn parse_device_url(url: &str) -> Option<DeviceFile> {
    let (device, rest) = url.strip_prefix(DEVICE_SCHEME)?.split_once('/')?;
    let (uid, no) = rest.split_once('/')?;
    is_uid(uid).then_some(DeviceFile {
        device: device.to_owned(),
        uid: uid.to_owned(),
        no: no.parse().ok()?,
    })
}

fn broken(message: &str) -> DownloadError {
    DownloadError::network(message, NetCause::Closed)
}

/// Reads all that is ready into `buf`, waiting only while there is nothing yet; 0 at the end.
fn poll_fill<S: AsyncRead + Unpin>(from: &mut S, cx: &mut Context<'_>, buf: &mut [u8]) -> Poll<io::Result<usize>> {
    let mut all = ReadBuf::new(buf);
    loop {
        let before = all.filled().len();
        let read = Pin::new(&mut *from).poll_read(cx, &mut all);
        let now = all.filled().len();
        match read {
            Poll::Pending if now == 0 => return Poll::Pending,
            Poll::Ready(Err(e)) if now == 0 => return Poll::Ready(Err(e)),
            Poll::Ready(Ok(())) if now > before && all.remaining() > 0 => {}
            _ => return Poll::Ready(Ok(now)),
        }
    }
}

/// The next `left` bytes, in pieces as large as what arrived allows.
fn gather<S: AsyncRead + Unpin + Send + 'static>(from: S, left: u64) -> ByteStream {
    Box::pin(futures_util::stream::unfold(
        (from, left),
        |(mut from, left)| async move {
            if left == 0 {
                return None;
            }
            let most = usize::try_from(left).unwrap_or(usize::MAX).min(GATHER);
            let mut buf = vec![0; most];
            let read = std::future::poll_fn(|cx| poll_fill(&mut from, cx, &mut buf)).await;
            let Some(n) = read.ok().filter(|n| *n > 0) else {
                return Some((Err(broken("The device closed the connection early")), (from, 0)));
            };
            buf.truncate(n);
            Some((Ok(Bytes::from(buf)), (from, left - n as u64)))
        },
    ))
}

/// Asks a paired device for the parts of a file it offered.
pub(crate) struct DeviceSource {
    service: WeakService,
    file: DeviceFile,
    size: u64,
    tag: String,
    /// How much of the file is here, which the device shows.
    have: Arc<AtomicU64>,
}

impl DeviceSource {
    /// `None` when the download isn't a file from a device, or not a whole one.
    pub fn of(inner: &Arc<Inner>, d: &Download, have: Arc<AtomicU64>) -> Option<Self> {
        let service = DownloadService {
            inner: Arc::clone(inner),
        };
        Some(Self {
            service: service.downgrade(),
            file: parse_device_url(&d.url)?,
            size: d.total_bytes?,
            tag: d.etag.clone()?,
            have,
        })
    }

    async fn ask(&self, range: Option<RangeRequest>) -> Result<Reply, DownloadError> {
        let range = range.unwrap_or(RangeRequest::open(0));
        let end = self.size.checked_sub(1).ok_or_else(|| broken("The file is empty"))?;
        let (first, last) = (range.first, range.last.map_or(end, |l| l.min(end)));
        if first > last {
            return Err(broken("The part is outside of the file"));
        }
        let head = format!(
            "GET /device/file/{}/{} HTTP/1.1\r\nContent-Length: 0\r\nRange: bytes={first}-{last}\r\n\
             If-Range: {}\r\nX-Saganak-Have: {}\r\n",
            self.file.uid,
            self.file.no,
            self.tag,
            self.have.load(Ordering::Relaxed),
        );
        let (status, headers, mut body) = self.connect(&head).await?;
        if status == 206 {
            let length = headers.get("content-length").and_then(|l| l.parse::<u64>().ok());
            if length != Some(last - first + 1) {
                return Err(broken("The device sent another part than the one asked for"));
            }
            return Ok(Reply::part(first, last, self.size, gather(body, last - first + 1)));
        }
        let read = tokio::time::timeout(Duration::from_secs(10), read_body(&mut body, &headers, MAX_ERROR)).await;
        let told = Answered {
            id: self.file.device.clone(),
            status,
            body: read.ok().and_then(Result::ok).unwrap_or_default(),
        };
        let code = Told::read(&told).err();
        Err(match status {
            403 | 404 | 410 | 416 => DownloadError::OfferEnded(code.filter(|c| is_known(c)).unwrap_or("ended".into())),
            _ => DownloadError::network("The device can't send the file now", NetCause::Connect),
        })
    }

    /// Connects to where the device was last, and looks for it on the network when it isn't there.
    async fn connect(&self, head: &str) -> Result<(u16, BTreeMap<String, String>, Incoming), DownloadError> {
        let gone = || DownloadError::OfferEnded("unpaired".into());
        let service = self.service.upgrade().ok_or_else(|| broken("Sağanak is closing"))?;
        let me = service.known_key().ok_or_else(gone)?;
        let id = &self.file.device;
        let device = service.device(id).ok_or_else(gone)?;
        if let Some(address) = device.address
            && let Ok(answer) = client::fetch(&me, address, id, head).await
        {
            return Ok(answer);
        }
        if let Some(address) = service.find_again(&me, id, LOOK_EVERY).await
            && let Ok(answer) = client::fetch(&me, address, id, head).await
        {
            return Ok(answer);
        }
        Err(DownloadError::network("The device can't be reached", NetCause::Connect))
    }
}

/// The reasons an interface has words for.
fn is_known(code: &str) -> bool {
    matches!(code, "unpaired" | "ended" | "stopped" | "changed" | "gone")
}

impl ReplySource for DeviceSource {
    fn get(
        &self,
        range: Option<RangeRequest>,
    ) -> Pin<Box<dyn Future<Output = Result<Reply, DownloadError>> + Send + '_>> {
        Box::pin(self.ask(range))
    }
}

impl Inner {
    /// Waits a while for the device of a download, or until any device is heard from. False once it waited too long;
    /// the download then stays as it is without running.
    pub(crate) async fn wait_device(&self, d: &Download, wait: &mut DeviceWait) -> bool {
        wait.note(d.downloaded_bytes);
        if wait.tries == 0 {
            wait.since = Instant::now();
            self.log.say(
                LogLevel::Warn,
                LogCategory::Network,
                Some(d),
                "log_waiting_device",
                &[],
                None,
            );
        }
        let mut heard = self.devices.heard.subscribe();
        self.repo.update(d.id, |d| {
            d.status = Status::WaitingNetwork;
            d.failure = Some(Failure {
                kind: ErrorKind::Network,
                message: None,
            });
        });
        if wait.since.elapsed() >= PATIENCE {
            return false;
        }
        tokio::select! {
            () = tokio::time::sleep(wait.pause()) => {}
            _ = heard.changed() => {}
        }
        true
    }

    /// Queues the downloads that gave up waiting for this device, or for any of them.
    pub(super) fn wake_parked(self: &Arc<Self>, device: Option<&str>) {
        let parked = self
            .repo
            .ids_where(|d| d.waits_for_device() && (device.is_none() || d.device_id() == device));
        let parked: Vec<DownloadId> = parked.into_iter().filter(|id| self.running(*id).is_none()).collect();
        for id in &parked {
            self.repo.update(*id, |d| {
                if d.waits_for_device() {
                    d.status = Status::Queued;
                }
            });
        }
        if !parked.is_empty() {
            self.pump();
        }
    }

    /// What keeps files from coming from the device on this network.
    pub(crate) fn receive_hold(&self, device: &str) -> Hold {
        let address = lock(&self.devices.kept)
            .as_ref()
            .and_then(|k| k.book.device(device)?.address);
        self.device_files_hold(TransferKind::Receive, address.map(|a| *a.ip()))
    }

    /// Where a download comes from, as the log shows it.
    pub(crate) fn shown_source(&self, d: &Download) -> String {
        let named = d.device_id().and_then(|id| {
            let kept = lock(&self.devices.kept);
            Some(kept.as_ref()?.book.device(id)?.name.clone())
        });
        named.map_or_else(|| d.url.clone(), |name| format!("{DEVICE_SCHEME}{name}"))
    }

    /// Turns `base` into the download of each offered file that isn't in the list yet.
    pub(crate) fn offered_downloads(&self, device: &str, offer: &Offer, base: &Download) -> Vec<Download> {
        let files = offer.files.iter().map(|f| Download {
            url: device_url(device, &offer.uid, f.no),
            file_name: f.name.clone(),
            user_named: true,
            total_bytes: Some(f.size),
            etag: Some(f.tag.clone()),
            resume_support: ResumeSupport::Supported,
            probed: true,
            connections: CONNECTIONS,
            ..base.clone()
        });
        files.filter(|new| !self.repo.any(|d| d.url == new.url)).collect()
    }

    /// Remembers which downloads the files of an accepted offer became.
    pub(crate) fn note_received(&self, device: &str, offer: &Offer) {
        let id_of = |no| -> Option<DownloadId> {
            let url = device_url(device, &offer.uid, no);
            self.repo.ids_where(|d| d.url == url).pop()
        };
        let files: Vec<ReceivedFile> = offer
            .files
            .iter()
            .filter_map(|f| {
                Some(ReceivedFile {
                    device_id: device.to_owned(),
                    uid: offer.uid.clone(),
                    no: f.no,
                    download: id_of(f.no)?,
                    state: FileState::Waiting,
                    error: None,
                })
            })
            .collect();
        if let Err(e) = self.db.received().insert_all(&files, now_ms()) {
            self.received_failed(&e);
        }
        for f in &files {
            self.follow_download(f.download);
        }
    }

    pub(super) fn received_failed(&self, e: &saganak_store::Error) {
        self.log.log(
            LogLevel::Error,
            LogCategory::Storage,
            None,
            "Could not save the files received from a device",
            Some(&e.to_string()),
        );
    }
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt as _;
    use tokio::io::AsyncWriteExt as _;

    use super::*;

    #[test]
    fn an_address_names_the_device_the_offer_and_the_file() {
        let url = device_url("ab12", "cd34", 7);
        let file = DeviceFile {
            device: "ab12".into(),
            uid: "cd34".into(),
            no: 7,
        };
        assert_eq!(parse_device_url(&url), Some(file));
        for url in [
            "https://ab12/cd34/7",
            "device://ab12",
            "device://ab12/cd34",
            "device://ab12/cd34/x",
            "device://ab12/cd34/7/8",
            "device://ab12/c d/7",
        ] {
            assert_eq!(parse_device_url(url), None, "{url}");
        }
    }

    #[test]
    fn the_pauses_grow_until_something_arrives() {
        let mut wait = DeviceWait::new(0);
        let mut pauses = || wait.pause().as_secs();
        assert_eq!([pauses(), pauses(), pauses(), pauses()], [5, 15, 60, 60]);
        wait.note(0);
        assert_eq!(wait.pause().as_secs(), 60);
        wait.note(1);
        assert_eq!(wait.pause().as_secs(), 5);
    }

    #[tokio::test]
    async fn what_arrived_is_handed_on_at_once() {
        let (mut far, near) = tokio::io::duplex(1024);
        let mut parts = gather(near, 10);
        let early = tokio::time::timeout(Duration::from_millis(20), parts.next()).await;
        assert!(early.is_err(), "nothing was sent yet");
        far.write_all(b"abc").await.unwrap();
        assert_eq!(parts.next().await.unwrap().unwrap(), "abc");
        far.write_all(b"defghijkl").await.unwrap();
        assert_eq!(
            parts.next().await.unwrap().unwrap(),
            "defghij",
            "no more than was asked for"
        );
        assert!(parts.next().await.is_none());
    }

    #[tokio::test]
    async fn a_connection_that_ends_early_is_an_error() {
        let (mut far, near) = tokio::io::duplex(1024);
        let mut parts = gather(near, 10);
        far.write_all(b"ab").await.unwrap();
        drop(far);
        assert_eq!(parts.next().await.unwrap().unwrap(), "ab");
        let end = parts.next().await.unwrap();
        assert!(matches!(end, Err(DownloadError::Network { .. })), "{end:?}");
        assert!(parts.next().await.is_none());
    }
}
