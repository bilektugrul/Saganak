#![allow(clippy::unwrap_used)]

use std::net::Ipv4Addr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::service::{OFFLINE, start};

async fn send(port: u16, first: &str, code: &str, body: &str) -> String {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
    ask(stream, first, code, body).await
}

async fn ask(mut s: TcpStream, first: &str, code: &str, body: &str) -> String {
    let head = format!(
        "{first}\r\nX-Saganak-Code: {code}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(head.as_bytes()).await;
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
    let reply = send(port, "POST /add HTTP/1.1", &old, add).await;
    assert!(reply.contains(r#""pending":true"#), "{reply}");
    assert_eq!(service.requests().len(), 1);
    assert_eq!(service.downloads().len(), 0);
    let list = send(port, "GET /downloads HTTP/1.1", &old, "").await;
    assert!(list.starts_with("HTTP/1.1 404"), "links only: {list}");

    let new = service.renew_receiver_code().await;
    assert_ne!(new, old);
    assert_eq!(service.receiver_port(), Some(port));
    assert!(
        send(port, "GET /ping HTTP/1.1", &old, "")
            .await
            .starts_with("HTTP/1.1 401")
    );
    assert!(
        send(port, "GET /ping HTTP/1.1", &new, "")
            .await
            .starts_with("HTTP/1.1 200")
    );

    service.update_settings(|s| s.remote_control = true);
    assert_eq!(service.start_receiver("PC", "1.0.0").await.unwrap(), Some(port));
    assert!(
        send(port, "GET /downloads HTTP/1.1", &new, "")
            .await
            .starts_with("HTTP/1.1 200")
    );

    service.update_settings(|s| (s.receive_links, s.remote_control) = (false, false));
    assert_eq!(service.start_receiver("PC", "1.0.0").await.unwrap(), None);
    assert_eq!(service.receiver_port(), None);

    service.update_settings(|s| s.receive_links = true);
    let port = service.start_receiver("PC", "1.0.0").await.unwrap().unwrap();
    service.shutdown().await;
    assert_eq!(service.receiver_port(), None);
    // Another test may have been given the port meanwhile.
    if let Ok(stream) = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
        let answer = tokio::time::timeout(Duration::from_secs(5), ask(stream, "GET /ping HTTP/1.1", &new, "")).await;
        assert!(!answer.is_ok_and(|a| a.starts_with("HTTP/1.1 200")));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_apps_code_is_taken_over_once() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), OFFLINE, |s| s.receive_links = true);
    let service = &app.service;
    let made = service.adopt_receiver_code("12ab56", 0);
    assert_ne!(made, "12ab56");
    assert_eq!(service.adopt_receiver_code("482913", 5), made, "a code in use stays");

    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), OFFLINE, |s| s.receive_links = true);
    let service = &app.service;
    assert_eq!(service.adopt_receiver_code("482913", 5), "482913");
    assert_eq!(service.extension_seen_at(), 5);
    let port = service.start_receiver("Phone", "1.0.0").await.unwrap().unwrap();
    let firefox = "Mozilla/5.0 (Android 16; Mobile; rv:150.0) Gecko/150.0 Firefox/150.0";
    let first = format!("GET /ping HTTP/1.1\r\nUser-Agent: {firefox}");
    send(port, &first, "000000", "").await;
    assert_eq!(service.extension_seen_at(), 5, "a wrong code doesn't count");
    send(port, &first, "482913", "").await;
    assert!(service.extension_seen_at() > 5);
}
