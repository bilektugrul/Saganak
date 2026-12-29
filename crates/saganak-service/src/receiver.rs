//! The server on the local network that takes links for this device, and on the desktop the remote control.

use std::sync::atomic::{AtomicI64, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

use saganak_engine::now_ms;
use saganak_ipc::{Message, Reply, lan};
use tokio::task::JoinHandle;

use crate::remote;
use crate::service::{DownloadService, lock};

const EXTENSION_SEEN: &str = "receiver.extension_seen";
const SEEN_EVERY_MS: i64 = 10_000;

struct Running {
    code: String,
    control: bool,
    /// Whether paired devices are answered; they aren't before this device has a key.
    devices: bool,
    name: String,
    version: String,
    port: u16,
    task: JoinHandle<()>,
}

#[derive(Default)]
pub(crate) struct ReceiverSlot {
    running: tokio::sync::Mutex<Option<Running>>,
    /// 0 while nothing runs.
    port: AtomicU16,
    /// The name and the version it was last asked to run with.
    named: Mutex<Option<(String, String)>>,
}

impl DownloadService {
    /// Listens for links on the local network as the settings say, starting anew when the code changed. Returns the
    /// port, or `None` when the settings have it off and no device is being paired.
    pub async fn start_receiver(&self, name: &str, version: &str) -> std::io::Result<Option<u16>> {
        *lock(&self.inner.receiver.named) = Some((name.to_owned(), version.to_owned()));
        let mut slot = self.inner.receiver.running.lock().await;
        if !self.receiver_wanted() {
            self.end_receiver(&mut slot).await;
            return Ok(None);
        }
        let code = self.receiver_code();
        let devices = self.device_door();
        let control = self.settings().remote_control || self.inner.platform.name() == "Android";
        if let Some(r) = slot.as_ref()
            && r.code == code
            && r.control == control
            && r.devices == devices.is_some()
            && !r.task.is_finished()
        {
            return Ok(Some(r.port));
        }
        let port = self.end_receiver(&mut slot).await.unwrap_or(lan::DEFAULT_PORT);
        let receiver = lan::Receiver {
            code: code.clone(),
            name: name.to_owned(),
            version: version.to_owned(),
            language: || saganak_i18n::texts().language(),
            control,
            on_message: self.answer_from_network(),
            on_seen: self.note_extension(),
            devices: devices.clone(),
            open: self.links_wanted(),
        };
        let (port, task) = lan::start(receiver, port)
            .await
            .inspect_err(|e| self.receiver_failed(e))?;
        self.inner.receiver.port.store(port, Ordering::Relaxed);
        *slot = Some(Running {
            code,
            control,
            devices: devices.is_some(),
            name: name.to_owned(),
            version: version.to_owned(),
            port,
            task,
        });
        self.announce_port(port);
        Ok(Some(port))
    }

    /// Links and remote control are let in only by the settings, not by a pairing that needs the receiver as well.
    fn links_wanted(&self) -> Box<lan::Open> {
        let weak = Arc::downgrade(&self.inner);
        Box::new(move || {
            weak.upgrade().is_some_and(|inner| {
                let s = inner.settings();
                s.receive_links || s.remote_control
            })
        })
    }

    /// Whether the settings, a pairing under way or files offered to a device need the receiver.
    pub(crate) fn receiver_wanted(&self) -> bool {
        let s = self.settings();
        s.receive_links || s.remote_control || self.pairing_active() || self.offers_open()
    }

    /// The receiver's port; starts the receiver when it doesn't run, as offered files are fetched from it.
    pub(crate) async fn ensure_receiver(&self) -> Option<u16> {
        if self.receiver_port().is_none() {
            let named = lock(&self.inner.receiver.named).clone();
            let (name, version) = named.unwrap_or_else(|| (self.device_name(), env!("CARGO_PKG_VERSION").to_owned()));
            let _ = self.start_receiver(&name, &version).await;
        }
        self.receiver_port()
    }

    /// Starts anew or stops what runs, as is needed now.
    pub(crate) async fn settle_receiver(&self) {
        let running = {
            let slot = self.inner.receiver.running.lock().await;
            slot.as_ref().map(|r| (r.name.clone(), r.version.clone()))
        };
        if let Some((name, version)) = running {
            let _ = self.start_receiver(&name, &version).await;
        }
    }

    pub async fn stop_receiver(&self) {
        let mut slot = self.inner.receiver.running.lock().await;
        self.end_receiver(&mut slot).await;
    }

    pub fn receiver_port(&self) -> Option<u16> {
        Some(self.inner.receiver.port.load(Ordering::Relaxed)).filter(|p| *p != 0)
    }

    /// The pairing code; made on first use.
    pub fn receiver_code(&self) -> String {
        let code = self.settings().remote_code;
        if !code.is_empty() {
            return code;
        }
        self.update_settings(|s| {
            if s.remote_code.is_empty() {
                s.remote_code = lan::new_code();
            }
        })
        .remote_code
    }

    /// A new pairing code; the old one stops working at once.
    pub async fn renew_receiver_code(&self) -> String {
        let code = self.update_settings(|s| s.remote_code = lan::new_code()).remote_code;
        self.settle_receiver().await;
        code
    }

    /// Takes over the pairing code Android kept outside the core before 0.8.0, and when the extension was last seen.
    /// Returns the code in use from now on.
    pub fn adopt_receiver_code(&self, code: &str, seen_at: i64) -> String {
        if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
            self.update_settings(|s| {
                if s.remote_code.is_empty() {
                    code.clone_into(&mut s.remote_code);
                }
            });
        }
        if seen_at > self.extension_seen_at() {
            let _ = self.inner.db.values().set(EXTENSION_SEEN, &seen_at.to_string());
        }
        self.receiver_code()
    }

    /// When the extension in Firefox for Android last reached the receiver, epoch milliseconds; 0 when never.
    pub fn extension_seen_at(&self) -> i64 {
        let kept = self.inner.db.values().get(EXTENSION_SEEN).ok().flatten();
        kept.and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    fn note_extension(&self) -> Box<lan::Seen> {
        let weak = Arc::downgrade(&self.inner);
        let noted = AtomicI64::new(0);
        Box::new(move |peer| {
            let agent = peer.user_agent.as_deref().unwrap_or_default();
            let now = now_ms();
            // The only Android browser the extension runs in.
            if agent.contains("Android")
                && agent.contains("Firefox/")
                && now - noted.load(Ordering::Relaxed) >= SEEN_EVERY_MS
                && let Some(inner) = weak.upgrade()
            {
                noted.store(now, Ordering::Relaxed);
                let _ = inner.db.values().set(EXTENSION_SEEN, &now.to_string());
            }
        })
    }

    fn receiver_failed(&self, e: &std::io::Error) {
        self.inner.log.log(
            saganak_domain::log::LogLevel::Error,
            saganak_domain::log::LogCategory::Network,
            None,
            &e.to_string(),
            None,
        );
    }

    /// Stops what runs, waits until its port is free and returns the port.
    async fn end_receiver(&self, slot: &mut Option<Running>) -> Option<u16> {
        let old = slot.take()?;
        self.inner.receiver.port.store(0, Ordering::Relaxed);
        old.task.abort();
        let _ = old.task.await;
        Some(old.port)
    }

    fn answer_from_network(&self) -> Box<lan::Answer> {
        let weak = Arc::downgrade(&self.inner);
        let rt = tokio::runtime::Handle::current();
        Box::new(move |message, peer| {
            let Some(inner) = weak.upgrade() else {
                return Reply::error("message");
            };
            let service = Self { inner };
            if let Some(reply) = remote::answer(&service, &message, &rt) {
                return reply;
            }
            match message {
                Message::Add(add) => remote::receive(&service, add, peer),
                _ => Reply::error("message"),
            }
        })
    }
}
