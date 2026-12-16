//! A small HTTP server receiving links that the browser extension on a computer on the same network sends. Each
//! request carries the pairing code in `X-Saganak-Code`; after repeated wrong codes nothing is accepted for a while.
//!
//! - `GET /ping` → `{"ok":true,"name":…,"version":…}`
//! - `POST /add` → the body is the same `add` message the extension sends to the desktop app.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::{AddRequest, Message};

pub const DEFAULT_PORT: u16 = 48733;
const MAX_FAILURES: u32 = 10;
const LOCK_MS: u64 = 60_000;
const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_HEAD: usize = 16 * 1024;

/// A six-digit pairing code.
pub fn new_code() -> String {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    format!("{}", 100_000 + h.finish() % 900_000)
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

pub struct Receiver {
    pub code: String,
    pub name: String,
    pub version: String,
    pub on_add: Box<dyn Fn(AddRequest) + Send + Sync>,
}

struct Guard {
    failures: AtomicU32,
    locked_until: AtomicU64,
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
    let guard = Arc::new(Guard {
        failures: AtomicU32::new(0),
        locked_until: AtomicU64::new(0),
    });
    let task = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (receiver, guard) = (Arc::clone(&receiver), Arc::clone(&guard));
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(10), handle(socket, &receiver, &guard)).await;
            });
        }
    });
    Ok((bound, task))
}

/// The request line and lowercase headers; `None` if the connection closes early or the head is too long.
async fn read_head(input: &mut BufReader<TcpStream>) -> Option<(String, BTreeMap<String, String>)> {
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut size = 0;
    loop {
        let byte = input.read_u8().await.ok()?;
        size += 1;
        if size > MAX_HEAD {
            return None;
        }
        if byte == b'\n' {
            let text = String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned();
            line.clear();
            if text.is_empty() {
                break;
            }
            lines.push(text);
        } else {
            line.push(byte);
        }
    }
    let first = lines.first()?.clone();
    let headers = lines
        .iter()
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    Some((first, headers))
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn handle(socket: TcpStream, r: &Receiver, guard: &Guard) {
    let mut input = BufReader::new(socket);
    let Some((first, headers)) = read_head(&mut input).await else {
        return;
    };
    let mut parts = first.split(' ');
    let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let (status, body) = if method == "OPTIONS" {
        (204, None)
    } else if now_ms() < guard.locked_until.load(Ordering::Relaxed) {
        (429, Some(json!({"ok": false, "error": "locked"})))
    } else if !same(
        headers.get("x-saganak-code").map_or(&[][..], |c| c.as_bytes()),
        r.code.as_bytes(),
    ) {
        if guard.failures.fetch_add(1, Ordering::Relaxed) + 1 >= MAX_FAILURES {
            guard.locked_until.store(now_ms() + LOCK_MS, Ordering::Relaxed);
            guard.failures.store(0, Ordering::Relaxed);
        }
        (401, Some(json!({"ok": false, "error": "code"})))
    } else {
        guard.failures.store(0, Ordering::Relaxed);
        match (method, path) {
            ("GET", "/ping") => (200, Some(json!({"ok": true, "name": r.name, "version": r.version}))),
            ("POST", "/add") => match headers.get("content-length").and_then(|l| l.parse::<usize>().ok()) {
                None => (411, Some(json!({"ok": false, "error": "length"}))),
                Some(n) if n == 0 || n > MAX_BODY => (413, Some(json!({"ok": false, "error": "size"}))),
                Some(n) => {
                    let mut body = vec![0; n];
                    let request = match input.read_exact(&mut body).await {
                        Ok(_) => match serde_json::from_slice::<Message>(&body) {
                            Ok(Message::Add(add)) => add.request(),
                            _ => None,
                        },
                        Err(_) => None,
                    };
                    match request {
                        Some(request) => {
                            (r.on_add)(request);
                            (200, Some(json!({"ok": true})))
                        }
                        None => (400, Some(json!({"ok": false, "error": "items"}))),
                    }
                }
            },
            _ => (404, Some(json!({"ok": false, "error": "path"}))),
        }
    };
    let bytes = body.map_or_else(String::new, |b| b.to_string());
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
    let content_type = if bytes.is_empty() {
        ""
    } else {
        "Content-Type: application/json\r\n"
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nAccess-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Headers: Content-Type, X-Saganak-Code\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n{content_type}Content-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let socket = input.get_mut();
    let _ = socket.write_all(head.as_bytes()).await;
    let _ = socket.write_all(bytes.as_bytes()).await;
    let _ = socket.flush().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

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
    async fn pairs_with_the_code_and_takes_links() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let receiver = Receiver {
            code: "123456".into(),
            name: "Phone".into(),
            version: "0.5.0".into(),
            on_add: Box::new(move |r| {
                let _ = tx.send(r);
            }),
        };
        let (port, task) = start(receiver, 0).await.unwrap_or_else(|e| panic!("{e}"));
        let ping = request(port, "GET /ping HTTP/1.1\r\nX-Saganak-Code: 123456\r\n\r\n".into()).await;
        assert!(
            ping.starts_with("HTTP/1.1 200") && ping.contains(r#""name":"Phone""#),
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
        assert!(add.starts_with("HTTP/1.1 200"), "{add}");
        let got = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .ok()
            .flatten();
        assert_eq!(got.map(|r| r.text).as_deref(), Some("https://example.com/a.iso"));
        task.abort();
        assert_eq!(new_code().len(), 6);
    }
}
