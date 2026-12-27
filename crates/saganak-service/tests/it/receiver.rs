#![allow(clippy::unwrap_used)]

use std::net::Ipv4Addr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::service::{OFFLINE, start};

async fn send(port: u16, first: &str, code: &str, body: &str) -> String {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
    let head = format!(
        "{first} HTTP/1.1\r\nX-Saganak-Code: {code}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap_or_default();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn the_receiver_keeps_its_port_and_drops_the_old_code() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), OFFLINE, |s| s.receive_links = true);
    let service = &app.service;
    let port = service.start_receiver("PC", "1.0.0").await.unwrap().unwrap();
    let old = service.receiver_code();
    assert_eq!(old.len(), 6);
    assert_eq!(service.start_receiver("PC", "1.0.0").await.unwrap(), Some(port));
    assert_eq!(service.receiver_port(), Some(port));

    let add = r#"{"type":"add","items":[{"url":"https://example.com/a.zip"}]}"#;
    let reply = send(port, "POST /add", &old, add).await;
    assert!(reply.contains(r#""pending":true"#), "{reply}");
    assert_eq!(service.requests().len(), 1);
    assert_eq!(service.downloads().len(), 0);
    let list = send(port, "GET /downloads", &old, "").await;
    assert!(list.starts_with("HTTP/1.1 404"), "links only: {list}");

    let new = service.renew_receiver_code().await;
    assert_ne!(new, old);
    assert_eq!(service.receiver_port(), Some(port));
    assert!(send(port, "GET /ping", &old, "").await.starts_with("HTTP/1.1 401"));
    assert!(send(port, "GET /ping", &new, "").await.starts_with("HTTP/1.1 200"));

    service.update_settings(|s| s.remote_control = true);
    assert_eq!(service.start_receiver("PC", "1.0.0").await.unwrap(), Some(port));
    assert!(send(port, "GET /downloads", &new, "").await.starts_with("HTTP/1.1 200"));

    service.update_settings(|s| (s.receive_links, s.remote_control) = (false, false));
    assert_eq!(service.start_receiver("PC", "1.0.0").await.unwrap(), None);
    assert_eq!(service.receiver_port(), None);

    service.update_settings(|s| s.receive_links = true);
    let port = service.start_receiver("PC", "1.0.0").await.unwrap().unwrap();
    service.shutdown().await;
    assert_eq!(service.receiver_port(), None);
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_err());
}
