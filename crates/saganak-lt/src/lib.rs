//! The bridge to libtorrent. Only plain values cross it: a torrent is a number the caller gave it, and every C++
//! exception becomes an error.

pub use cxx::{Exception, SharedPtr};
pub use ffi::*;

/// What libtorrent's disk work is done by. Every call comes from the network thread and must not wait.
pub trait Disk: Send + Sync {
    fn start(&self, host: SharedPtr<DiskHost>);
    fn open(&self, storage: u32, layout: LtLayout);
    fn close(&self, storage: u32);
    fn read(&self, job: u64, storage: u32, piece: u32, start: u32, len: u32);
    /// Whether too much waits to be written; `DiskHost::drained` says when it no longer does.
    fn write(&self, job: u64, storage: u32, piece: u32, start: u32, data: &[u8]) -> bool;
    /// `v2` blocks also get a SHA-256 each.
    fn hash(&self, job: u64, storage: u32, piece: u32, v1: bool, v2: u32);
    fn hash2(&self, job: u64, storage: u32, piece: u32, start: u32);
    /// `resumed` is false when the user asked for a check.
    fn check(&self, job: u64, storage: u32, resumed: bool, have: Vec<u8>);
    /// Every read and write of the torrent has to be answered now, also one that waits for room on the disk: libtorrent
    /// keeps the peers they came from, and only calls `abort` once those are gone.
    fn stop(&self, job: u64, storage: u32);
    fn clear(&self, job: u64, storage: u32, piece: u32);
    fn abort(&self);
}

pub struct DiskBridge(pub Box<dyn Disk>);
pub struct Waker(pub Box<dyn Fn() + Send + Sync>);

impl DiskBridge {
    fn start(&self, host: SharedPtr<DiskHost>) {
        self.0.start(host);
    }
    fn open(&self, storage: u32, layout: LtLayout) {
        self.0.open(storage, layout);
    }
    fn close(&self, storage: u32) {
        self.0.close(storage);
    }
    fn read(&self, job: u64, storage: u32, piece: u32, start: u32, len: u32) {
        self.0.read(job, storage, piece, start, len);
    }
    fn write(&self, job: u64, storage: u32, piece: u32, start: u32, data: &[u8]) -> bool {
        self.0.write(job, storage, piece, start, data)
    }
    fn hash(&self, job: u64, storage: u32, piece: u32, v1: bool, v2: u32) {
        self.0.hash(job, storage, piece, v1, v2);
    }
    fn hash2(&self, job: u64, storage: u32, piece: u32, start: u32) {
        self.0.hash2(job, storage, piece, start);
    }
    fn check(&self, job: u64, storage: u32, resumed: bool, have: Vec<u8>) {
        self.0.check(job, storage, resumed, have);
    }
    fn stop(&self, job: u64, storage: u32) {
        self.0.stop(job, storage);
    }
    fn clear(&self, job: u64, storage: u32, piece: u32) {
        self.0.clear(job, storage, piece);
    }
    fn abort(&self) {
        self.0.abort();
    }
}

impl Waker {
    fn wake(&self) {
        (self.0)();
    }
}

#[cxx::bridge(namespace = "saganak_lt")]
mod ffi {
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct LtInt {
        name: String,
        value: i32,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct LtBool {
        name: String,
        value: bool,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct LtText {
        name: String,
        value: String,
    }
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct LtSettings {
        ints: Vec<LtInt>,
        bools: Vec<LtBool>,
        texts: Vec<LtText>,
    }

    /// An IPv4 address is in the first four bytes.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    struct LtEndpoint {
        ip: [u8; 16],
        port: u16,
        v6: bool,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct LtRange {
        first: [u8; 16],
        last: [u8; 16],
        v6: bool,
    }

    /// The blocks of a piece that isn't complete, the first in the highest bit.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct LtUnfinished {
        piece: u32,
        blocks: Vec<u8>,
        count: u32,
    }

    #[derive(Clone, Debug, Default)]
    struct LtLimits {
        bytes: u64,
        pieces: u32,
        depth: u32,
        tokens: u32,
    }

    #[derive(Clone, Debug, Default)]
    struct LtAdd {
        /// Never 0, which stands for no torrent: what libtorrent says of one that is gone comes with it.
        id: u32,
        /// Empty for a magnet, which then has its hashes instead.
        torrent: Vec<u8>,
        v1: Vec<u8>,
        v2: Vec<u8>,
        limits: LtLimits,
        /// One of 0 to 7 for each file; empty while they aren't known.
        priorities: Vec<u8>,
        /// The pieces that are here, the first in the highest bit; empty when nobody knows.
        have: Vec<u8>,
        pieces: u32,
        unfinished: Vec<LtUnfinished>,
        peers: Vec<LtEndpoint>,
        paused: bool,
        private_torrent: bool,
        sequential: bool,
        stop_when_ready: bool,
        /// Only the metadata is wanted.
        listing: bool,
        down: i32,
        up: i32,
        connections: i32,
    }

    #[derive(Clone, Debug, Default)]
    struct LtState {
        id: u32,
        /// libtorrent's `torrent_status::state_t`.
        state: u8,
        paused: bool,
        finished: bool,
        has_metadata: bool,
        has_incoming: bool,
        error: String,
        done: i64,
        wanted_done: i64,
        wanted: i64,
        total: i64,
        uploaded: i64,
        downloaded: i64,
        failed: i64,
        redundant: i64,
        down_rate: i32,
        up_rate: i32,
        peers: i32,
        connections: i32,
        seeds: i32,
        known: i32,
        pieces: i32,
        progress_ppm: i32,
        /// Only after `post_map`.
        map: Vec<u8>,
        map_len: u32,
    }

    #[derive(Clone, Debug, Default)]
    struct LtPeer {
        addr: LtEndpoint,
        client: String,
        connecting: bool,
        incoming: bool,
        seed: bool,
        utp: bool,
        rc4: bool,
        encrypted: bool,
        /// libtorrent's `peer_source_flags_t`.
        source: u32,
        down: i64,
        up: i64,
        down_rate: i32,
        up_rate: i32,
        pieces: i32,
        errors: i32,
    }
    #[derive(Clone, Debug, Default)]
    struct LtPeers {
        id: u32,
        peers: Vec<LtPeer>,
    }
    #[derive(Clone, Debug, Default)]
    struct LtFiles {
        id: u32,
        bytes: Vec<i64>,
    }
    #[derive(Clone, Copy, Debug, Default)]
    struct LtPart {
        piece: u32,
        blocks: u32,
        finished: u32,
        writing: u32,
        bytes: u32,
    }
    #[derive(Clone, Debug, Default)]
    struct LtParts {
        id: u32,
        parts: Vec<LtPart>,
    }
    #[derive(Clone, Debug, Default)]
    struct LtAvailability {
        id: u32,
        counts: Vec<i32>,
    }
    #[derive(Clone, Debug, Default)]
    struct LtResume {
        id: u32,
        have: Vec<u8>,
        pieces: u32,
        unfinished: Vec<LtUnfinished>,
        info: Vec<u8>,
    }

    #[derive(Debug)]
    enum LtEventKind {
        Added,
        Removed,
        Checked,
        Paused,
        Resumed,
        Finished,
        PrioritiesSet,
        Metadata,
        MetadataFailed,
        TorrentError,
        FileError,
        ResumeFailed,
        Listening,
        ListenFailed,
        ExternalIp,
        PortMapped,
        PortMapError,
        Blocked,
        Dropped,
        SocksError,
        SessionError,
    }
    /// `number` is the operation for errors, the external port for `PortMapped`; `more` names a file or an adapter.
    #[derive(Clone, Debug)]
    struct LtEvent {
        kind: LtEventKind,
        id: u32,
        number: i32,
        code: i32,
        utp: bool,
        text: String,
        more: String,
        endpoint: LtEndpoint,
    }

    #[derive(Default)]
    struct LtBatch {
        events: Vec<LtEvent>,
        states: Vec<LtState>,
        peers: Vec<LtPeers>,
        files: Vec<LtFiles>,
        parts: Vec<LtParts>,
        availability: Vec<LtAvailability>,
        resumes: Vec<LtResume>,
        /// Every counter by its number from `metric`; empty unless asked for.
        counters: Vec<i64>,
        /// A `state_update_alert` came, even one without torrents.
        updated: bool,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct LtLayout {
        hash: [u8; 20],
        piece_len: u32,
        total: u64,
        sizes: Vec<u64>,
    }

    #[derive(Debug)]
    enum LtDiskError {
        None,
        Aborted,
        NotFound,
        NoSpace,
        Short,
        Other,
    }
    #[derive(Clone, Debug)]
    struct LtProblem {
        kind: LtDiskError,
        /// The system's own number, for `Other`.
        code: i32,
        /// Always a real file number when there is a problem: libtorrent skips the rest of a missing file by it.
        file: i32,
    }
    #[derive(Clone, Debug)]
    struct LtAnswer {
        job: u64,
        problem: LtProblem,
        /// A read's bytes, or a hash's twenty.
        data: Vec<u8>,
        /// The SHA-256 of each block, one after another.
        more: Vec<u8>,
        /// For a check: 0 is right, 1 asks for a full one, 2 is a disk that can't be reached.
        status: u8,
    }

    extern "Rust" {
        type DiskBridge;
        fn start(self: &DiskBridge, host: SharedPtr<DiskHost>);
        fn open(self: &DiskBridge, storage: u32, layout: LtLayout);
        fn close(self: &DiskBridge, storage: u32);
        fn read(self: &DiskBridge, job: u64, storage: u32, piece: u32, start: u32, len: u32);
        fn write(self: &DiskBridge, job: u64, storage: u32, piece: u32, start: u32, data: &[u8]) -> bool;
        fn hash(self: &DiskBridge, job: u64, storage: u32, piece: u32, v1: bool, v2: u32);
        fn hash2(self: &DiskBridge, job: u64, storage: u32, piece: u32, start: u32);
        fn check(self: &DiskBridge, job: u64, storage: u32, resumed: bool, have: Vec<u8>);
        fn stop(self: &DiskBridge, job: u64, storage: u32);
        fn clear(self: &DiskBridge, job: u64, storage: u32, piece: u32);
        fn abort(self: &DiskBridge);

        type Waker;
        fn wake(self: &Waker);
    }

    unsafe extern "C++" {
        include!("disk.h");
        include!("session.h");

        type DiskHost;
        fn done(self: &DiskHost, answers: Vec<LtAnswer>);
        fn drained(self: &DiskHost);

        type LtSession;
        fn new_session(
            settings: &LtSettings,
            dht: &[u8],
            disk: Box<DiskBridge>,
            waker: Box<Waker>,
        ) -> Result<SharedPtr<LtSession>>;
        fn apply(self: &LtSession, settings: &LtSettings) -> Result<()>;
        fn set_filter(self: &LtSession, blocked: &[LtRange]) -> Result<()>;
        fn reopen_network(self: &LtSession) -> Result<()>;
        fn pause(self: &LtSession) -> Result<()>;
        fn resume(self: &LtSession) -> Result<()>;

        /// The other calls know the torrent once its `Added` was drained.
        fn add(self: &LtSession, torrent: &LtAdd) -> Result<()>;
        fn remove(self: &LtSession, id: u32) -> Result<()>;
        fn pause_torrent(self: &LtSession, id: u32) -> Result<()>;
        fn resume_torrent(self: &LtSession, id: u32) -> Result<()>;
        fn recheck(self: &LtSession, id: u32) -> Result<()>;
        fn set_priorities(self: &LtSession, id: u32, files: &[u8]) -> Result<()>;
        fn set_piece_priorities(self: &LtSession, id: u32, pieces: &[u32], priority: u8) -> Result<()>;
        fn set_limits(self: &LtSession, id: u32, down: i32, up: i32) -> Result<()>;
        fn set_connections(self: &LtSession, id: u32, most: i32) -> Result<()>;
        fn set_sequential(self: &LtSession, id: u32, on: bool) -> Result<()>;
        fn set_stop_when_ready(self: &LtSession, id: u32, on: bool) -> Result<()>;
        /// `encrypted` tries an encrypted connection before a plain one; on its own libtorrent does it the other way
        /// round and waits a minute in between.
        fn connect_peers(self: &LtSession, id: u32, peers: &[LtEndpoint], source: u8, encrypted: bool) -> Result<()>;
        fn dht_announce(self: &LtSession, id: u32) -> Result<()>;

        fn post_updates(self: &LtSession) -> Result<()>;
        fn post_stats(self: &LtSession) -> Result<()>;
        fn post_map(self: &LtSession, id: u32) -> Result<()>;
        fn post_peers(self: &LtSession, id: u32) -> Result<()>;
        fn post_files(self: &LtSession, id: u32) -> Result<()>;
        fn post_parts(self: &LtSession, id: u32) -> Result<()>;
        fn post_availability(self: &LtSession, id: u32) -> Result<()>;
        fn save_resume(self: &LtSession, id: u32, with_info: bool, only_if_changed: bool) -> Result<()>;
        /// Waits for the network thread; only while closing.
        fn dht_state(self: &LtSession) -> Result<Vec<u8>>;
        fn drain(self: &LtSession) -> Result<LtBatch>;
        /// Waits until every thread of the session is gone; the caller is a thread that may wait.
        fn close(self: &LtSession) -> Result<()>;

        /// The number of a counter in `LtBatch::counters`, below zero when there is none.
        fn metric(name: &str) -> i32;
        /// Whether libtorrent has a setting of this name.
        fn has_setting(name: &str) -> bool;
        fn version() -> String;
        /// How many buffers libtorrent was given and hasn't given back.
        fn buffers_out() -> i64;
    }
}

// SAFETY: libtorrent's session and handles may be used from any thread, and what the wrappers keep is behind a mutex.
unsafe impl Send for ffi::LtSession {}
unsafe impl Sync for ffi::LtSession {}
// SAFETY: answers are handed over behind a mutex; the rest is only touched on the network thread.
unsafe impl Send for ffi::DiskHost {}
unsafe impl Sync for ffi::DiskHost {}

impl LtEndpoint {
    pub fn of(addr: std::net::SocketAddr) -> Self {
        let mut ip = [0; 16];
        match addr.ip() {
            std::net::IpAddr::V4(a) => ip[..4].copy_from_slice(&a.octets()),
            std::net::IpAddr::V6(a) => ip = a.octets(),
        }
        Self {
            ip,
            port: addr.port(),
            v6: addr.is_ipv6(),
        }
    }

    pub fn addr(&self) -> std::net::SocketAddr {
        let ip: std::net::IpAddr = if self.v6 {
            std::net::Ipv6Addr::from(self.ip).into()
        } else {
            std::net::Ipv4Addr::new(self.ip[0], self.ip[1], self.ip[2], self.ip[3]).into()
        };
        std::net::SocketAddr::new(ip, self.port)
    }
}
