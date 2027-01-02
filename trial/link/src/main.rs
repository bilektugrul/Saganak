//! The smallest program with libtorrent in it: opens a session and closes it again.

use saganak_lt::{
    Disk, DiskBridge, DiskHost, LtBool, LtLayout, LtSettings, LtText, Waker, metric, new_session, version,
};

struct Nothing;

impl Disk for Nothing {
    fn start(&self, _: saganak_lt::SharedPtr<DiskHost>) {}
    fn open(&self, _: u32, _: LtLayout) {}
    fn close(&self, _: u32) {}
    fn read(&self, _: u64, _: u32, _: u32, _: u32, _: u32) {}
    fn write(&self, _: u64, _: u32, _: u32, _: u32, _: &[u8]) -> bool {
        false
    }
    fn hash(&self, _: u64, _: u32, _: u32, _: bool, _: u32) {}
    fn hash2(&self, _: u64, _: u32, _: u32, _: u32) {}
    fn check(&self, _: u64, _: u32, _: bool, _: Vec<u8>) {}
    fn stop(&self, _: u64, _: u32) {}
    fn clear(&self, _: u64, _: u32, _: u32) {}
    fn abort(&self) {}
}

fn main() {
    let off = |name: &str| LtBool {
        name: name.into(),
        value: false,
    };
    let settings = LtSettings {
        bools: ["enable_dht", "enable_lsd", "enable_upnp", "enable_natpmp"]
            .map(off)
            .into(),
        texts: vec![LtText {
            name: "listen_interfaces".into(),
            value: "127.0.0.1:0".into(),
        }],
        ..LtSettings::default()
    };
    assert!(metric("net.recv_bytes") >= 0, "the counters have other names");
    for _ in 0..3 {
        let disk = Box::new(DiskBridge(Box::new(Nothing)));
        let session = new_session(&settings, &[], disk, Box::new(Waker(Box::new(|| ())))).expect("a session");
        session.resume().expect("it runs");
        session.close().expect("it ends");
    }
    println!("libtorrent {} opens and closes", version());
}
