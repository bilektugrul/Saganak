//! What paired devices tell each other.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use super::book::DeviceKind;
use super::client::Answered;
use super::pair::{PairError, Step};
use super::{HELLO, PAIR};
use crate::service::DownloadService;

/// Raised when an older version could no longer understand the messages.
pub(super) const VERSION: u32 = 1;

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
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(super) enum Note {
    /// Says where and what the sender is now.
    Hello { name: String, kind: DeviceKind, port: u16 },
    /// The sender no longer knows this device.
    Forget,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Letter {
    pub v: u32,
    #[serde(flatten)]
    pub note: Note,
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
            _ => self.answer_letter(from, ip, body),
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
        match letter.note {
            Note::Hello { name, kind, port } => {
                self.note_device(from, ip, Some((&name, kind, port)));
                let (name, kind) = self.introduce();
                let told = Told {
                    name: Some(name),
                    kind: Some(kind),
                    port: self.receiver_port(),
                    ..Told::ok()
                };
                (200, told)
            }
            Note::Forget => {
                self.remove_device(from);
                (200, Told::ok())
            }
        }
    }
}
