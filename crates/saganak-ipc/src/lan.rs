//! A small HTTP server for the local network: the browser extension on another computer sends links to it, and a
//! browser can list and control the downloads. Each request carries the pairing code in `X-Saganak-Code`; after
//! repeated wrong codes from an address nothing is accepted from it for a while.
//!
//! - `GET /` → the remote control page (it asks for the code itself)
//! - `GET /ping` → `{"ok":true,"name":…,"version":…,"language":…}`
//! - `POST /add` → the body is the same `add` message the extension sends to the desktop app; the links wait there to be
//!   accepted
//! - `GET /downloads` → `{"ok":true,"downloads":[…]}`
//! - `POST /control` → `{"action":"pause"|"resume"|"retry"|"remove","ids":[…]}`; no ids: all downloads
//!
//! Paired devices use the same port, see [`crate::device_server`].

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::device_server::{self, Devices, read_body, read_head};
use crate::{Message, Reply, web_link};

/// The remote control page.
pub const PAGE: &str = include_str!("remote.html");

pub const DEFAULT_PORT: u16 = 48733;
const MAX_FAILURES: u32 = 10;
const LOCK_MS: u64 = 60_000;
/// Wrong codes from all addresses together in a minute before no code is accepted.
const MAX_FAILURES_A_MINUTE: u32 = 30;
const MAX_ADDRESSES: usize = 256;
const MAX_BODY: usize = 4 * 1024 * 1024;
/// The first byte of a TLS connection, which no HTTP request starts with.
const TLS_HANDSHAKE: u8 = 0x16;
const MAX_CONNECTIONS: usize = 32;
const MAX_CONNECTIONS_EACH: usize = 8;

/// A six-digit pairing code.
pub fn new_code() -> String {
    let random = getrandom::u64().unwrap_or_else(|_| RandomState::new().build_hasher().finish());
    format!("{}", 100_000 + random % 900_000)
}

/// The address other devices on the network reach this one at; no packet is sent to find it.
pub fn local_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()? {
        SocketAddr::V4(a) if a.ip().is_private() => Some(*a.ip()),
        _ => None,
    }
}

/// Who sent a message.
pub struct Peer {
    pub ip: IpAddr,
    pub user_agent: Option<String>,
}

pub type Answer = dyn Fn(Message, &Peer) -> Reply + Send + Sync;
pub type Seen = dyn Fn(&Peer) + Send + Sync;
pub type Open = dyn Fn() -> bool + Send + Sync;

pub struct Receiver {
    pub code: String,
    pub name: String,
    pub version: String,
    /// The code of the language the app is in now.
    pub language: fn() -> &'static str,
    /// Whether the remote control page, the list and commands are served.
    pub control: bool,
    /// Answers an `add`, `list` or `control` message.
    pub on_message: Box<Answer>,
    /// Told of every request with the right code.
    pub on_seen: Box<Seen>,
    /// Answers paired devices, over TLS on the same port.
    pub devices: Option<Arc<dyn Devices>>,
    /// Whether anything but the devices is answered now.
    pub open: Box<Open>,
}

#[derive(Clone, Copy, Default)]
struct Failures {
    count: u32,
    last: u64,
    locked_until: u64,
}

/// Slows down guessing the code: counts the wrong ones per address, and all of them together.
#[derive(Default)]
struct Guard {
    addresses: HashMap<IpAddr, Failures>,
    minute: u64,
    in_minute: u32,
    locked_until: u64,
}

impl Guard {
    /// Whether a code from `ip` is looked at now.
    fn check(&self, ip: IpAddr, now: u64) -> bool {
        now >= self.locked_until && self.addresses.get(&ip).is_none_or(|f| now >= f.locked_until)
    }

    fn wrong(&mut self, ip: IpAddr, now: u64) {
        if now.saturating_sub(self.minute) >= LOCK_MS {
            (self.minute, self.in_minute) = (now, 0);
        }
        self.in_minute += 1;
        if self.in_minute > MAX_FAILURES_A_MINUTE {
            self.locked_until = now + LOCK_MS;
        }
        if !self.addresses.contains_key(&ip)
            && self.addresses.len() >= MAX_ADDRESSES
            && let Some(oldest) = self.addresses.iter().min_by_key(|(_, f)| f.last).map(|(ip, _)| *ip)
        {
            self.addresses.remove(&oldest);
        }
        let f = self.addresses.entry(ip).or_default();
        f.count += 1;
        f.last = now;
        if f.count >= MAX_FAILURES {
            f.count = 0;
            f.locked_until = now + LOCK_MS;
        }
    }

    fn right(&mut self, ip: IpAddr) {
        self.addresses.remove(&ip);
    }
}

/// The connections being answered, counted per address.
struct Places {
    all: Arc<Semaphore>,
    each: Mutex<HashMap<IpAddr, usize>>,
}

struct Place {
    places: Arc<Places>,
    ip: IpAddr,
    _permit: OwnedSemaphorePermit,
}

impl Places {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            all: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            each: Mutex::default(),
        })
    }

    /// Room for one more connection from `ip`, held until it is dropped.
    fn take(self: &Arc<Self>, ip: IpAddr) -> Option<Place> {
        let permit = Arc::clone(&self.all).try_acquire_owned().ok()?;
        let mut each = lock(&self.each);
        let open = each.entry(ip).or_default();
        if *open >= MAX_CONNECTIONS_EACH {
            return None;
        }
        *open += 1;
        Some(Place {
            places: Arc::clone(self),
            ip,
            _permit: permit,
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut each = lock(&self.places.each);
        if let Some(open) = each.get_mut(&self.ip) {
            *open -= 1;
            if *open == 0 {
                each.remove(&self.ip);
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

/// Listens on `port` or one of the next nine, else any free port; returns the port and the server's task.
pub async fn start(receiver: Receiver, port: u16) -> std::io::Result<(u16, tokio::task::JoinHandle<()>)> {
    let mut listener = None;
    for p in port..port.saturating_add(10) {
        if let Ok(l) = TcpListener::bind((Ipv4Addr::UNSPECIFIED, p)).await {
            listener = Some(l);
            break;
        }
    }
    let listener = match listener {
        Some(l) => l,
        None => TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?,
    };
    let bound = listener.local_addr()?.port();
    let receiver = Arc::new(receiver);
    let guard = Arc::new(Mutex::new(Guard::default()));
    let places = Places::new();
    let large = Arc::new(Semaphore::new(device_server::LARGE_AT_ONCE));
    let task = tokio::spawn(async move {
        loop {
            let Ok((socket, from)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let Some(place) = places.take(from.ip()) else {
                continue;
            };
            let (receiver, guard, large) = (Arc::clone(&receiver), Arc::clone(&guard), Arc::clone(&large));
            tokio::spawn(async move {
                let _place = place;
                serve(socket, from.ip(), &receiver, &guard, &large).await;
            });
        }
    });
    Ok((bound, task))
}

async fn serve(socket: TcpStream, from: IpAddr, r: &Receiver, guard: &Mutex<Guard>, large: &Semaphore) {
    const LIMIT: Duration = Duration::from_secs(10);
    let mut first = [0];
    if !matches!(tokio::time::timeout(LIMIT, socket.peek(&mut first)).await, Ok(Ok(1))) {
        return;
    }
    if first[0] != TLS_HANDSHAKE {
        if !(r.open)() {
            return;
        }
        let _ = tokio::time::timeout(LIMIT, handle(socket, from, r, guard)).await;
    } else if let Some(devices) = &r.devices {
        device_server::serve(socket, from, devices.as_ref(), large).await;
    }
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Whether the code is right, or the status and error to answer.
fn admit(code: &[u8], r: &Receiver, from: IpAddr, guard: &Mutex<Guard>) -> Result<(), (u16, &'static str)> {
    let now = now_ms();
    let mut guard = lock(guard);
    if !guard.check(from, now) {
        return Err((429, "locked"));
    }
    if !same(code, r.code.as_bytes()) {
        guard.wrong(from, now);
        return Err((401, "code"));
    }
    guard.right(from);
    Ok(())
}

async fn handle(socket: TcpStream, from: IpAddr, r: &Receiver, guard: &Mutex<Guard>) {
    let mut input = BufReader::new(socket);
    let Some((first, headers)) = read_head(&mut input).await else {
        return;
    };
    let mut parts = first.split(' ');
    let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let path = path.split('?').next().unwrap_or_default();
    if r.control && method == "GET" && (path == "/" || path == "/index.html") {
        return respond(input.get_mut(), 200, "text/html; charset=utf-8", PAGE).await;
    }
    let (status, body) = if method == "OPTIONS" {
        (204, None)
    } else if let Err((status, error)) = admit(
        headers.get("x-saganak-code").map_or(&[][..], |c| c.as_bytes()),
        r,
        from,
        guard,
    ) {
        (status, Some(json!({"ok": false, "error": error})))
    } else {
        let peer = Peer {
            ip: from,
            user_agent: headers.get("user-agent").cloned(),
        };
        (r.on_seen)(&peer);
        match (method, path) {
            (_, "/downloads" | "/control") if !r.control => (404, Some(json!({"ok": false, "error": "path"}))),
            ("GET", "/ping") => (
                200,
                Some(json!({"ok": true, "name": r.name, "version": r.version, "language": (r.language)()})),
            ),
            ("GET", "/downloads") => (200, serde_json::to_value((r.on_message)(Message::List, &peer)).ok()),
            ("POST", "/add" | "/control") => match read_body(&mut input, &headers, MAX_BODY).await {
                Err(status) => (status, Some(json!({"ok": false, "error": "body"}))),
                Ok(body) => match message_for(path, &body) {
                    Some(message) => {
                        let reply = (r.on_message)(message, &peer);
                        (if reply.ok { 200 } else { 400 }, serde_json::to_value(reply).ok())
                    }
                    None => (400, Some(json!({"ok": false, "error": "items"}))),
                },
            },
            _ => (404, Some(json!({"ok": false, "error": "path"}))),
        }
    };
    let bytes = body.map_or_else(String::new, |b| b.to_string());
    let content_type = if bytes.is_empty() { "" } else { "application/json" };
    respond(input.get_mut(), status, content_type, &bytes).await;
}

fn message_for(path: &str, body: &[u8]) -> Option<Message> {
    #[derive(serde::Deserialize)]
    struct Control {
        action: String,
        #[serde(default)]
        ids: Vec<i64>,
    }
    if path == "/control" {
        let c: Control = serde_json::from_slice(body).ok()?;
        return Some(Message::Control {
            action: c.action,
            ids: c.ids,
        });
    }
    match serde_json::from_slice::<Message>(body).ok()? {
        Message::Add(mut add) => {
            add.items.retain(|i| web_link(i.link()));
            (!add.items.is_empty()).then_some(Message::Add(add))
        }
        _ => None,
    }
}

async fn respond(socket: &mut TcpStream, status: u16, content_type: &str, bytes: &str) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        411 => "Length Required",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let content_type = if content_type.is_empty() {
        String::new()
    } else {
        format!("Content-Type: {content_type}\r\n")
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nAccess-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Headers: Content-Type, X-Saganak-Code\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n{content_type}Content-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let _ = socket.write_all(head.as_bytes()).await;
    let _ = socket.write_all(bytes.as_bytes()).await;
    let _ = socket.flush().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;
    use tokio::sync::mpsc;

    #[test]
    fn wrong_codes_lock_out_their_own_address() {
        let (a, b) = (IpAddr::from([192, 168, 1, 5]), IpAddr::from([192, 168, 1, 6]));
        let mut g = Guard::default();
        for _ in 0..MAX_FAILURES {
            assert!(g.check(a, 1000));
            g.wrong(a, 1000);
        }
        assert!(!g.check(a, 1000) && g.check(b, 1000));
        assert!(g.check(a, 1000 + LOCK_MS));
        g.wrong(b, 1000);
        g.right(b);
        assert!(!g.addresses.contains_key(&b) && g.addresses.contains_key(&a));
    }

    #[test]
    fn too_many_wrong_codes_in_a_minute_lock_out_everyone() {
        let other = IpAddr::from([192, 168, 1, 200]);
        let mut g = Guard::default();
        for n in 0..MAX_FAILURES_A_MINUTE {
            g.wrong(IpAddr::from([10, 0, 0, u8::try_from(n).unwrap()]), 5000);
        }
        assert!(g.check(other, 5000));
        g.wrong(IpAddr::from([10, 0, 1, 1]), 6000);
        assert!(!g.check(other, 6000) && g.check(other, 6000 + LOCK_MS));

        let mut g = Guard::default();
        for n in 0..300_u32 {
            g.wrong(IpAddr::from(n.to_be_bytes()), 100_000 * u64::from(n));
        }
        assert_eq!(g.addresses.len(), MAX_ADDRESSES);
        assert!(g.addresses.contains_key(&IpAddr::from(299_u32.to_be_bytes())));
        assert!(g.check(other, 100_000 * 299), "slow failures lock nobody else out");
    }

    #[test]
    fn files_are_not_taken_from_the_network() {
        let mixed =
            br#"{"type":"add","items":[{"url":"\\\\host\\x.torrent"},{"url":"https://example.com/x.torrent"}]}"#;
        let Some(Message::Add(add)) = message_for("/add", mixed) else {
            panic!("no add message")
        };
        assert_eq!(add.items.len(), 1);
        assert_eq!(add.items[0].url, "https://example.com/x.torrent");
        let file = br#"{"type":"add","items":[{"url":"file:///C:/x.torrent"}]}"#;
        assert_eq!(message_for("/add", file), None);
        let swapped = br#"{"type":"add","items":[{"url":"https://r1.googlevideo.com/a","referer":"file://youtube.com/x.torrent"}]}"#;
        assert_eq!(message_for("/add", swapped), None);
    }

    #[tokio::test]
    async fn an_address_has_only_so_many_connections() {
        let receiver = Receiver {
            code: "123456".into(),
            name: "Phone".into(),
            version: "0.5.0".into(),
            language: || "tr",
            control: true,
            on_message: Box::new(|_, _| Reply::ok()),
            on_seen: Box::new(|_| {}),
            devices: None,
            open: Box::new(|| true),
        };
        let (port, task) = start(receiver, 0).await.unwrap_or_else(|e| panic!("{e}"));
        let mut idle = Vec::new();
        for _ in 0..MAX_CONNECTIONS_EACH {
            idle.push(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap());
        }
        let ping = "GET /ping HTTP/1.1\r\nX-Saganak-Code: 123456\r\n\r\n";
        assert_eq!(request(port, ping.into()).await, "");
        drop(idle);
        let mut answered = false;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            answered = request(port, ping.into()).await.starts_with("HTTP/1.1 200");
            if answered {
                break;
            }
        }
        assert!(answered);
        task.abort();
    }

    #[test]
    fn places_come_back() {
        let places = Places::new();
        let of = |n: u8| IpAddr::from([10, 0, 0, n]);
        let held: Vec<Place> = (0..32).map(|n| places.take(of(n / 8)).unwrap()).collect();
        assert!(places.take(of(9)).is_none());
        drop(held);
        assert!(lock(&places.each).is_empty());
        assert!(places.take(of(0)).is_some());
    }

    async fn request(port: u16, raw: String) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        s.write_all(raw.as_bytes()).await.unwrap_or_default();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap_or_default();
        out
    }

    #[tokio::test]
    async fn without_control_only_links_are_taken() {
        let receiver = Receiver {
            code: "123456".into(),
            name: "Phone".into(),
            version: "0.5.0".into(),
            language: || "tr",
            control: false,
            on_message: Box::new(|_, _| Reply::ok()),
            on_seen: Box::new(|_| {}),
            devices: None,
            open: Box::new(|| true),
        };
        let (port, task) = start(receiver, 0).await.unwrap_or_else(|e| panic!("{e}"));
        let send = |first: &str, body: &str| {
            request(
                port,
                format!(
                    "{first} HTTP/1.1\r\nX-Saganak-Code: 123456\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                ),
            )
        };
        for (first, body) in [
            ("GET /", ""),
            ("GET /downloads", ""),
            ("POST /control", r#"{"action":"pause"}"#),
        ] {
            let got = send(first, body).await;
            assert!(got.starts_with("HTTP/1.1 404"), "{first}: {got}");
        }
        let add = send(
            "POST /add",
            r#"{"type":"add","items":[{"url":"https://example.com/a"}]}"#,
        )
        .await;
        assert!(add.starts_with("HTTP/1.1 200"), "{add}");
        task.abort();
    }

    #[tokio::test]
    async fn pairs_with_the_code_and_takes_links() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let receiver = Receiver {
            code: "123456".into(),
            name: "Phone".into(),
            version: "0.5.0".into(),
            language: || "tr",
            control: true,
            on_message: Box::new(move |m, peer| {
                assert_eq!(peer.ip, IpAddr::from(Ipv4Addr::LOCALHOST));
                let reply = match &m {
                    Message::List => Reply {
                        downloads: Some(vec![crate::DownloadInfo {
                            id: 1,
                            name: "a.iso".into(),
                            ..crate::DownloadInfo::default()
                        }]),
                        ..Reply::ok()
                    },
                    Message::Add(_) => Reply {
                        pending: true,
                        ..Reply::ok()
                    },
                    _ => Reply::ok(),
                };
                let _ = tx.send(m);
                reply
            }),
            on_seen: Box::new(|_| {}),
            devices: None,
            open: Box::new(|| true),
        };
        let (port, task) = start(receiver, 0).await.unwrap_or_else(|e| panic!("{e}"));
        let ping = request(port, "GET /ping HTTP/1.1\r\nX-Saganak-Code: 123456\r\n\r\n".into()).await;
        assert!(
            ping.starts_with("HTTP/1.1 200")
                && ping.contains(r#""name":"Phone""#)
                && ping.contains(r#""language":"tr""#),
            "{ping}"
        );
        let wrong = request(port, "GET /ping HTTP/1.1\r\nX-Saganak-Code: 000000\r\n\r\n".into()).await;
        assert!(wrong.starts_with("HTTP/1.1 401"));
        let body = r#"{"type":"add","items":[{"url":"https://example.com/a.iso"}]}"#;
        let add = request(
            port,
            format!(
                "POST /add HTTP/1.1\r\nX-Saganak-Code: 123456\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
        .await;
        assert!(
            add.starts_with("HTTP/1.1 200") && add.contains(r#""pending":true"#),
            "{add}"
        );
        let got = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .ok()
            .flatten();
        let Some(Message::Add(add)) = got else {
            panic!("{got:?}")
        };
        assert_eq!(
            add.request().map(|r| r.text).as_deref(),
            Some("https://example.com/a.iso")
        );

        let list = request(port, "GET /downloads HTTP/1.1\r\nX-Saganak-Code: 123456\r\n\r\n".into()).await;
        assert!(list.contains(r#""name":"a.iso""#), "{list}");
        let body = r#"{"action":"pause","ids":[1]}"#;
        let control = request(
            port,
            format!(
                "POST /control HTTP/1.1\r\nX-Saganak-Code: 123456\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
        .await;
        assert!(control.starts_with("HTTP/1.1 200"), "{control}");
        let _ = rx.recv().await;
        let got = rx.recv().await;
        assert_eq!(
            got,
            Some(Message::Control {
                action: "pause".into(),
                ids: vec![1]
            })
        );
        let page = request(port, "GET / HTTP/1.1\r\n\r\n".into()).await;
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("text/html"), "{page}");
        task.abort();
        assert_eq!(new_code().len(), 6);
    }
}
