//! The server on the local network that takes links for this device, and on the desktop the remote control.

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

use saganak_ipc::{Message, Reply, lan};
use tokio::task::JoinHandle;

use crate::remote;
use crate::service::DownloadService;

struct Running {
    code: String,
    control: bool,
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
}

impl DownloadService {
    /// Listens for links on the local network as the settings say, starting anew when the code changed. Returns the
    /// port, or `None` when the settings have it off.
    pub async fn start_receiver(&self, name: &str, version: &str) -> std::io::Result<Option<u16>> {
        let mut slot = self.inner.receiver.running.lock().await;
        let s = self.settings();
        if !s.receive_links && !s.remote_control {
            self.end_receiver(&mut slot).await;
            return Ok(None);
        }
        let code = self.receiver_code();
        let control = s.remote_control || self.inner.platform.name() == "Android";
        if let Some(r) = slot.as_ref()
            && r.code == code
            && r.control == control
            && !r.task.is_finished()
        {
            return Ok(Some(r.port));
        }
        let port = self.end_receiver(&mut slot).await.unwrap_or(lan::DEFAULT_PORT);
        let receiver = lan::Receiver {
            code: code.clone(),
            name: name.to_owned(),
            version: version.to_owned(),
            control,
            on_message: self.answer_from_network(),
        };
        let (port, task) = lan::start(receiver, port)
            .await
            .inspect_err(|e| self.receiver_failed(e))?;
        self.inner.receiver.port.store(port, Ordering::Relaxed);
        *slot = Some(Running {
            code,
            control,
            name: name.to_owned(),
            version: version.to_owned(),
            port,
            task,
        });
        Ok(Some(port))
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
        let running = {
            let slot = self.inner.receiver.running.lock().await;
            slot.as_ref().map(|r| (r.name.clone(), r.version.clone()))
        };
        if let Some((name, version)) = running {
            let _ = self.start_receiver(&name, &version).await;
        }
        code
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
