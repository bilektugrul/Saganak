use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use saganak_testkit::swarm::{
    CountingResolver, Quota, SlowFile, Tracker, mapped_address_tracker, redirecting_tracker, socks5,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn fetch(addr: &str, path: &str) -> Vec<u8> {
    let mut s = TcpStream::connect(addr).await.expect("connect");
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes())
        .await
        .expect("write");
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.expect("read");
    out
}

async fn get(addr: &str, path: &str) -> String {
    String::from_utf8_lossy(&fetch(addr, path).await).into_owned()
}

#[tokio::test]
async fn redirecting_tracker_answers_302() {
    let tracker = redirecting_tracker("http://127.0.0.1:1/announce").await;
    let reply = get(&tracker.addr.to_string(), "/announce?info_hash=x").await;
    assert!(reply.starts_with("HTTP/1.1 302"), "{reply}");
    assert!(reply.contains("Location: http://127.0.0.1:1/announce"));
}

#[tokio::test]
async fn mapped_tracker_lists_a_mapped_peer() {
    let tracker = mapped_address_tracker("127.0.0.1:6881".parse().expect("an address")).await;
    let hash = "%07".repeat(20);
    let body = fetch(&tracker.addr.to_string(), &format!("/announce?info_hash={hash}&port=1")).await;
    let mapped = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 127, 0, 0, 1, 0x1A, 0xE1];
    assert!(
        body.windows(mapped.len()).any(|w| w == mapped),
        "{}",
        String::from_utf8_lossy(&body)
    );
}

#[tokio::test]
async fn plain_tracker_still_lists_ipv4_peers() {
    let tracker = Tracker::start().await;
    tracker.add_peer([7; 20], "127.0.0.1:6881".parse().expect("an address"));
    let hash = "%07".repeat(20);
    let reply = get(&tracker.addr.to_string(), &format!("/announce?info_hash={hash}&port=1")).await;
    assert!(reply.contains("5:peers6:"), "{reply}");
}

#[test]
fn quota_fails_like_a_full_disk_and_lifts() {
    let quota = Quota::new(10);
    quota.charge(6).expect("fits");
    let err = quota.charge(5).expect_err("over the limit");
    if cfg!(windows) {
        assert_eq!(err.raw_os_error(), Some(112));
    } else {
        assert_eq!(err.kind(), std::io::ErrorKind::StorageFull);
    }
    assert_eq!(quota.used.load(Ordering::SeqCst), 6);
    quota.lift();
    quota.charge(1000).expect("lifted");
}

#[test]
fn slow_file_waits() {
    let started = Instant::now();
    SlowFile {
        delay: Duration::from_millis(30),
    }
    .wait();
    assert!(started.elapsed() >= Duration::from_millis(30));
}

#[tokio::test]
async fn resolver_counts_lookups() {
    let resolver = CountingResolver::default();
    let found = resolver.resolve("127.0.0.1", 80).await.expect("a lookup");
    resolver.resolve("localhost", 80).await.expect("a lookup");
    assert_eq!(found[0].port(), 80);
    assert_eq!(resolver.count(), 2);
}

#[tokio::test]
async fn socks5_relays_and_records_the_target() {
    let tracker = Tracker::start().await;
    let proxy = socks5().await;
    let mut s = TcpStream::connect(proxy.addr).await.expect("connect");
    s.write_all(&[5, 1, 0]).await.expect("greeting");
    let mut choice = [0u8; 2];
    s.read_exact(&mut choice).await.expect("method");
    assert_eq!(choice, [5, 0]);
    let port = tracker.addr.port().to_be_bytes();
    s.write_all(&[5, 1, 0, 1, 127, 0, 0, 1, port[0], port[1]])
        .await
        .expect("connect request");
    let mut answer = [0u8; 10];
    s.read_exact(&mut answer).await.expect("connect answer");
    assert_eq!(answer[1], 0);
    s.write_all(b"GET /scrape HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .expect("request");
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.expect("reply");
    assert!(String::from_utf8_lossy(&out).contains("d5:filesdee"));
    assert_eq!(proxy.seen(), vec![tracker.addr.to_string()]);
}
