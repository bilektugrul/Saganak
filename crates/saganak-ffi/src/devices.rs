//! Paired devices, and the downloads sent to them.

use std::sync::Arc;

use saganak_domain::download::DownloadId;
use saganak_domain::requests::SentRequest;
use saganak_ipc::AddMessage;
use saganak_service::{Device, DeviceKind, Found, PairView, RefusedRequest};

use crate::{Core, CoreError, failed};

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiDevice {
    pub id: String,
    pub name: String,
    pub phone: bool,
    pub seen_at: i64,
}

impl From<&Device> for FfiDevice {
    fn from(d: &Device) -> Self {
        Self {
            id: d.id.clone(),
            name: d.name.clone(),
            phone: d.kind == DeviceKind::Phone,
            seen_at: d.seen_at,
        }
    }
}

/// A device seen on the network.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiFound {
    pub address: String,
    /// `None` while it can't be paired with.
    pub name: Option<String>,
    pub phone: bool,
}

impl From<Found> for FfiFound {
    fn from(f: Found) -> Self {
        Self {
            address: f.address.to_string(),
            name: f.name,
            phone: f.kind == Some(DeviceKind::Phone),
        }
    }
}

/// How far a pairing is.
#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum FfiPairView {
    Idle,
    Waiting,
    Number {
        name: String,
        number: String,
        confirmed: bool,
    },
    Done {
        name: String,
    },
    /// `reason` is a [`saganak_service::PairError`]'s text.
    Failed {
        reason: String,
    },
}

impl From<PairView> for FfiPairView {
    fn from(v: PairView) -> Self {
        match v {
            PairView::Idle => Self::Idle,
            PairView::Waiting => Self::Waiting,
            PairView::Number {
                name,
                number,
                confirmed,
            } => Self::Number {
                name,
                number,
                confirmed,
            },
            PairView::Done { name } => Self::Done { name },
            PairView::Failed(e) => Self::Failed { reason: e.to_string() },
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiSent {
    pub id: i64,
    pub device: String,
    pub created_at: i64,
    pub title: String,
    /// `QUEUED`, `DELIVERED`, `ACCEPTED`, `REJECTED`, `EXPIRED` or `FAILED`.
    pub state: String,
    /// How many times it couldn't be sent yet.
    pub tries: u32,
    /// Why it failed: `unpaired`, `version`, `timeout` or what the device answered.
    pub error: Option<String>,
}

impl From<&SentRequest> for FfiSent {
    fn from(s: &SentRequest) -> Self {
        Self {
            id: s.id,
            device: s.device_name.clone(),
            created_at: s.created_at,
            title: s.title.clone(),
            state: s.state.as_str().to_owned(),
            tries: s.tries,
            error: s.error.clone(),
        }
    }
}

/// Told of each device as it answers a search; implemented in Kotlin.
#[uniffi::export(with_foreign)]
pub trait DeviceFinder: Send + Sync {
    fn found(&self, device: FfiFound);
}

#[uniffi::export]
impl Core {
    pub fn devices(&self) -> Vec<FfiDevice> {
        self.service.devices().iter().map(Into::into).collect()
    }

    /// What this device is called on the others.
    pub fn device_name(&self) -> String {
        self.service.device_name()
    }

    /// An empty name goes back to the system's.
    pub fn set_device_name(&self, name: String) {
        let _guard = self.rt.enter();
        self.service.set_device_name(&name);
    }

    pub fn rename_device(&self, id: String, name: String) {
        let _guard = self.rt.enter();
        self.service.rename_device(&id, &name);
    }

    /// Whether other devices can find this one now.
    pub fn findable(&self) -> bool {
        self.service.findable()
    }

    pub fn pair_view(&self) -> FfiPairView {
        self.service.pair_view().into()
    }

    /// Whether the person saw the same number on both devices.
    pub fn answer_pairing(&self, same: bool) {
        let _guard = self.rt.enter();
        self.service.answer_pairing(same);
    }

    /// Ends the pairing under way, or puts away the result of the last one.
    pub fn cancel_pairing(&self) {
        let _guard = self.rt.enter();
        self.service.cancel_pairing();
    }

    /// Sends an `add` message to a paired device; the reason when it wasn't taken: `device`, `full`, `items` or
    /// `store`.
    pub fn send_to_device(&self, device: String, message: String) -> Option<String> {
        let _guard = self.rt.enter();
        let sent = match serde_json::from_str::<AddMessage>(&message) {
            Ok(add) => self.service.send_to_device(&device, add),
            Err(_) => Err(RefusedRequest::Items),
        };
        sent.err().map(|e| e.to_string())
    }

    /// Sends downloads in the list to a paired device, with all their options.
    pub fn send_downloads(&self, device: String, ids: Vec<i64>) -> Option<String> {
        let _guard = self.rt.enter();
        let ids: Vec<DownloadId> = ids.into_iter().map(DownloadId).collect();
        let sent = self.service.send_to_device(&device, self.service.sendable(&ids));
        sent.err().map(|e| e.to_string())
    }

    /// What was sent lately and what still waits, newest first.
    pub fn sent(&self) -> Vec<FfiSent> {
        self.service.sent().iter().map(Into::into).collect()
    }

    pub fn retry_sent(&self, id: i64) {
        let _guard = self.rt.enter();
        self.service.retry_sent(id);
    }

    /// Takes back something not sent yet.
    pub fn cancel_sent(&self, id: i64) -> bool {
        let _guard = self.rt.enter();
        self.service.cancel_sent(id)
    }

    /// Asks the devices whose answers are missing.
    pub fn refresh_sent(&self) {
        let _guard = self.rt.enter();
        self.service.refresh_sent();
    }
}

/// These run to their end on the core's own runtime, also when Kotlin stops waiting for them.
#[uniffi::export(async_runtime = "tokio")]
impl Core {
    /// Lets other devices find this one for a few minutes, or no longer. Only an action of the person may turn it on.
    pub async fn set_findable(&self, on: bool, version: String) -> Result<(), CoreError> {
        let service = self.service.clone();
        self.rt
            .spawn(async move { service.set_findable(on, &service.device_name(), &version).await })
            .await
            .map_err(failed)?
            .map_err(failed)?;
        Ok(())
    }

    /// Looks for devices on the local network; the reason when it couldn't.
    pub async fn find_devices(&self, finder: Arc<dyn DeviceFinder>) -> Option<String> {
        let service = self.service.clone();
        let search = async move { service.find_devices(|f| finder.found(f.into())).await };
        let done = self.rt.spawn(search).await.ok()?;
        done.err().map(|e| e.to_string())
    }

    /// Pairs with the device at a local address; the reason when it failed. Meanwhile `pair_view` has the number.
    pub async fn pair_with(&self, address: String) -> Option<String> {
        let service = self.service.clone();
        let done = self
            .rt
            .spawn(async move { service.pair_with(&address).await })
            .await
            .ok()?;
        done.err().map(|e| e.to_string())
    }

    /// Removes the device here, and there if it can be reached.
    pub async fn forget_device(&self, id: String) {
        let service = self.service.clone();
        let _ = self.rt.spawn(async move { service.forget_device(&id).await }).await;
    }
}
