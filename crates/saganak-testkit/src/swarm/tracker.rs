//! An HTTP tracker that records every announce and answers with the peers it knows.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::bencode::{bytes, int};

#[derive(Clone, Debug)]
pub struct Announce {
    pub info_hash: [u8; 20],
    pub event: Option<String>,
    pub port: u16,
    /// The query string as it arrived, without the leading `?`.
    pub query: String,
    pub peer: SocketAddr,
}

#[derive(Default)]
struct State {
    announces: Vec<Announce>,
    peers: HashMap<[u8; 20], Vec<SocketAddr>>,
    /// Complete, incomplete and downloaded counts for scrapes.
    counts: HashMap<[u8; 20], [i64; 3]>,
}

/// How the tracker answers announces.
#[derive(Clone, Debug)]
pub(super) enum Mode {
    Normal,
    /// Every request gets a 302 to this address.
    Redirect(String),
    /// Every announce lists this IPv4 peer as an IPv4-mapped IPv6 address in `peers6`.
    Mapped(SocketAddr),
}

pub struct Tracker {
    pub addr: SocketAddr,
    state: Arc<Mutex<State>>,
    accept: JoinHandle<()>,
}

impl Tracker {
    pub async fn start() -> Self {
        Self::serve(Mode::Normal).await
    }

    pub(super) async fn serve(mode: Mode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a local port");
        let addr = listener.local_addr().expect("local address");
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        let accept = tokio::spawn(async move {
            while let Ok((socket, peer)) = listener.accept().await {
                let state = Arc::clone(&shared);
                let mode = mode.clone();
                tokio::spawn(async move {
                    let _ = handle(&state, socket, peer, &mode).await;
                });
            }
        });
        Self { addr, state, accept }
    }

    pub fn url(&self) -> String {
        format!("http://{}/announce", self.addr)
    }

    /// The announces seen so far, oldest first.
    pub fn announces(&self) -> Vec<Announce> {
        self.lock().announces.clone()
    }

    /// Lists a peer for a torrent as if it had announced.
    pub fn add_peer(&self, hash: [u8; 20], peer: SocketAddr) {
        let mut state = self.lock();
        let peers = state.peers.entry(hash).or_default();
        if !peers.contains(&peer) {
            peers.push(peer);
        }
    }

    pub fn set_counts(&self, hash: [u8; 20], complete: i64, incomplete: i64, downloaded: i64) {
        self.lock().counts.insert(hash, [complete, incomplete, downloaded]);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn handle(state: &Mutex<State>, socket: TcpStream, peer: SocketAddr, mode: &Mode) -> std::io::Result<()> {
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let target = line.split(' ').nth(1).unwrap_or_default().to_owned();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).await? == 0 || header.trim().is_empty() {
            break;
        }
    }
    let mut out = reader.into_inner();
    if let Mode::Redirect(location) = mode {
        let reply =
            format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return out.write_all(reply.as_bytes()).await;
    }
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let body = if path.ends_with("/scrape") {
        scrape(state, query)
    } else {
        announce(state, query, peer, mode)
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    out.write_all(head.as_bytes()).await?;
    out.write_all(&body).await
}

fn announce(state: &Mutex<State>, query: &str, peer: SocketAddr, mode: &Mode) -> Vec<u8> {
    let params: HashMap<&str, Vec<u8>> = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k, unescape(v)))
        .collect();
    let Some(info_hash) = params
        .get("info_hash")
        .and_then(|h| <[u8; 20]>::try_from(h.as_slice()).ok())
    else {
        return failure("missing info_hash");
    };
    let port = params
        .get("port")
        .and_then(|p| String::from_utf8_lossy(p).parse().ok())
        .unwrap_or(0);
    let event = params.get("event").map(|e| String::from_utf8_lossy(e).into_owned());
    let me = SocketAddr::new(peer.ip(), port);
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    state.announces.push(Announce {
        info_hash,
        event: event.clone(),
        port,
        query: query.to_owned(),
        peer,
    });
    let peers = state.peers.entry(info_hash).or_default();
    let others: Vec<SocketAddr> = peers.iter().copied().filter(|p| *p != me).collect();
    if event.as_deref() == Some("stopped") {
        peers.retain(|p| *p != me);
    } else if port != 0 && !peers.contains(&me) {
        peers.push(me);
    }
    if let Mode::Mapped(peer) = mode {
        return mapped_reply(*peer);
    }
    reply(&others)
}

fn scrape(state: &Mutex<State>, query: &str) -> Vec<u8> {
    let state = state.lock().unwrap_or_else(PoisonError::into_inner);
    let mut asked: Vec<[u8; 20]> = query
        .split('&')
        .filter_map(|p| p.strip_prefix("info_hash="))
        .filter_map(|h| unescape(h).try_into().ok())
        .collect();
    asked.sort_unstable();
    let mut out = b"d5:filesd".to_vec();
    for hash in asked {
        let Some([complete, incomplete, downloaded]) = state.counts.get(&hash).copied() else {
            continue;
        };
        bytes(&mut out, &hash);
        out.push(b'd');
        for (name, count) in [
            ("complete", complete),
            ("downloaded", downloaded),
            ("incomplete", incomplete),
        ] {
            bytes(&mut out, name.as_bytes());
            int(&mut out, count);
        }
        out.push(b'e');
    }
    out.extend_from_slice(b"ee");
    out
}

fn mapped_reply(peer: SocketAddr) -> Vec<u8> {
    let IpAddr::V4(ip) = peer.ip() else {
        return failure("mapped peers must be IPv4");
    };
    let entry = [
        ip.to_ipv6_mapped().octets().as_slice(),
        peer.port().to_be_bytes().as_slice(),
    ]
    .concat();
    let mut out = b"d".to_vec();
    bytes(&mut out, b"interval");
    int(&mut out, 5);
    bytes(&mut out, b"peers");
    bytes(&mut out, b"");
    bytes(&mut out, b"peers6");
    bytes(&mut out, &entry);
    out.push(b'e');
    out
}

fn reply(peers: &[SocketAddr]) -> Vec<u8> {
    let compact: Vec<u8> = peers
        .iter()
        .filter_map(|p| match p.ip() {
            IpAddr::V4(ip) => Some([ip.octets().as_slice(), p.port().to_be_bytes().as_slice()].concat()),
            IpAddr::V6(_) => None,
        })
        .flatten()
        .collect();
    let mut out = b"d".to_vec();
    bytes(&mut out, b"interval");
    int(&mut out, 5);
    bytes(&mut out, b"peers");
    bytes(&mut out, &compact);
    out.push(b'e');
    out
}

fn failure(reason: &str) -> Vec<u8> {
    let mut out = b"d".to_vec();
    bytes(&mut out, b"failure reason");
    bytes(&mut out, reason.as_bytes());
    out.push(b'e');
    out
}

/// Decodes `%xx` and `+` in a query value into raw bytes.
fn unescape(value: &str) -> Vec<u8> {
    let raw = value.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        match raw[i] {
            b'%' if i + 2 < raw.len() => {
                let hex = std::str::from_utf8(&raw[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                if let Some(b) = hex {
                    out.push(b);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescapes_raw_bytes() {
        assert_eq!(unescape("%00%FFa+b"), vec![0, 255, b'a', b' ', b'b']);
        assert_eq!(unescape("100%"), b"100%".to_vec());
    }
}
