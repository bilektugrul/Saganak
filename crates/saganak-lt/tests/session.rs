use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use saganak_lt::{
    Disk, DiskBridge, DiskHost, LtAdd, LtAnswer, LtBatch, LtBool, LtDiskError, LtEndpoint, LtEventKind, LtInt,
    LtLayout, LtLimits, LtProblem, LtSession, LtSettings, LtText, SharedPtr, Waker, new_session,
};
use saganak_testkit::swarm::{Peer, PeerOptions, Served};
use sha1::{Digest, Sha1};
use tokio::sync::Notify;

const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Shared {
    host: Option<SharedPtr<DiskHost>>,
    files: HashMap<u32, (u32, Vec<u8>)>,
    /// Keeps the answers to writes back until the torrent is told to stop.
    late: bool,
    held: Vec<LtAnswer>,
    stopped: bool,
    aborted: bool,
}

/// Every torrent is one piece of memory.
#[derive(Clone, Default)]
struct Memory(Arc<Mutex<Shared>>);

fn answer(job: u64) -> LtAnswer {
    LtAnswer {
        job,
        problem: LtProblem {
            kind: LtDiskError::None,
            code: 0,
            file: 0,
        },
        data: Vec::new(),
        more: Vec::new(),
        status: 0,
    }
}

impl Memory {
    fn with<T>(&self, what: impl FnOnce(&mut Shared) -> T) -> T {
        what(&mut self.0.lock().expect("no panic before"))
    }

    fn done(&self, answers: Vec<LtAnswer>) {
        let host = self.with(|s| s.host.clone()).expect("started");
        host.done(answers);
    }
}

fn span(piece: u32, piece_len: u32, start: u32) -> usize {
    piece as usize * piece_len as usize + start as usize
}

impl Disk for Memory {
    fn start(&self, host: SharedPtr<DiskHost>) {
        self.with(|s| s.host = Some(host));
    }
    fn open(&self, storage: u32, layout: LtLayout) {
        let bytes = vec![0; usize::try_from(layout.total).expect("small")];
        self.with(|s| s.files.insert(storage, (layout.piece_len, bytes)));
    }
    fn close(&self, _: u32) {}
    fn read(&self, job: u64, storage: u32, piece: u32, start: u32, len: u32) {
        let data = self.with(|s| {
            let (piece_len, bytes) = &s.files[&storage];
            let at = span(piece, *piece_len, start);
            bytes[at..at + len as usize].to_vec()
        });
        self.done(vec![LtAnswer { data, ..answer(job) }]);
    }
    fn write(&self, job: u64, storage: u32, piece: u32, start: u32, data: &[u8]) -> bool {
        let late = self.with(|s| {
            let (piece_len, bytes) = s.files.get_mut(&storage).expect("open");
            let at = span(piece, *piece_len, start);
            bytes[at..at + data.len()].copy_from_slice(data);
            if s.late && !s.stopped {
                s.held.push(answer(job));
                return true;
            }
            false
        });
        if !late {
            self.done(vec![answer(job)]);
        }
        false
    }
    fn hash(&self, job: u64, storage: u32, piece: u32, _: bool, _: u32) {
        let data = self.with(|s| {
            let (piece_len, bytes) = &s.files[&storage];
            let at = span(piece, *piece_len, 0);
            Sha1::digest(&bytes[at..(at + *piece_len as usize).min(bytes.len())]).to_vec()
        });
        self.done(vec![LtAnswer { data, ..answer(job) }]);
    }
    fn hash2(&self, job: u64, _: u32, _: u32, _: u32) {
        self.done(vec![answer(job)]);
    }
    fn check(&self, job: u64, _: u32, _: bool, _: Vec<u8>) {
        self.done(vec![answer(job)]);
    }
    fn stop(&self, job: u64, _: u32) {
        let mut held = self.with(|s| {
            s.stopped = true;
            std::mem::take(&mut s.held)
        });
        held.push(answer(job));
        self.done(held);
    }
    fn clear(&self, job: u64, _: u32, _: u32) {
        self.done(vec![answer(job)]);
    }
    fn abort(&self) {
        self.with(|s| s.aborted = true);
    }
}

fn settings() -> LtSettings {
    let off = [
        "enable_dht",
        "enable_lsd",
        "enable_upnp",
        "enable_natpmp",
        "enable_ip_notifier",
        // Tried first, and the peers here don't answer it.
        "enable_outgoing_utp",
        "enable_incoming_utp",
    ];
    LtSettings {
        ints: vec![LtInt {
            name: "alert_mask".into(),
            value: i32::MAX,
        }],
        bools: off
            .map(|name| LtBool {
                name: name.into(),
                value: false,
            })
            .into(),
        texts: vec![LtText {
            name: "listen_interfaces".into(),
            value: "127.0.0.1:0".into(),
        }],
    }
}

fn open(disk: &Memory, woken: &Arc<Notify>) -> SharedPtr<LtSession> {
    let woken = Arc::clone(woken);
    let disk = Box::new(DiskBridge(Box::new(disk.clone())));
    let session = new_session(
        &settings(),
        &[],
        disk,
        Box::new(Waker(Box::new(move || woken.notify_one()))),
    );
    session.expect("a session")
}

fn download(content: &Served, from: SocketAddr) -> LtAdd {
    LtAdd {
        id: 7,
        torrent: content.torrent(),
        limits: LtLimits {
            bytes: 1 << 20,
            pieces: 10_000,
            depth: 100,
            tokens: 100_000,
        },
        peers: vec![LtEndpoint::of(from)],
        down: -1,
        up: -1,
        connections: 50,
        ..LtAdd::default()
    }
}

/// Reads what the session says until `enough` is.
async fn until(session: &LtSession, woken: &Notify, mut enough: impl FnMut(&LtBatch) -> bool) {
    let found = tokio::time::timeout(PATIENCE, async {
        while !enough(&session.drain().expect("open")) {
            woken.notified().await;
        }
    });
    found.await.expect("in time");
}

fn said(batch: &LtBatch, kind: LtEventKind) -> bool {
    for event in batch.events.iter().filter(|e| !e.text.is_empty()) {
        println!("{:?}: {}", event.kind, event.text);
    }
    batch.events.iter().any(|e| e.kind == kind && e.id == 7)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_peer_has_arrives_and_is_right() {
    let content = Served::made_up(5_000_000, 256 * 1024, 1);
    let any = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let peer = Peer::serve(any, content.clone(), PeerOptions::default())
        .await
        .expect("listens");
    let (disk, woken) = (Memory::default(), Arc::new(Notify::new()));
    let session = open(&disk, &woken);
    session.resume().expect("runs");
    session.add(&download(&content, peer.addr)).expect("a good torrent");
    until(&session, &woken, |batch| said(batch, LtEventKind::Finished)).await;

    let mut right = Vec::new();
    content.write(&mut right).expect("memory");
    assert!(disk.with(|s| s.files[&0].1 == right), "the bytes are the peer's");
    session.post_updates().expect("asked");
    until(&session, &woken, |batch| {
        batch
            .states
            .iter()
            .any(|s| s.id == 7 && s.finished && s.done == 5_000_000)
    })
    .await;
    session.close().expect("ends");
    assert!(disk.with(|s| s.aborted), "the disk was told");
    peer.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_waits_for_the_disk_and_not_forever() {
    let content = Served::made_up(5_000_000, 256 * 1024, 2);
    let any = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let peer = Peer::serve(any, content.clone(), PeerOptions::default())
        .await
        .expect("listens");
    let (disk, woken) = (Memory::default(), Arc::new(Notify::new()));
    disk.with(|s| s.late = true);
    let session = open(&disk, &woken);
    session.resume().expect("runs");
    session.add(&download(&content, peer.addr)).expect("a good torrent");
    let waits = async {
        while disk.with(|s| s.held.len()) < 10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(PATIENCE, waits).await.expect("blocks come");

    let closing = tokio::task::spawn_blocking(move || {
        session.close().expect("ends");
        session.close().expect("nothing left to close");
        assert!(session.drain().is_err() && session.pause().is_err(), "closed for good");
    });
    tokio::time::timeout(PATIENCE, closing)
        .await
        .expect("in time")
        .expect("no panic");
    assert!(disk.with(|s| s.held.is_empty()));
    disk.done(vec![answer(1)]);
    peer.stop();
}

#[test]
fn what_is_wrong_comes_back_as_an_error() {
    let (disk, woken) = (Memory::default(), Arc::new(Notify::new()));
    let misspelt = LtSettings {
        ints: vec![LtInt {
            name: "no_such_thing".into(),
            value: 1,
        }],
        ..settings()
    };
    let session = open(&disk, &woken);
    assert!(session.apply(&misspelt).unwrap_err().what().contains("no_such_thing"));
    assert!(session.pause_torrent(7).is_err(), "a torrent nobody added");

    let content = Served::made_up(1_000_000, 256 * 1024, 3);
    let good = download(&content, SocketAddr::from((Ipv4Addr::LOCALHOST, 9)));
    let damaged = LtAdd {
        torrent: b"d4:infod4:name".to_vec(),
        ..good.clone()
    };
    assert!(session.add(&damaged).is_err());
    let short = LtAdd {
        have: vec![0xff],
        pieces: 100,
        ..good
    };
    assert!(session.add(&short).unwrap_err().what().contains("wrong length"));
    session.close().expect("ends");
}

#[test]
fn sessions_open_and_close_over_and_over() {
    for _ in 0..20 {
        let (disk, woken) = (Memory::default(), Arc::new(Notify::new()));
        let session = open(&disk, &woken);
        session.resume().expect("runs");
        session.close().expect("ends");
    }
}
