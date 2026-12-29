//! Pairing: both screens show the same six digits and the person confirms them on both.
//!
//! This is the numeric comparison of Bluetooth pairing on top of TLS connections whose ends have proved their keys.
//! The device that starts commits to a random value before it sees the other's, then opens it; the digits come from
//! both keys and both values. Someone in between has other keys towards each side and can't pick a value that makes the
//! digits match, so a try succeeds once in a million, and only a few may be started while the page is open.

use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

use ring::rand::{SecureRandom, SystemRandom};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_engine::now_ms;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::book::{Device, DeviceKind};
use super::client::{self, ClientError};
use super::messages::{Told, VERSION};
use super::tls::Identity;
use super::{HELLO, MAX_DEVICES, MAX_NAME, PAIR, from_hex, to_hex};
use crate::requests::clean_text;
use crate::service::{DownloadService, lock};

/// How long this device can be found once its page is open.
const WINDOW: Duration = Duration::from_mins(5);
/// Pairings that may be started in that time. Without it, someone could start over until the digits match.
const MAX_STARTS: u32 = 5;
/// How long the other device gets to open its value.
const OPEN: Duration = Duration::from_secs(30);
/// How long the person gets to compare the numbers.
const COMPARE: Duration = Duration::from_secs(120);
/// How long the starting device gets to finish after the number was confirmed here.
const FINISH: Duration = Duration::from_secs(180);
const REPLY: Duration = Duration::from_secs(10);

type Value = [u8; 32];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PairView {
    #[default]
    Idle,
    /// The other device was asked and hasn't answered yet.
    Waiting,
    /// To compare with what the other device shows; `confirmed` once the person said here that it is the same.
    Number {
        name: String,
        number: String,
        confirmed: bool,
    },
    Done {
        name: String,
    },
    Failed(PairError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    /// The other device doesn't have its page open.
    #[error("closed")]
    Closed,
    #[error("busy")]
    Busy,
    #[error("refused")]
    Refused,
    #[error("timeout")]
    Timeout,
    #[error("unreachable")]
    Unreachable,
    #[error("version")]
    Version,
    /// There is no room for another device.
    #[error("full")]
    Full,
    #[error("store")]
    Store,
    /// Not an address on the local network.
    #[error("address")]
    Address,
    #[error("network")]
    NoNetwork,
}

impl PairError {
    fn from_reply(error: &str) -> Self {
        [
            Self::Closed,
            Self::Busy,
            Self::Timeout,
            Self::Version,
            Self::Full,
            Self::Store,
        ]
        .into_iter()
        .find(|e| e.to_string() == error)
        .unwrap_or(Self::Refused)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "lowercase")]
pub(super) enum Step {
    Start {
        v: u32,
        name: String,
        kind: DeviceKind,
        /// Where the starting device listens; 0 when it doesn't.
        port: u16,
        commit: String,
    },
    Open {
        session: String,
        nonce: String,
    },
    Done {
        session: String,
    },
    Cancel {
        session: String,
    },
}

struct Window {
    until: Instant,
    starts: u32,
}

/// The pairing under way.
struct Talk {
    session: String,
    /// The other device, as it will be kept.
    device: Device,
    /// Its commitment, when it started the pairing.
    commit: Option<Value>,
    /// This side's random value.
    nonce: Value,
    /// The person was shown the number.
    shown: bool,
    /// Whether the person said the numbers are the same; dropped when the pairing ends.
    agreed: watch::Sender<bool>,
    until: Instant,
}

#[derive(Default)]
pub(super) struct Pairing {
    window: Option<Window>,
    talk: Option<Talk>,
    view: PairView,
    /// The session finished last and with whom, as its last message may come twice.
    finished: Option<(String, String)>,
}

impl Pairing {
    fn tidy(&mut self, now: Instant) {
        if self.window.as_ref().is_some_and(|w| w.until <= now) {
            self.window = None;
        }
        if self.talk.as_ref().is_some_and(|t| t.until <= now) {
            self.talk = None;
        }
    }

    pub fn findable(&self) -> bool {
        self.window.as_ref().is_some_and(|w| w.until > Instant::now())
    }

    pub fn active(&self) -> bool {
        self.findable() || self.talk.as_ref().is_some_and(|t| t.until > Instant::now())
    }

    pub fn forget(&mut self, id: &str) {
        self.finished.take_if(|(_, f)| f == id);
    }

    pub fn with(&self, id: &str) -> bool {
        self.talk.as_ref().is_some_and(|t| t.device.id == id) || self.finished.as_ref().is_some_and(|(_, f)| f == id)
    }

    fn talk_with(&mut self, session: &str, id: &str) -> Option<&mut Talk> {
        self.talk.as_mut().filter(|t| t.session == session && t.device.id == id)
    }

    /// Shows the number at the device that started; `None` when the person gave up meanwhile.
    fn show(
        &mut self,
        session: &str,
        id: &str,
        name: String,
        kind: DeviceKind,
        view: PairView,
    ) -> Option<watch::Receiver<bool>> {
        let talk = self.talk.as_mut().filter(|t| t.session == session)?;
        talk.shown = true;
        talk.device = Device {
            id: id.to_owned(),
            name,
            kind,
            ..talk.device.clone()
        };
        self.view = view;
        Some(talk.agreed.subscribe())
    }

    /// Ends the pairing `session`, unless another one took its place.
    fn end(&mut self, session: &str, view: PairView) -> Option<Talk> {
        let talk = self.talk.take_if(|t| t.session == session)?;
        if talk.shown || view != PairView::Idle {
            self.view = view;
        }
        Some(talk)
    }
}

pub(super) fn random() -> Result<Value, PairError> {
    let mut out = [0; 32];
    SystemRandom::new().fill(&mut out).map_err(|_| PairError::Store)?;
    Ok(out)
}

/// What the starting device sends before it sees the other's random value.
pub(super) fn commitment(starting: &Value, asked: &Value, nonce: &Value) -> Value {
    Sha256::new()
        .chain_update(b"saganak-commit-1")
        .chain_update(starting)
        .chain_update(asked)
        .chain_update(nonce)
        .finalize()
        .into()
}

/// The six digits both devices show.
fn number(starting: &Value, asked: &Value, starting_nonce: &Value, asked_nonce: &Value) -> u32 {
    let hash = Sha256::new()
        .chain_update(b"saganak-number-1")
        .chain_update(starting)
        .chain_update(asked)
        .chain_update(starting_nonce)
        .chain_update(asked_nonce)
        .finalize();
    let first = hash.iter().take(8).fold(0_u64, |n, b| n << 8 | u64::from(*b));
    u32::try_from(first % 1_000_000).unwrap_or_default()
}

/// What to call a device that didn't say its name.
fn name_or_address(name: &str, ip: IpAddr) -> String {
    let name = clean_text(name, MAX_NAME);
    if name.is_empty() { ip.to_string() } else { name }
}

fn shown_number(n: u32) -> String {
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// An address on the local network as a person writes it, with or without a port.
fn local_address(text: &str) -> Result<SocketAddrV4, PairError> {
    let text = text.trim();
    let address = text
        .parse::<SocketAddrV4>()
        .or_else(|_| {
            text.parse::<Ipv4Addr>()
                .map(|ip| SocketAddrV4::new(ip, saganak_ipc::lan::DEFAULT_PORT))
        })
        .map_err(|_| PairError::Address)?;
    let ip = address.ip();
    if (ip.is_private() || ip.is_loopback()) && address.port() != 0 {
        Ok(address)
    } else {
        Err(PairError::Address)
    }
}

fn address_of(ip: IpAddr, port: u16) -> Option<SocketAddrV4> {
    match ip {
        IpAddr::V4(ip) if port != 0 => Some(SocketAddrV4::new(ip, port)),
        _ => None,
    }
}

impl DownloadService {
    /// Lets other devices find this one for a few minutes, while the page of devices is open; closing it also ends a
    /// pairing under way. Starts or stops the receiver as needed.
    pub async fn set_findable(&self, on: bool, name: &str, version: &str) -> std::io::Result<Option<u16>> {
        let opened = {
            let mut p = lock(&self.inner.devices.pairing);
            p.tidy(Instant::now());
            if on {
                let fresh = p.window.is_none();
                if fresh {
                    p.window = Some(Window {
                        until: Instant::now() + WINDOW,
                        starts: 0,
                    });
                    p.view = PairView::Idle;
                }
                fresh
            } else {
                p.window = None;
                p.talk = None;
                p.view = PairView::Idle;
                false
            }
        };
        if on && self.device_key().is_none() {
            lock(&self.inner.devices.pairing).window = None;
            return Err(std::io::Error::other("no key"));
        }
        if opened {
            let service = self.downgrade();
            self.inner.devices.rt.spawn(async move {
                tokio::time::sleep(WINDOW).await;
                if let Some(service) = service.upgrade() {
                    service.devices_changed();
                }
            });
        }
        let port = self.start_receiver(name, version).await;
        self.devices_changed();
        port
    }

    pub fn findable(&self) -> bool {
        lock(&self.inner.devices.pairing).findable()
    }

    pub fn pair_view(&self) -> PairView {
        lock(&self.inner.devices.pairing).view.clone()
    }

    /// Whether the person saw the same number on both devices.
    pub fn answer_pairing(&self, same: bool) {
        if !same {
            return self.cancel_pairing();
        }
        let waits_for = {
            let mut p = lock(&self.inner.devices.pairing);
            let Some(talk) = p.talk.as_mut().filter(|t| t.shown && t.until > Instant::now()) else {
                return;
            };
            talk.until = Instant::now() + FINISH;
            talk.agreed.send_replace(true);
            let waits_for = talk.commit.is_some().then(|| talk.session.clone());
            if let PairView::Number { confirmed, .. } = &mut p.view {
                *confirmed = true;
            }
            waits_for
        };
        if let Some(session) = waits_for {
            let service = self.downgrade();
            self.inner.devices.rt.spawn(async move {
                tokio::time::sleep(FINISH).await;
                if let Some(service) = service.upgrade() {
                    service.end_pairing(&session, PairView::Failed(PairError::Timeout));
                }
            });
        }
        self.devices_changed();
    }

    /// Ends the pairing under way, or puts away the result of the last one.
    pub fn cancel_pairing(&self) {
        {
            let mut p = lock(&self.inner.devices.pairing);
            p.talk = None;
            p.view = PairView::Idle;
        }
        self.devices_changed();
    }

    fn end_pairing(&self, session: &str, view: PairView) {
        if lock(&self.inner.devices.pairing).end(session, view).is_some() {
            self.devices_changed();
        }
    }

    // --- The device that was asked -----------------------------------------------------------------------------

    pub(super) async fn answer_step(&self, step: Step, from: &str, ip: IpAddr) -> Result<Told, PairError> {
        let told = match step {
            Step::Start {
                v,
                name,
                kind,
                port,
                commit,
            } => {
                let device = Device {
                    id: from.to_owned(),
                    name: name_or_address(&name, ip),
                    kind,
                    address: address_of(ip, port),
                    seen_at: now_ms(),
                    renamed: false,
                    files: None,
                };
                self.step_start(v, device, &commit)
            }
            Step::Open { session, nonce } => self.step_open(&session, from, &nonce).await,
            Step::Done { session } => self.step_done(&session, from),
            Step::Cancel { session } => {
                let known = lock(&self.inner.devices.pairing).talk_with(&session, from).is_some();
                if known {
                    self.end_pairing(&session, PairView::Failed(PairError::Refused));
                }
                Ok(Told::ok())
            }
        };
        self.devices_changed();
        told
    }

    fn step_start(&self, v: u32, device: Device, commit: &str) -> Result<Told, PairError> {
        if v != VERSION {
            return Err(PairError::Version);
        }
        let commit = from_hex(commit).ok_or(PairError::Refused)?;
        self.room_for(&device.id)?;
        let (session, nonce) = (to_hex(&random()?), random()?);
        let mut p = lock(&self.inner.devices.pairing);
        let now = Instant::now();
        p.tidy(now);
        if p.talk.is_some() && p.window.is_some() {
            return Err(PairError::Busy);
        }
        let Some(window) = p.window.as_mut() else {
            return Err(PairError::Closed);
        };
        window.starts += 1;
        if window.starts > MAX_STARTS {
            p.window = None;
            return Err(PairError::Closed);
        }
        p.talk = Some(Talk {
            session: session.clone(),
            device,
            commit: Some(commit),
            nonce,
            shown: false,
            agreed: watch::Sender::new(false),
            until: now + OPEN,
        });
        drop(p);
        let (name, kind) = self.introduce();
        Ok(Told {
            session: Some(session),
            nonce: Some(to_hex(&nonce)),
            name: Some(name),
            kind: Some(kind),
            ..Told::ok()
        })
    }

    async fn step_open(&self, session: &str, from: &str, nonce: &str) -> Result<Told, PairError> {
        let me = self.known_key().ok_or(PairError::Refused)?;
        let mut agreed = {
            let mut p = lock(&self.inner.devices.pairing);
            p.tidy(Instant::now());
            let (starting, asked) = (from_hex(from), from_hex(&me.id));
            let talk = p
                .talk_with(session, from)
                .filter(|t| !t.shown)
                .ok_or(PairError::Refused)?;
            let opened = match (starting, asked, from_hex(nonce), talk.commit) {
                (Some(a), Some(b), Some(n), Some(commit)) if commitment(&a, &b, &n) == commit => {
                    Some(number(&a, &b, &n, &talk.nonce))
                }
                _ => None,
            };
            let Some(number) = opened else {
                p.end(session, PairView::Idle);
                return Err(PairError::Refused);
            };
            talk.shown = true;
            talk.until = Instant::now() + COMPARE;
            let (name, agreed) = (talk.device.name.clone(), talk.agreed.subscribe());
            p.view = PairView::Number {
                name,
                number: shown_number(number),
                confirmed: false,
            };
            agreed
        };
        self.devices_changed();
        match tokio::time::timeout(COMPARE, agreed.wait_for(|yes| *yes)).await {
            Ok(Ok(_)) => Ok(Told::ok()),
            Ok(Err(_)) => Err(PairError::Refused),
            Err(_) => {
                self.end_pairing(session, PairView::Failed(PairError::Timeout));
                Err(PairError::Timeout)
            }
        }
    }

    fn step_done(&self, session: &str, from: &str) -> Result<Told, PairError> {
        let mut p = lock(&self.inner.devices.pairing);
        if p.finished.as_ref().is_some_and(|(s, id)| s == session && id == from) {
            return Ok(Told::ok());
        }
        p.tidy(Instant::now());
        let confirmed = p.talk_with(session, from).is_some_and(|t| *t.agreed.borrow());
        if !confirmed {
            return Err(PairError::Refused);
        }
        self.finish(&mut p, session)?;
        Ok(Told::ok())
    }

    /// Keeps the device both sides confirmed; the caller holds the pairing.
    fn finish(&self, p: &mut Pairing, session: &str) -> Result<(), PairError> {
        let talk = p.end(session, PairView::Idle).ok_or(PairError::Refused)?;
        let (id, name) = (talk.device.id.clone(), talk.device.name.clone());
        if let Err(e) = self.keep_device(talk.device) {
            p.view = PairView::Failed(e);
            return Err(e);
        }
        p.finished = Some((session.to_owned(), id));
        p.view = PairView::Done { name: name.clone() };
        self.inner.log.say(
            LogLevel::Info,
            LogCategory::Network,
            None,
            "log_device_paired",
            &[&name],
            None,
        );
        Ok(())
    }

    // --- The device that starts --------------------------------------------------------------------------------

    /// Pairs with the device at `address`, a local IPv4 address with or without a port. Ends once the person answered
    /// on both devices; meanwhile [`Self::pair_view`] has the number to compare.
    pub async fn pair_with(&self, address: &str) -> Result<(), PairError> {
        let address = local_address(address)?;
        let me = self.device_key().ok_or(PairError::Store)?;
        let session = to_hex(&random()?);
        let nonce = random()?;
        {
            let mut p = lock(&self.inner.devices.pairing);
            p.tidy(Instant::now());
            if p.talk.is_some() {
                return Err(PairError::Busy);
            }
            p.view = PairView::Waiting;
            p.talk = Some(Talk {
                session: session.clone(),
                device: Device {
                    id: String::new(),
                    name: String::new(),
                    kind: DeviceKind::default(),
                    address: Some(address),
                    seen_at: now_ms(),
                    renamed: false,
                    files: None,
                },
                commit: None,
                nonce,
                shown: false,
                agreed: watch::Sender::new(false),
                until: Instant::now() + FINISH,
            });
        }
        self.devices_changed();
        let result = self.pair_at(&me, address, &session, &nonce).await;
        if let Err(e) = result {
            self.end_pairing(&session, PairView::Failed(e));
        }
        self.devices_changed();
        result
    }

    async fn pair_at(
        &self,
        me: &Identity,
        address: SocketAddrV4,
        session: &str,
        nonce: &Value,
    ) -> Result<(), PairError> {
        let hello = client::send(me, address, None, HELLO, None, REPLY)
            .await
            .map_err(|_| PairError::Unreachable)?;
        if hello.id == me.id {
            return Err(PairError::Unreachable);
        }
        let told = Told::read(&hello).map_err(|e| match e.as_str() {
            "unpaired" => PairError::Closed,
            other => PairError::from_reply(other),
        })?;
        match (told.v, told.findable) {
            (Some(VERSION), true) => {}
            (Some(VERSION), false) => return Err(PairError::Closed),
            _ => return Err(PairError::Version),
        }
        self.room_for(&hello.id)?;
        let (a, b) = (
            from_hex(&me.id).ok_or(PairError::Store)?,
            from_hex(&hello.id).ok_or(PairError::Refused)?,
        );
        let (name, kind) = self.introduce();
        let start = Step::Start {
            v: VERSION,
            name,
            kind,
            port: self.receiver_port().unwrap_or(0),
            commit: to_hex(&commitment(&a, &b, nonce)),
        };
        let told = ask(me, address, &hello.id, &start, REPLY).await?;
        let there = told.session.ok_or(PairError::Refused)?;
        let theirs = told.nonce.as_deref().and_then(from_hex).ok_or(PairError::Refused)?;
        let agreed = {
            let name = name_or_address(&told.name.unwrap_or_default(), IpAddr::V4(*address.ip()));
            let shown = PairView::Number {
                name: name.clone(),
                number: shown_number(number(&a, &b, nonce, &theirs)),
                confirmed: false,
            };
            lock(&self.inner.devices.pairing).show(session, &hello.id, name, told.kind.unwrap_or_default(), shown)
        };
        let Some(agreed) = agreed else {
            self.give_up(me, address, &hello.id, there).await;
            return Err(PairError::Refused);
        };
        self.devices_changed();
        let open = Step::Open {
            session: there.clone(),
            nonce: to_hex(nonce),
        };
        if let Err(e) = both_agree(me, address, &hello.id, &open, agreed).await {
            self.give_up(me, address, &hello.id, there).await;
            return Err(e);
        }
        finish_there(me, address, &hello.id, there).await?;
        let mut p = lock(&self.inner.devices.pairing);
        self.finish(&mut p, session)
    }

    /// Tells the other device that nothing comes of it.
    async fn give_up(&self, me: &Identity, address: SocketAddrV4, id: &str, session: String) {
        let _ = ask(me, address, id, &Step::Cancel { session }, REPLY).await;
    }

    fn room_for(&self, id: &str) -> Result<(), PairError> {
        let devices = self.devices();
        if devices.len() >= MAX_DEVICES && devices.iter().all(|d| d.id != id) {
            Err(PairError::Full)
        } else {
            Ok(())
        }
    }
}

/// Opens this side's value and waits until the person confirmed the number on both devices.
async fn both_agree(
    me: &Identity,
    address: SocketAddrV4,
    id: &str,
    open: &Step,
    mut agreed: watch::Receiver<bool>,
) -> Result<(), PairError> {
    let there = ask(me, address, id, open, COMPARE + REPLY);
    let here = async {
        agreed
            .wait_for(|yes| *yes)
            .await
            .map(|_| ())
            .map_err(|_| PairError::Refused)
    };
    tokio::time::timeout(COMPARE + REPLY, async { tokio::try_join!(there, here) })
        .await
        .map_err(|_| PairError::Timeout)?
        .map(|_| ())
}

/// Has the other device keep this one. Trying again is harmless, it keeps it once.
async fn finish_there(me: &Identity, address: SocketAddrV4, id: &str, session: String) -> Result<(), PairError> {
    let done = Step::Done { session };
    let mut last = PairError::Unreachable;
    for wait in [0, 1, 2] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        match ask(me, address, id, &done, REPLY).await {
            Ok(_) => return Ok(()),
            Err(PairError::Unreachable) => {}
            Err(e) => {
                last = e;
                break;
            }
        }
    }
    Err(last)
}

async fn ask(me: &Identity, address: SocketAddrV4, id: &str, step: &Step, wait: Duration) -> Result<Told, PairError> {
    let body = serde_json::to_vec(step).map_err(|_| PairError::Refused)?;
    let answer = client::send(me, address, Some(id), PAIR, Some(&body), wait)
        .await
        .map_err(|e| match e {
            ClientError::Unreachable | ClientError::Broken => PairError::Unreachable,
        })?;
    Told::read(&answer).map_err(|e| PairError::from_reply(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_follows_every_part() {
        let (a, b, n, m) = ([1; 32], [2; 32], [3; 32], [4; 32]);
        let first = number(&a, &b, &n, &m);
        assert!(first < 1_000_000);
        assert_eq!(first, number(&a, &b, &n, &m));
        for other in [
            number(&[9; 32], &b, &n, &m),
            number(&a, &[9; 32], &n, &m),
            number(&a, &b, &[9; 32], &m),
            number(&a, &b, &n, &[9; 32]),
            number(&b, &a, &n, &m),
        ] {
            assert_ne!(first, other);
        }
        assert_ne!(commitment(&a, &b, &n), commitment(&b, &a, &n));
        assert_eq!(shown_number(7), "000 007");
        assert_eq!(shown_number(482_913), "482 913");
    }

    #[test]
    fn only_local_addresses_are_taken() {
        assert_eq!(local_address(" 192.168.1.5 "), Ok("192.168.1.5:48733".parse().unwrap()));
        assert_eq!(local_address("10.0.0.2:5000"), Ok("10.0.0.2:5000".parse().unwrap()));
        for bad in ["8.8.8.8", "example.com", "", "192.168.1.5:0", "0.0.0.0"] {
            assert_eq!(local_address(bad), Err(PairError::Address), "{bad}");
        }
    }
}
