//! Paired devices, and the downloads sent to them.

use std::sync::Arc;

use saganak_domain::download::DownloadId;
use saganak_domain::requests::{SentFile, SentRequest, SentState};
use saganak_ipc::{AddMessage, Item};
use saganak_service::{
    Device, DeviceKind, Found, PairView, RefusedFiles, SendingStats, ShareFile, sendable_item, sendable_torrent,
};

use crate::records::FfiDownload;
use crate::{Core, CoreError, failed};

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfiDeviceKind {
    Computer,
    Phone,
    Windows,
    Linux,
    Mac,
}

impl From<DeviceKind> for FfiDeviceKind {
    fn from(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Computer => Self::Computer,
            DeviceKind::Phone => Self::Phone,
            DeviceKind::Windows => Self::Windows,
            DeviceKind::Linux => Self::Linux,
            DeviceKind::Mac => Self::Mac,
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiDevice {
    pub id: String,
    pub name: String,
    pub kind: FfiDeviceKind,
    pub seen_at: i64,
    /// Whether it can receive files; `None` while that isn't known.
    pub files: Option<bool>,
}

impl From<&Device> for FfiDevice {
    fn from(d: &Device) -> Self {
        Self {
            id: d.id.clone(),
            name: d.name.clone(),
            kind: d.kind.into(),
            seen_at: d.seen_at,
            files: d.files,
        }
    }
}

/// A device seen on the network.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiFound {
    pub address: String,
    /// `None` while it can't be paired with.
    pub name: Option<String>,
    pub kind: FfiDeviceKind,
}

impl From<Found> for FfiFound {
    fn from(f: Found) -> Self {
        Self {
            address: f.address.to_string(),
            name: f.name,
            kind: f.kind.unwrap_or_default().into(),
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
    pub device_id: String,
    pub device: String,
    pub created_at: i64,
    pub title: String,
    /// `QUEUED`, `DELIVERED`, `ACCEPTED`, `REJECTED`, `EXPIRED`, `FAILED`, or `DONE` and `STOPPED` for files.
    pub state: String,
    /// How many times it couldn't be sent yet.
    pub tries: u32,
    /// Why it failed: `unpaired`, `version`, `timeout` or what the device answered.
    pub error: Option<String>,
    /// Only for files.
    pub offer: Option<FfiSentOffer>,
}

/// What files sent to a device add up to.
#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FfiSentOffer {
    pub files: u32,
    pub size: u64,
    pub done: u64,
    pub paused: bool,
    pub failed: bool,
    /// The rule of this network keeps them from going.
    pub held: bool,
    /// They have to be picked again to be sent again.
    pub pick: bool,
    /// Paused on this device, while `paused` is at the receiver.
    pub on_hold: bool,
}

/// One of the files sent to a device.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiSentFile {
    pub name: String,
    pub size: u64,
    pub done: u64,
    /// `WAITING`, `RUNNING`, `PAUSED`, `FAILED`, `DONE`, `CANCELLED` or `LOST`.
    pub state: String,
    pub error: Option<String>,
    /// Where it is on this device.
    pub place: String,
}

impl From<SentFile> for FfiSentFile {
    fn from(f: SentFile) -> Self {
        Self {
            name: f.name,
            size: f.size,
            done: f.done,
            state: f.state.as_str().to_owned(),
            error: f.error,
            place: f.place,
        }
    }
}

/// A file to send that is kept open.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiShareFile {
    pub place: String,
    pub name: String,
    pub size: u64,
}

/// Files on their way to a device.
#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FfiSending {
    /// That of [`FfiSent`].
    pub id: i64,
    pub done: u64,
    pub total: u64,
    /// Bytes per second.
    pub speed: u64,
    /// Whether a connection carries one of them now.
    pub connected: bool,
}

impl From<(&i64, &SendingStats)> for FfiSending {
    fn from((id, s): (&i64, &SendingStats)) -> Self {
        Self {
            id: *id,
            done: s.done,
            total: s.total,
            speed: s.speed,
            connected: s.connected,
        }
    }
}

/// Why no files were sent.
#[derive(uniffi::Record, Debug, PartialEq, Eq)]
pub struct FfiRefusedFiles {
    /// `device`, `old`, `many`, `full`, `unreadable` or `store`.
    pub reason: String,
    /// The one that can't be read.
    pub file: Option<String>,
}

impl From<RefusedFiles> for FfiRefusedFiles {
    fn from(r: RefusedFiles) -> Self {
        Self {
            reason: r.to_string(),
            file: match r {
                RefusedFiles::Unreadable(name) => Some(name),
                _ => None,
            },
        }
    }
}

impl From<&SentRequest> for FfiSent {
    fn from(s: &SentRequest) -> Self {
        Self {
            id: s.id,
            device_id: s.device_id.clone(),
            device: s.device_name.clone(),
            created_at: s.created_at,
            title: s.title.clone(),
            state: s.state.as_str().to_owned(),
            tries: s.tries,
            error: s.error.clone(),
            offer: s.offer.map(|o| FfiSentOffer {
                files: o.files,
                size: o.size,
                done: o.done,
                paused: o.paused,
                failed: o.failed,
                held: false,
                pick: false,
                on_hold: o.on_hold,
            }),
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

    /// Sends new links to a paired device, which picks the folder, the queue and unknown names itself. The reason when
    /// they weren't taken: `device`, `full`, `items` or `store`.
    pub fn send_new(&self, device: String, downloads: Vec<FfiDownload>) -> Option<String> {
        let items = downloads.into_iter().map(|d| {
            let named = d.user_named || d.probed || d.page.is_some();
            let item = sendable_item(d.into());
            Item {
                file_name: item.file_name.filter(|_| named),
                ..item
            }
        });
        self.send_items(&device, items.collect())
    }

    /// Sends a torrent: its magnet or web link, and its file when there is one.
    pub fn send_torrent(&self, device: String, url: String, file: Option<Vec<u8>>) -> Option<String> {
        let item = Item {
            url,
            torrent: file.as_deref().and_then(sendable_torrent),
            ..Item::default()
        };
        self.send_items(&device, vec![item])
    }

    /// Sends downloads in the list to a paired device, with all their options.
    pub fn send_downloads(&self, device: String, ids: Vec<i64>) -> Option<String> {
        let _guard = self.rt.enter();
        let ids: Vec<DownloadId> = ids.into_iter().map(DownloadId).collect();
        let sent = self.service.send_to_device(&device, self.service.sendable(&ids));
        sent.err().map(|e| e.to_string())
    }

    /// Sends the files of finished downloads to a paired device.
    pub fn send_files_of(&self, device: String, ids: Vec<i64>) -> Option<FfiRefusedFiles> {
        let _guard = self.rt.enter();
        let ids: Vec<DownloadId> = ids.into_iter().map(DownloadId).collect();
        let files = self.service.shareable(&ids);
        let sent = files.and_then(|files| self.service.send_files(&device, files));
        sent.err().map(Into::into)
    }

    /// Keeps a file another app handed over open to be sent, and takes its descriptor over; `None` when it isn't a
    /// plain file.
    pub fn hold_shared(&self, fd: i32, name: String) -> Option<FfiShareFile> {
        let file = crate::host::file_of(fd);
        let meta = file.metadata().ok().filter(std::fs::Metadata::is_file)?;
        Some(FfiShareFile {
            place: self.service.hold_file(file),
            name,
            size: meta.len(),
        })
    }

    /// Closes files kept open, but for those a device still fetches.
    pub fn release_shared(&self, places: Vec<String>) {
        self.service.release_files(places.iter().map(String::as_str));
    }

    /// Sends files kept open to a paired device.
    pub fn send_files(&self, device: String, files: Vec<FfiShareFile>) -> Option<FfiRefusedFiles> {
        let _guard = self.rt.enter();
        let files = files.into_iter().map(|f| ShareFile {
            place: f.place,
            name: f.name,
        });
        self.service.send_files(&device, files.collect()).err().map(Into::into)
    }

    /// Whether files are offered to a device that hasn't fetched them all.
    pub fn offers_open(&self) -> bool {
        self.service.offers_open()
    }

    /// What was sent lately and what still waits, newest first.
    pub fn sent(&self) -> Vec<FfiSent> {
        let shown = |s: &SentRequest| {
            let mut shown = FfiSent::from(s);
            if let Some(offer) = &mut shown.offer {
                offer.held = s.state == SentState::Accepted && self.service.sending_held(&s.device_id);
                offer.pick = self.service.must_pick(s);
            }
            shown
        };
        self.service.sent().iter().map(shown).collect()
    }

    /// The files of something sent, in the order they were chosen.
    pub fn sent_files(&self, id: i64) -> Vec<FfiSentFile> {
        self.service.sent_files(id).into_iter().map(Into::into).collect()
    }

    /// Holds the files of an accepted offer back until they are resumed.
    pub fn pause_sent(&self, id: i64) -> bool {
        let _guard = self.rt.enter();
        self.service.pause_sent(id)
    }

    pub fn resume_sent(&self, id: i64) -> bool {
        let _guard = self.rt.enter();
        self.service.resume_sent(id)
    }

    /// Takes sent files out of the list, ending what isn't over. The files themselves are never touched.
    pub fn remove_sent(&self, ids: Vec<i64>) {
        let _guard = self.rt.enter();
        self.service.remove_sent(&ids);
    }

    /// Takes offered files back; what is already there stays there.
    pub fn stop_sent(&self, id: i64) -> bool {
        let _guard = self.rt.enter();
        self.service.stop_sent(id)
    }

    /// Offers the files of something sent once more, without those that arrived.
    pub fn send_again(&self, id: i64) -> Option<FfiRefusedFiles> {
        let _guard = self.rt.enter();
        self.service.send_again(id).err().map(Into::into)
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

impl Core {
    fn send_items(&self, device: &str, items: Vec<Item>) -> Option<String> {
        let _guard = self.rt.enter();
        let add = AddMessage {
            items,
            ..AddMessage::default()
        };
        self.service.send_to_device(device, add).err().map(|e| e.to_string())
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
