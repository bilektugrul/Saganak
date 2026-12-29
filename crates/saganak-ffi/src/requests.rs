//! Incoming download requests, answered on the phone.

use saganak_domain::download::StorageKind;
use saganak_domain::requests::{IncomingRequest, RequestId};
use saganak_service::{AcceptHow, AcceptQueue};

use crate::Core;

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiRequest {
    pub id: i64,
    pub sender: String,
    /// `EXTENSION`, `LAN` or `DEVICE`.
    pub sender_kind: String,
    pub received_at: i64,
    pub answered_at: Option<i64>,
    /// `WAITING`, `ACCEPTED`, `REJECTED` or `EXPIRED`.
    pub state: String,
    /// `LINKS`, `STREAM`, `PAGE`, `TORRENT` or `FILES`.
    pub kind: String,
    pub title: String,
    pub hosts: String,
    pub items: u32,
    pub cookies: bool,
    pub choose: bool,
    pub local: bool,
}

impl From<&IncomingRequest> for FfiRequest {
    fn from(r: &IncomingRequest) -> Self {
        Self {
            id: r.id.0,
            sender: r.sender.name.clone(),
            sender_kind: r.sender.kind.as_str().to_owned(),
            received_at: r.received_at,
            answered_at: r.answered_at,
            state: r.state.as_str().to_owned(),
            kind: r.kind.as_str().to_owned(),
            title: r.title.clone(),
            hosts: r.hosts.clone(),
            items: r.items,
            cookies: r.cookies,
            choose: r.choose,
            local: r.local(),
        }
    }
}

/// What the person chose while accepting; the settings decide the rest.
#[derive(uniffi::Record)]
pub struct FfiAcceptHow {
    pub paused: bool,
    /// The main queue rather than `queue` or the default one.
    pub main_queue: bool,
    pub queue: Option<String>,
    /// A `StorageKind` name when a folder was chosen.
    pub kind: Option<String>,
    pub dir_ref: Option<String>,
}

impl From<FfiAcceptHow> for AcceptHow {
    fn from(h: FfiAcceptHow) -> Self {
        Self {
            paused: h.paused,
            queue: match h.queue {
                _ if h.main_queue => AcceptQueue::Main,
                Some(name) => AcceptQueue::Named(name),
                None => AcceptQueue::Default,
            },
            folder: h
                .kind
                .and_then(|k| k.parse::<StorageKind>().ok())
                .map(|k| (k, h.dir_ref)),
        }
    }
}

#[derive(uniffi::Record, Debug, PartialEq, Eq)]
pub struct FfiAccepted {
    pub accepted: u32,
    /// Those left waiting, as they need a choice first.
    pub choose: Vec<i64>,
    /// Those left waiting, as there isn't room for their files.
    pub no_room: Vec<FfiNoRoom>,
}

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FfiNoRoom {
    pub id: i64,
    /// How many bytes more are needed.
    pub missing: u64,
}

/// What a request carries, as its card shows it.
#[derive(uniffi::Record, Debug, PartialEq, Eq)]
pub struct FfiRequestLinks {
    /// The names of the first links, or of all files.
    pub names: Vec<String>,
    /// For files, how large each of them is.
    pub sizes: Vec<u64>,
    /// Its only link is already in the list.
    pub listed: bool,
}

fn ids(list: &[i64]) -> Vec<RequestId> {
    list.iter().copied().map(RequestId).collect()
}

#[uniffi::export]
impl Core {
    /// The waiting and the answered requests, newest first.
    pub fn requests(&self) -> Vec<FfiRequest> {
        let _guard = self.rt.enter();
        self.service.requests().iter().map(Into::into).collect()
    }

    pub fn request_links(&self, id: i64) -> FfiRequestLinks {
        let payload = self.service.request_payload(RequestId(id)).unwrap_or_default();
        let listed = match payload.add.items.as_slice() {
            [one] => self.service.downloads().iter().any(|d| d.url == one.link()),
            _ => false,
        };
        FfiRequestLinks {
            names: payload.names(200),
            sizes: payload.offer.iter().flat_map(|o| &o.files).map(|f| f.size).collect(),
            listed,
        }
    }

    /// The `add` message the request carries as JSON, for the add sheet; `None` for files and once it no longer waits.
    pub fn request_message(&self, id: i64) -> Option<String> {
        let mut payload = self.service.open_request(RequestId(id)).filter(|p| p.offer.is_none())?;
        if let Some(page) = payload.page {
            payload.add.items.truncate(1);
            let mut item = payload.add.items.pop().unwrap_or_default();
            item.url = page;
            payload.add.items.push(item);
        }
        serde_json::to_string(&payload.add).ok()
    }

    pub fn accept_requests(&self, ids_: Vec<i64>, how: FfiAcceptHow) -> FfiAccepted {
        let _guard = self.rt.enter();
        let done = self.service.accept_requests(&ids(&ids_), &how.into());
        FfiAccepted {
            accepted: u32::try_from(done.accepted).unwrap_or(u32::MAX),
            choose: done.choose.iter().map(|id| id.0).collect(),
            no_room: done
                .no_room
                .iter()
                .map(|(id, missing)| FfiNoRoom {
                    id: id.0,
                    missing: *missing,
                })
                .collect(),
        }
    }

    pub fn reject_requests(&self, ids_: Vec<i64>) -> u32 {
        let _guard = self.rt.enter();
        u32::try_from(self.service.reject_requests(&ids(&ids_))).unwrap_or(u32::MAX)
    }

    pub fn restore_request(&self, id: i64) -> bool {
        let _guard = self.rt.enter();
        self.service.restore_request(RequestId(id))
    }

    /// Marks a request the add sheet took as accepted.
    pub fn finish_request(&self, id: i64) -> bool {
        let _guard = self.rt.enter();
        self.service.finish_request(RequestId(id))
    }
}
