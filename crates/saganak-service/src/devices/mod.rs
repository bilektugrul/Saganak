//! The person's own devices: pairing them, and what they may ask of each other. A device that isn't paired gets nothing
//! but the pairing exchange, and that only while the page of devices is open here.

mod book;
mod client;
mod fetch;
mod files;
mod find;
mod flow;
mod messages;
mod outbox;
mod pair;
mod received;
mod serve;
mod shared;
mod tls;

pub use book::{Device, DeviceKind};
pub(crate) use fetch::{DeviceSource, DeviceWait};
pub use files::{RefusedFiles, ShareFile};
pub use find::Found;
pub use flow::SendingStats;
pub(crate) use messages::device_of;
pub use outbox::{sendable_item, sendable_torrent};
pub use pair::{PairError, PairView};
pub use received::offer_ended_text;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::net::{IpAddr, SocketAddrV4};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::requests::SentState;
use saganak_engine::now_ms;
use saganak_ipc::device_server::{DeviceAnswer, Devices, FileAnswer};
use tokio::sync::{Notify, watch};
use tokio::task::AbortHandle;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::CertificateDer;

use crate::events::ServiceEvent;
use crate::requests::clean_text;
use crate::service::{DownloadService, Inner, lock};
use book::Book;
use messages::{Letter, Note, Outcome, VERSION};
use pair::Pairing;
use tls::Identity;

const HELLO: &str = "/device/hello";
const PAIR: &str = "/device/pair";
const MESSAGE: &str = "/device/message";
const MAX_DEVICES: usize = 20;
const MAX_NAME: usize = 60;
const MAX_STEP: usize = 4 * 1024;
const MAX_MESSAGE: usize = 16 * 1024 * 1024;
const DAY_MS: i64 = 86_400_000;

struct Kept {
    book: Book,
    me: Identity,
}

/// What a message of a device tells about it.
#[derive(Clone, Copy, Default)]
struct Seen<'a> {
    name: Option<&'a str>,
    kind: Option<DeviceKind>,
    port: Option<u16>,
    files: Option<bool>,
}

pub(crate) struct Hub {
    /// Where the key and the devices are kept; `None` when this app has no devices.
    file: Option<PathBuf>,
    /// `None` until the person first opens the page of devices.
    kept: Mutex<Option<Kept>>,
    pairing: Mutex<Pairing>,
    /// Woken when something has to be sent.
    wake: Arc<Notify>,
    outbox: Mutex<Option<AbortHandle>>,
    /// The sent requests on their way now.
    sending: Mutex<HashSet<i64>>,
    /// Answers got from each device, confirmed with the next message to it.
    acks: Mutex<HashMap<String, Vec<Outcome>>>,
    /// Devices to say hello to, and whether to look for the ones that aren't where they were.
    greet: Mutex<HashMap<String, bool>>,
    /// The port the devices were last told.
    announced: AtomicU16,
    /// Files kept open to be sent, as they can't be opened again by a name.
    held: Mutex<HashMap<u64, std::fs::File>>,
    serving: serve::Serving,
    flows: Mutex<flow::Flows>,
    /// The offers being fetched now, by their rows.
    flowing: watch::Sender<BTreeMap<i64, SendingStats>>,
    /// Goes up when the files under way may no longer be allowed.
    recheck: watch::Sender<u64>,
    /// Goes up whenever a paired device is heard from.
    heard: watch::Sender<u64>,
    /// When a device was last looked for at a new address.
    looked: Mutex<HashMap<String, Instant>>,
    rt: tokio::runtime::Handle,
}

impl Hub {
    pub fn open(file: Option<PathBuf>, log: &crate::Logger) -> Self {
        let mut usable = file;
        let kept = usable.as_deref().map(Book::open).and_then(|read| match read {
            Ok(book) => book.and_then(|book| {
                let me = Identity::load(book.key());
                if me.is_none() {
                    log.log(
                        LogLevel::Error,
                        LogCategory::Network,
                        None,
                        "devices.json has no usable key",
                        None,
                    );
                }
                Some(Kept { me: me?, book })
            }),
            Err(e) => {
                log.log(
                    LogLevel::Error,
                    LogCategory::Network,
                    None,
                    "Could not read the paired devices",
                    Some(&e.to_string()),
                );
                // A damaged file was put aside; one that only couldn't be read must not be replaced.
                if e.kind() != std::io::ErrorKind::InvalidData {
                    usable = None;
                }
                None
            }
        });
        Self {
            file: usable,
            kept: Mutex::new(kept),
            pairing: Mutex::default(),
            wake: Arc::default(),
            outbox: Mutex::default(),
            sending: Mutex::default(),
            acks: Mutex::default(),
            greet: Mutex::default(),
            announced: AtomicU16::new(0),
            held: Mutex::default(),
            serving: serve::Serving::default(),
            flows: Mutex::default(),
            flowing: watch::Sender::new(BTreeMap::new()),
            recheck: watch::Sender::new(0),
            heard: watch::Sender::new(0),
            looked: Mutex::default(),
            rt: tokio::runtime::Handle::current(),
        }
    }

    /// Whether files are being fetched from here.
    pub fn sends(&self) -> bool {
        !lock(&self.flows).is_empty()
    }

    /// A request of a device may have been answered.
    pub fn answers_changed(&self) {
        self.wake.notify_one();
    }
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Whether it can be the number a sender gave a request.
fn is_uid(text: &str) -> bool {
    (1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn from_hex(text: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

pub(crate) struct WeakService(Weak<Inner>);

impl WeakService {
    pub fn upgrade(&self) -> Option<DownloadService> {
        self.0.upgrade().map(|inner| DownloadService { inner })
    }
}

impl DownloadService {
    pub(crate) fn downgrade(&self) -> WeakService {
        WeakService(Arc::downgrade(&self.inner))
    }

    /// The paired devices.
    pub fn devices(&self) -> Vec<Device> {
        lock(&self.inner.devices.kept)
            .as_ref()
            .map_or_default(|k| k.book.devices.clone())
    }

    /// What this device is called on the others.
    pub fn device_name(&self) -> String {
        self.introduce().0
    }

    /// An empty name goes back to the system's.
    pub fn set_device_name(&self, name: &str) {
        let name = Some(clean_text(name, MAX_NAME)).filter(|n| !n.is_empty());
        self.device_key();
        self.change_book(|b| b.name = name);
        self.devices_changed();
    }

    /// An empty name goes back to the device's own.
    pub fn rename_device(&self, id: &str, name: &str) {
        let name = clean_text(name, MAX_NAME);
        self.change_book(|b| {
            if let Some(d) = b.devices.iter_mut().find(|d| d.id == id) {
                d.renamed = !name.is_empty();
                if d.renamed {
                    d.name = name;
                }
            }
        });
        self.devices_changed();
    }

    /// Removes the device here, and there if it can be reached.
    pub async fn forget_device(&self, id: &str) {
        let device = self.devices().into_iter().find(|d| d.id == id);
        self.remove_device(id);
        if let Some(address) = device.and_then(|d| d.address) {
            let _ = self.write_to(id, address, Note::Forget).await;
        }
    }

    async fn write_to(&self, id: &str, address: SocketAddrV4, note: Note) -> Option<client::Answered> {
        let me = self.known_key()?;
        let body = serde_json::to_vec(&Letter {
            v: VERSION,
            note,
            answers: Vec::new(),
            seen: Vec::new(),
            ended: Vec::new(),
            news: Vec::new(),
        })
        .ok()?;
        client::send(&me, address, Some(id), MESSAGE, Some(&body), Duration::from_secs(10))
            .await
            .ok()
    }

    /// Who may connect: with a key, over TLS on the receiver's port.
    pub(crate) fn device_door(&self) -> Option<Arc<dyn Devices>> {
        Some(Arc::new(Door {
            service: self.downgrade(),
            tls: self.known_key()?.server()?,
        }))
    }

    /// Whether the receiver has to run for a pairing, whatever the settings say.
    pub(crate) fn pairing_active(&self) -> bool {
        lock(&self.inner.devices.pairing).active()
    }

    fn known_key(&self) -> Option<Identity> {
        lock(&self.inner.devices.kept).as_ref().map(|k| k.me.clone())
    }

    /// This device's key, made on first use.
    fn device_key(&self) -> Option<Identity> {
        let mut kept = lock(&self.inner.devices.kept);
        if let Some(k) = kept.as_ref() {
            return Some(k.me.clone());
        }
        let file = self.inner.devices.file.as_deref()?;
        let key = Identity::generate()?;
        let me = Identity::load(&key)?;
        let book = Book::create(file, key).map_err(|e| self.devices_failed(&e)).ok()?;
        *kept = Some(Kept { book, me: me.clone() });
        Some(me)
    }

    fn introduce(&self) -> (String, DeviceKind) {
        let platform = &self.inner.platform;
        let own = lock(&self.inner.devices.kept)
            .as_ref()
            .and_then(|k| k.book.name.clone());
        let name = own.unwrap_or_else(|| clean_text(&platform.device_name(), MAX_NAME));
        (name, platform.device_kind())
    }

    fn knows_device(&self, id: &str) -> bool {
        lock(&self.inner.devices.kept)
            .as_ref()
            .is_some_and(|k| k.book.device(id).is_some())
    }

    fn change_book(&self, f: impl FnOnce(&mut Book)) -> bool {
        lock(&self.inner.devices.kept)
            .as_mut()
            .is_some_and(|k| k.book.change(f).map_err(|e| self.devices_failed(&e)).is_ok())
    }

    /// Both sides confirmed it. What it sends has to be able to arrive, so receiving is turned on.
    fn keep_device(&self, device: Device) -> Result<(), PairError> {
        let receives = self.settings().receive_links;
        self.update_settings(|s| s.receive_links = true);
        if !self.change_book(|b| b.put(device)) {
            self.update_settings(|s| s.receive_links = receives);
            return Err(PairError::Store);
        }
        Ok(())
    }

    fn remove_device(&self, id: &str) {
        let known = self.devices().into_iter().find(|d| d.id == id);
        if let Some(device) = known {
            for row in self.inner.db.sent().queued(id).unwrap_or_default() {
                self.settle_sent(&device, &row.uid, SentState::Failed, Some("unpaired"));
            }
            self.change_book(|b| b.devices.retain(|d| d.id != id));
            self.part_from(&device);
            self.recheck_files();
            lock(&self.inner.devices.pairing).forget(id);
            self.devices_changed();
        }
    }

    /// Notes that a paired device was heard from. Saved when something changed, else once a day.
    fn note_device(&self, id: &str, ip: IpAddr, seen: Seen<'_>) {
        let now = now_ms();
        let mut kept = lock(&self.inner.devices.kept);
        let Some(k) = kept.as_mut() else { return };
        let Some(old) = k.book.device(id).cloned() else {
            return;
        };
        let mut new = old.clone();
        let port = seen.port.filter(|p| *p != 0).or(old.address.map(|a| a.port()));
        if let (IpAddr::V4(ip), Some(port)) = (ip, port) {
            new.address = Some(SocketAddrV4::new(ip, port));
        }
        let name = seen.name.map(|n| clean_text(n, MAX_NAME)).unwrap_or_default();
        if !new.renamed && !name.is_empty() {
            new.name = name;
        }
        new.kind = seen.kind.unwrap_or(new.kind);
        new.files = seen.files.or(new.files);
        if new == old && now - old.seen_at < DAY_MS {
            return;
        }
        new.seen_at = now;
        let saved = k.book.change(|b| {
            if let Some(d) = b.devices.iter_mut().find(|d| d.id == id) {
                *d = new;
            }
        });
        drop(kept);
        if let Err(e) = saved {
            self.devices_failed(&e);
        }
        self.devices_changed();
    }

    /// Notes whether a device can receive files, as it answered.
    fn note_files(&self, id: &str, files: bool) {
        let known = self.devices().iter().any(|d| d.id == id && d.files == Some(files));
        if known {
            return;
        }
        self.change_book(|b| {
            if let Some(d) = b.devices.iter_mut().find(|d| d.id == id) {
                d.files = Some(files);
            }
        });
        self.devices_changed();
    }

    /// Tells the paired devices where this one is now and what it can do. Those that aren't where they were aren't
    /// looked for.
    pub(crate) fn announce(&self) {
        let known = self.devices().into_iter().filter(|d| d.address.is_some());
        let mut greet = lock(&self.inner.devices.greet);
        for d in known {
            greet.entry(d.id).or_insert(false);
        }
        drop(greet);
        self.inner.devices.wake.notify_one();
    }

    /// Announces the port the receiver got, unless the devices know it.
    pub(crate) fn announce_port(&self, port: u16) {
        if self.inner.devices.announced.swap(port, Ordering::Relaxed) != port {
            self.announce();
        }
    }

    fn devices_failed(&self, e: &std::io::Error) {
        self.inner.log.log(
            LogLevel::Error,
            LogCategory::Storage,
            None,
            "Could not save the paired devices",
            Some(&e.to_string()),
        );
    }

    /// Announces a change, and stops the receiver when only the pairing needed it.
    fn devices_changed(&self) {
        let _ = self.inner.events.send(ServiceEvent::DevicesChanged);
        if self.receiver_port().is_some() && !self.receiver_wanted() {
            let service = self.clone();
            self.inner
                .devices
                .rt
                .spawn(async move { service.settle_receiver().await });
        }
    }
}

/// Answers other devices at the receiver.
struct Door {
    service: WeakService,
    tls: Arc<ServerConfig>,
}

impl Devices for Door {
    fn tls(&self) -> Arc<ServerConfig> {
        Arc::clone(&self.tls)
    }

    fn who(&self, certs: Option<&[CertificateDer<'_>]>) -> Option<String> {
        tls::peer_id(certs)
    }

    fn admits(&self, method: &str, path: &str, from: &str) -> Result<usize, (u16, &'static str)> {
        let Some(service) = self.service.upgrade() else {
            return Err((500, "message"));
        };
        let known = service.knows_device(from);
        let (findable, pairing) = {
            let p = lock(&service.inner.devices.pairing);
            (p.findable(), p.with(from))
        };
        match (method, path) {
            ("GET", HELLO) if findable => Ok(0),
            ("POST", PAIR) if findable || pairing => Ok(MAX_STEP),
            ("POST", PAIR) => Err((403, "closed")),
            ("POST", MESSAGE) if known => Ok(MAX_MESSAGE),
            (_, HELLO | MESSAGE) => Err((403, if known { "closed" } else { "unpaired" })),
            _ => Err((404, "path")),
        }
    }

    fn answer<'a>(
        &'a self,
        path: &'a str,
        from: &'a str,
        ip: IpAddr,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = DeviceAnswer> + Send + 'a>> {
        Box::pin(async move {
            let Some(service) = self.service.upgrade() else {
                return (500, Vec::new());
            };
            let (status, told) = service.answer_device(path, from, ip, &body).await;
            (status, serde_json::to_vec(&told).unwrap_or_default())
        })
    }

    fn file<'a>(
        &'a self,
        path: &'a str,
        from: &'a str,
        ip: IpAddr,
        headers: &'a BTreeMap<String, String>,
    ) -> Pin<Box<dyn Future<Output = FileAnswer> + Send + 'a>> {
        Box::pin(async move {
            let service = self.service.upgrade().ok_or((503, "busy"))?;
            service.give_file(path, from, ip, headers).await
        })
    }
}

#[cfg(test)]
mod tests;
