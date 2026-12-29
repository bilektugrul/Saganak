#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_net::{ClientConfig, HttpClient, ProxyChoice};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// Answers every request and keeps connections open; counts the connections.
async fn server() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/f", listener.local_addr().unwrap());
    let opened = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&opened);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut socket = BufReader::new(socket);
                let mut line = String::new();
                while socket.read_line(&mut line).await.is_ok_and(|n| n > 0) {
                    if line == "\r\n" {
                        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                        socket.get_mut().write_all(reply).await.unwrap();
                    }
                    line.clear();
                }
            });
        }
    });
    (url, opened)
}

async fn read(client: &HttpClient, url: &str) {
    let request = client.get(url, &RequestOptions::default(), None);
    let mut response = client.send(request).await.unwrap();
    while response.chunk().await.unwrap().is_some() {}
    // The connection goes back to its pool a moment after the last byte.
    tokio::time::sleep(Duration::from_millis(200)).await;
}

#[tokio::test]
async fn a_client_with_new_connections_shares_none() {
    let (url, opened) = server().await;
    let client = HttpClient::new(&ClientConfig {
        proxy: ProxyChoice::Direct,
        ..ClientConfig::default()
    })
    .unwrap();
    read(&client, &url).await;
    read(&client, &url).await;
    assert_eq!(opened.load(Ordering::SeqCst), 1, "the open connection is used again");
    read(&client.with_new_connections().unwrap(), &url).await;
    assert_eq!(opened.load(Ordering::SeqCst), 2);
}
