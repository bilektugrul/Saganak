#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use saganak_domain::request::RequestOptions;
use saganak_net::{ClientConfig, HttpClient, ProxyChoice};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A proxy that answers every request itself and hands back the request line it got.
async fn fake_proxy() -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut buf = vec![0; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                let _ = tx.send(head);
                let _ = socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nproxied")
                    .await;
            });
        }
    });
    (format!("http://{addr}"), rx)
}

async fn fetch(proxy: ProxyChoice) -> Vec<u8> {
    let client = HttpClient::new(&ClientConfig {
        http2: false,
        proxy,
        ..ClientConfig::default()
    })
    .unwrap();
    let request = client.get("http://files.invalid/a.bin", &RequestOptions::default(), None);
    client.send(request).await.unwrap().bytes().await.unwrap()
}

#[tokio::test]
async fn a_fixed_proxy_carries_every_request() {
    let (proxy, mut seen) = fake_proxy().await;
    assert_eq!(fetch(ProxyChoice::Fixed(proxy)).await, b"proxied");
    assert_eq!(seen.recv().await.unwrap(), "GET http://files.invalid/a.bin HTTP/1.1");
}

#[tokio::test]
async fn a_lookup_picks_the_proxy_per_address() {
    let (proxy, mut seen) = fake_proxy().await;
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    let lookup = Arc::new(move |url: &str| {
        log.lock().unwrap().push(url.to_owned());
        url.contains("files.invalid").then(|| proxy.clone())
    });
    assert_eq!(fetch(ProxyChoice::Lookup(lookup)).await, b"proxied");
    assert!(seen.recv().await.unwrap().starts_with("GET http://files.invalid/"));
    assert!(asked.lock().unwrap().iter().any(|u| u.contains("files.invalid")));
}
