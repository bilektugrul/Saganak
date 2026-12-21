#![allow(dead_code)]

pub mod storage;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use librqbit::api::TorrentIdOrHash;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ListenerMode, ListenerOptions, ManagedTorrent,
    ManagedTorrentState, Session, SessionOptions, SessionPersistenceConfig,
};
use saganak_testkit::swarm::bencode::{bytes, int};
use sha1::{Digest, Sha1};

pub type Handle = Arc<ManagedTorrent>;

/// Options for a session that only talks to 127.0.0.1.
pub fn local_options() -> SessionOptions {
    SessionOptions {
        dht: None,
        disable_local_service_discovery: true,
        persistence: None,
        fastresume: false,
        listen: Some(ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr: "127.0.0.1:0".parse().expect("an address"),
            enable_upnp_port_forwarding: false,
            ipv4_only: true,
            ..ListenerOptions::default()
        }),
        ipv4_only: true,
        ..SessionOptions::default()
    }
}

pub async fn session(folder: &Path, change: impl FnOnce(&mut SessionOptions)) -> Arc<Session> {
    let mut options = local_options();
    change(&mut options);
    Session::new_with_opts(folder.to_owned(), options)
        .await
        .expect("a session")
}

/// A session that remembers its torrents in `state`, with fast resume.
pub async fn persistent(folder: &Path, state: &Path) -> Arc<Session> {
    session(folder, |o| {
        o.persistence = Some(SessionPersistenceConfig::Json {
            folder: Some(state.to_owned()),
        });
        o.fastresume = true;
    })
    .await
}

pub async fn add(session: &Arc<Session>, torrent: &[u8], opts: AddTorrentOptions) -> Handle {
    match session
        .add_torrent(AddTorrent::from_bytes(torrent.to_vec()), Some(opts))
        .await
        .expect("the torrent is added")
    {
        AddTorrentResponse::Added(_, h) | AddTorrentResponse::AlreadyManaged(_, h) => h,
        AddTorrentResponse::ListOnly(_) => panic!("list only"),
    }
}

/// Options that accept files already on disk, which librqbit refuses unless `overwrite` is set.
pub fn reuse() -> AddTorrentOptions {
    AddTorrentOptions {
        overwrite: true,
        ..AddTorrentOptions::default()
    }
}

pub fn from_peer(peer: SocketAddr) -> AddTorrentOptions {
    AddTorrentOptions {
        initial_peers: Some(vec![peer]),
        ..reuse()
    }
}

pub async fn done(handle: &Handle, secs: u64) {
    tokio::time::timeout(Duration::from_secs(secs), handle.wait_until_completed())
        .await
        .expect("finished in time")
        .expect("completed");
}

/// Waits until the torrent is live (checked) and returns how long it took.
pub async fn live(handle: &Handle, secs: u64) -> Duration {
    let started = Instant::now();
    loop {
        let state = handle.with_state(|s| match s {
            ManagedTorrentState::Live(_) => Some(true),
            ManagedTorrentState::Error(e) => panic!("torrent error: {e:#}"),
            _ => None,
        });
        if state.is_some() {
            return started.elapsed();
        }
        assert!(started.elapsed() < Duration::from_secs(secs), "not live in {secs} s");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub fn hash_id(info_hash: &[u8; 20]) -> TorrentIdOrHash {
    TorrentIdOrHash::Hash(librqbit::dht::Id20::new(*info_hash))
}

/// The name librqbit gives a torrent's files in its state folder.
pub fn hex(hash: &[u8; 20]) -> String {
    saganak_testkit::swarm::hex(hash)
}

/// A single-file torrent whose pieces are all zero bytes, without writing the file.
pub fn zero_torrent(name: &str, len: u64, piece_length: u32) -> Vec<u8> {
    let pieces = len.div_ceil(u64::from(piece_length));
    let mut hashes = Vec::with_capacity(usize::try_from(pieces).expect("a count") * 20);
    let full: [u8; 20] = Sha1::digest(vec![0u8; piece_length as usize]).into();
    let last_len = len - (pieces - 1) * u64::from(piece_length);
    let last: [u8; 20] = Sha1::digest(vec![0u8; usize::try_from(last_len).expect("a size")]).into();
    for i in 0..pieces {
        hashes.extend_from_slice(if i + 1 == pieces { &last } else { &full });
    }
    let mut info = b"d".to_vec();
    bytes(&mut info, b"length");
    int(&mut info, i64::try_from(len).expect("a size"));
    bytes(&mut info, b"name");
    bytes(&mut info, name.as_bytes());
    bytes(&mut info, b"piece length");
    int(&mut info, i64::from(piece_length));
    bytes(&mut info, b"pieces");
    bytes(&mut info, &hashes);
    info.push(b'e');
    wrap(&info)
}

/// A torrent around a bencoded info dictionary.
pub fn wrap(info: &[u8]) -> Vec<u8> {
    let mut out = b"d".to_vec();
    bytes(&mut out, b"info");
    out.extend_from_slice(info);
    out.push(b'e');
    out
}

/// The bencoded info dictionary inside a torrent this testkit made.
pub fn info_of(torrent: &[u8]) -> &[u8] {
    let start = torrent.windows(6).position(|w| w == b"4:info").expect("an info key") + 6;
    &torrent[start..torrent.len() - 1]
}
