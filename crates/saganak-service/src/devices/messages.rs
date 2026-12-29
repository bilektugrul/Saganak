//! What paired devices tell each other.

use std::net::IpAddr;

use saganak_domain::requests::{RequestState, Sender, SenderKind};
use saganak_ipc::AddMessage;
use serde::{Deserialize, Serialize};

use super::book::{Device, DeviceKind};
use super::client::Answered;
use super::files::checked_files;
use super::pair::{PairError, Step};
use super::received::FileNews;
use super::{HELLO, PAIR, Seen, is_uid};
use crate::requests::{Offer, OfferedFile, RefusedRequest, RequestPayload};
use crate::service::DownloadService;

/// Raised when an older version could no longer understand the messages.
pub(super) const VERSION: u32 = 1;
/// The feature of taking files from paired devices.
const FILES: &str = "files";

/// Every answer; the fields that don't apply are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Told {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub findable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<DeviceKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    /// What became of the request that was sent: a [`RequestState`] name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Whether the one who offered files can be reached from here, which they are fetched through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reachable: Option<bool>,
    /// What became of earlier ones.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Outcome>,
    /// What the device can do, told in answer to a hello.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// It answers an offer of files that was kept.
    #[serde(skip)]
    pub offered: bool,
}

/// What the person did with a request, by the number its sender gave it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Outcome {
    pub uid: String,
    pub state: String,
}

impl Told {
    pub fn ok() -> Self {
        Self {
            ok: true,
            ..Self::default()
        }
    }

    fn failed(error: &str) -> Self {
        Self {
            error: Some(error.to_owned()),
            ..Self::default()
        }
    }

    /// The answer, or the error it names.
    pub fn read(answer: &Answered) -> Result<Self, String> {
        let told: Self = serde_json::from_slice(&answer.body).map_err(|_| "message".to_owned())?;
        if told.ok && answer.status == 200 {
            Ok(told)
        } else {
            Err(told.error.unwrap_or_else(|| "message".to_owned()))
        }
    }

    pub fn takes_files(&self) -> bool {
        takes_files(&self.features)
    }
}

fn takes_files(features: &[String]) -> bool {
    features.iter().any(|f| f == FILES)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(super) enum Note {
    /// Says where and what the sender is now.
    Hello {
        name: String,
        kind: DeviceKind,
        port: u16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        features: Vec<String>,
    },
    /// The sender no longer knows this device.
    Forget,
    /// Links to download here, once the person accepts them.
    Request { uid: String, add: Box<AddMessage> },
    /// Files the receiver may fetch from the sender's `port`, once the person accepts them.
    Offer {
        uid: String,
        port: u16,
        files: Vec<OfferedFile>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Letter {
    pub v: u32,
    #[serde(flatten)]
    pub note: Note,
    /// What became of the requests the receiver sent earlier.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Outcome>,
    /// The answers the sender got, so they needn't be told again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen: Vec<Outcome>,
    /// The offers the sender ended, by their numbers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ended: Vec<String>,
    /// How far the files are that the receiver offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub news: Vec<FileNews>,
}

/// A sender's number without the part a split request got.
fn base(uid: &str) -> &str {
    uid.split('#').next().unwrap_or(uid)
}

/// One answer for all requests a sent one was split into.
fn together(states: &[RequestState]) -> RequestState {
    [RequestState::Waiting, RequestState::Accepted, RequestState::Rejected]
        .into_iter()
        .find(|s| states.contains(s))
        .unwrap_or(RequestState::Expired)
}

pub(super) fn sender_key(device: &str) -> String {
    format!("dev:{device}")
}

/// The device a request came from, by the key of its sender.
pub(crate) fn device_of(sender: &Sender) -> Option<&str> {
    sender
        .key
        .strip_prefix("dev:")
        .filter(|_| sender.kind == SenderKind::Device)
}

impl DownloadService {
    pub(super) async fn answer_device(&self, path: &str, from: &str, ip: IpAddr, body: &[u8]) -> (u16, Told) {
        match path {
            HELLO => {
                let (name, kind) = self.introduce();
                let told = Told {
                    v: Some(VERSION),
                    findable: self.findable(),
                    name: Some(name),
                    kind: Some(kind),
                    ..Told::ok()
                };
                (200, told)
            }
            PAIR => {
                let Ok(step) = serde_json::from_slice::<Step>(body) else {
                    return (400, Told::failed("message"));
                };
                match self.answer_step(step, from, ip).await {
                    Ok(told) => (200, told),
                    Err(e @ (PairError::Closed | PairError::Refused)) => (403, Told::failed(&e.to_string())),
                    Err(e) => (409, Told::failed(&e.to_string())),
                }
            }
            _ => {
                let (status, mut told) = self.answer_letter(from, ip, body);
                if told.offered {
                    told.reachable = Some(self.reaches(from).await);
                }
                (status, told)
            }
        }
    }

    fn answer_letter(&self, from: &str, ip: IpAddr, body: &[u8]) -> (u16, Told) {
        // It may have been removed while its message was read.
        if !self.knows_device(from) {
            return (403, Told::failed("unpaired"));
        }
        let version = serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v.get("v")?.as_u64());
        if version.is_some_and(|v| v != u64::from(VERSION)) {
            return (400, Told::failed("version"));
        }
        let Ok(letter) = serde_json::from_slice::<Letter>(body) else {
            return (400, Told::failed("message"));
        };
        let seen = match &letter.note {
            Note::Hello {
                name,
                kind,
                port,
                features,
            } => Seen {
                name: Some(name),
                kind: Some(*kind),
                port: Some(*port),
                files: Some(takes_files(features)),
            },
            Note::Offer { port, .. } => Seen {
                port: Some(*port),
                ..Seen::default()
            },
            _ => Seen::default(),
        };
        self.note_device(from, ip, seen);
        self.inner.devices.heard.send_modify(|n| *n += 1);
        self.inner.wake_parked(Some(from));
        let Some(device) = self.devices().into_iter().find(|d| d.id == from) else {
            return (403, Told::failed("unpaired"));
        };
        self.answers_seen(from, &letter.seen);
        self.take_answers(&device, &letter.answers);
        self.take_news(&device, &letter.news);
        self.take_ended(&device, &letter.ended);
        self.hurry_sent(from);
        if self.has_news(from) {
            self.inner.devices.wake.notify_one();
        }
        let (status, mut told) = match letter.note {
            Note::Hello { .. } => {
                let (name, kind) = self.introduce();
                let told = Told {
                    name: Some(name),
                    kind: Some(kind),
                    port: self.receiver_port(),
                    features: vec![FILES.to_owned()],
                    ..Told::ok()
                };
                (200, told)
            }
            Note::Forget => {
                self.remove_device(from);
                return (200, Told::ok());
            }
            Note::Request { .. } | Note::Offer { .. } if !self.settings().receive_links => (503, Told::failed("off")),
            Note::Request { uid, add } => self.receive_from_device(&device, &uid, *add),
            Note::Offer { uid, files, .. } => self.receive_offer(&device, &uid, files),
        };
        // It has just been told what became of this one; the rest goes along.
        told.answers = self.due_answers(from);
        (status, told)
    }

    fn receive_from_device(&self, device: &Device, uid: &str, add: AddMessage) -> (u16, Told) {
        if !is_uid(uid) {
            return (400, Told::failed("message"));
        }
        #[cfg(feature = "torrent")]
        let Some(add) = self.with_magnets(add) else {
            return (400, Told::failed("items"));
        };
        let payload = RequestPayload {
            add,
            ..RequestPayload::default()
        };
        self.keep_sent(device, uid, payload)
    }

    fn receive_offer(&self, device: &Device, uid: &str, files: Vec<OfferedFile>) -> (u16, Told) {
        if !is_uid(uid) {
            return (400, Told::failed("message"));
        }
        let Some(files) = checked_files(files) else {
            return (400, Told::failed("files"));
        };
        let payload = RequestPayload {
            offer: Some(Offer {
                uid: uid.to_owned(),
                files,
            }),
            ..RequestPayload::default()
        };
        let (status, told) = self.keep_sent(device, uid, payload);
        let offered = told.ok;
        (status, Told { offered, ..told })
    }

    fn keep_sent(&self, device: &Device, uid: &str, payload: RequestPayload) -> (u16, Told) {
        let sender = Sender {
            kind: SenderKind::Device,
            key: sender_key(&device.id),
            name: device.name.clone(),
        };
        match self.receive_request(sender, Some(uid), payload) {
            Ok(_) => {
                let states: Vec<RequestState> = self
                    .numbered(&device.id)
                    .iter()
                    .filter(|(u, _, _)| base(u) == uid)
                    .map(|(_, state, _)| *state)
                    .collect();
                let told = Told {
                    state: Some(together(&states).as_str().to_owned()),
                    ..Told::ok()
                };
                (200, told)
            }
            Err(e) => (
                if e == RefusedRequest::Items { 400 } else { 503 },
                Told::failed(&e.to_string()),
            ),
        }
    }

    pub(super) fn hello(&self) -> Note {
        let (name, kind) = self.introduce();
        Note::Hello {
            name,
            kind,
            port: self.receiver_port().unwrap_or(0),
            features: vec![FILES.to_owned()],
        }
    }

    /// The device's requests here: their numbers, states and whether the device is still to be told.
    fn numbered(&self, device: &str) -> Vec<(String, RequestState, bool)> {
        let read = self.inner.db.requests().numbered(&sender_key(device));
        read.unwrap_or_else(|e| {
            self.sent_failed(&e);
            Vec::new()
        })
    }

    /// What the device is still to be told about its requests.
    pub(super) fn due_answers(&self, device: &str) -> Vec<Outcome> {
        let all = self.numbered(device);
        let mut due: Vec<&str> = all
            .iter()
            .filter(|(_, _, due)| *due)
            .map(|(uid, _, _)| base(uid))
            .collect();
        due.sort_unstable();
        due.dedup();
        due.into_iter()
            .map(|uid| {
                let states: Vec<RequestState> = all
                    .iter()
                    .filter(|(u, _, _)| base(u) == uid)
                    .map(|(_, s, _)| *s)
                    .collect();
                Outcome {
                    uid: uid.to_owned(),
                    state: together(&states).as_str().to_owned(),
                }
            })
            .collect()
    }

    /// The device got these answers; one that changed meanwhile is told again.
    pub(super) fn answers_seen(&self, device: &str, seen: &[Outcome]) {
        if seen.is_empty() {
            return;
        }
        for due in self.due_answers(device) {
            if seen.contains(&due)
                && let Err(e) = self.inner.db.requests().told(&sender_key(device), &due.uid)
            {
                self.sent_failed(&e);
            }
        }
    }
}
