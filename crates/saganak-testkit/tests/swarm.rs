use saganak_testkit::swarm::{PIECE, Tracker, make_content};
use sha1::{Digest, Sha1};

#[test]
fn content_hash_matches() {
    let content = make_content(&[("a.bin", 40_000), ("dir/b.bin", 5)], PIECE, &[]);
    let info_start = content
        .torrent
        .windows(6)
        .position(|w| w == b"4:info")
        .expect("an info key")
        + 6;
    let info = &content.torrent[info_start..content.torrent.len() - 1];
    assert_eq!(<[u8; 20]>::from(Sha1::digest(info)), content.info_hash);
    assert_eq!(
        std::fs::read(content.path("dir/b.bin")).expect("the file"),
        content.bytes_of(1)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tracker_records_announces() {
    let tracker = Tracker::start().await;
    let hash = [7u8; 20];
    let escaped = "%07".repeat(20);
    let url = format!(
        "{}?info_hash={escaped}&port=6881&event=started&passkey=x",
        tracker.url()
    );
    let reply = get(&url).await;
    assert!(reply.contains("8:intervali5e"), "{reply}");
    let seen = tracker.announces();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].info_hash, hash);
    assert_eq!(seen[0].port, 6881);
    assert_eq!(seen[0].event.as_deref(), Some("started"));
    assert!(seen[0].query.ends_with("passkey=x"));
}

async fn get(url: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url.strip_prefix("http://").expect("an http url");
    let (host, path) = rest.split_once('/').expect("a path");
    let mut s = tokio::net::TcpStream::connect(host).await.expect("connect");
    s.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
        .await
        .expect("write");
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.expect("read");
    String::from_utf8_lossy(&out).into_owned()
}
