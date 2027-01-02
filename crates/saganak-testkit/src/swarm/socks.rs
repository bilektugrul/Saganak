//! SOCKS5, SOCKS4 and HTTP proxies that only connect, without a password, and record every target.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub struct TestProxy {
    scheme: &'static str,
    pub addr: SocketAddr,
    pub targets: Arc<Mutex<Vec<String>>>,
    accept: JoinHandle<()>,
}

impl TestProxy {
    pub fn url(&self) -> String {
        format!("{}://{}", self.scheme, self.addr)
    }

    /// The `host:port` targets asked for so far.
    pub fn seen(&self) -> Vec<String> {
        self.targets.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for TestProxy {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

pub async fn socks5() -> TestProxy {
    proxy("socks5").await
}

pub async fn socks4() -> TestProxy {
    proxy("socks4").await
}

pub async fn http_connect() -> TestProxy {
    proxy("http").await
}

async fn proxy(scheme: &'static str) -> TestProxy {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a local port");
    let addr = listener.local_addr().expect("local address");
    let targets = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&targets);
    let accept = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let _ = match scheme {
                    "socks5" => relay5(socket, &seen).await,
                    "socks4" => relay4(socket, &seen).await,
                    _ => relay_http(socket, &seen).await,
                };
            });
        }
    });
    TestProxy {
        scheme,
        addr,
        targets,
        accept,
    }
}

async fn until(client: &mut TcpStream, end: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut text = Vec::new();
    while !text.ends_with(end) {
        text.push(client.read_u8().await?);
    }
    text.truncate(text.len() - end.len());
    Ok(text)
}

async fn carry(
    mut client: TcpStream,
    target: String,
    seen: &Mutex<Vec<String>>,
    yes: &[u8],
    no: &[u8],
) -> std::io::Result<()> {
    seen.lock().unwrap_or_else(PoisonError::into_inner).push(target.clone());
    let Ok(mut upstream) = TcpStream::connect(&target).await else {
        return client.write_all(no).await;
    };
    client.write_all(yes).await?;
    tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

async fn relay4(mut client: TcpStream, seen: &Mutex<Vec<String>>) -> std::io::Result<()> {
    let _version_and_command = client.read_u16().await?;
    let port = client.read_u16().await?;
    let ip = Ipv4Addr::from(client.read_u32().await?);
    until(&mut client, &[0]).await?;
    let host = if ip.octets()[..3] == [0, 0, 0] {
        String::from_utf8_lossy(&until(&mut client, &[0]).await?).into_owned()
    } else {
        ip.to_string()
    };
    let (yes, no) = ([0, 90, 0, 0, 0, 0, 0, 0], [0, 91, 0, 0, 0, 0, 0, 0]);
    carry(client, format!("{host}:{port}"), seen, &yes, &no).await
}

/// CONNECT, and plain requests with a whole address, as web pages without TLS are asked for.
async fn relay_http(mut client: TcpStream, seen: &Mutex<Vec<String>>) -> std::io::Result<()> {
    let head = String::from_utf8_lossy(&until(&mut client, b"\r\n\r\n").await?).into_owned();
    let target = head.split(' ').nth(1).unwrap_or_default().to_owned();
    if head.starts_with("CONNECT ") {
        let (yes, no) = (b"HTTP/1.1 200 OK\r\n\r\n", b"HTTP/1.1 502 Bad Gateway\r\n\r\n");
        return carry(client, target, seen, yes, no).await;
    }
    let rest = target.trim_start_matches("http://");
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    seen.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(host.to_owned());
    let mut server = TcpStream::connect(host).await?;
    let request = format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    server.write_all(request.as_bytes()).await?;
    tokio::io::copy(&mut server, &mut client).await?;
    client.shutdown().await
}

async fn relay5(mut client: TcpStream, seen: &Mutex<Vec<String>>) -> std::io::Result<()> {
    let mut head = [0u8; 2];
    client.read_exact(&mut head).await?;
    let mut methods = vec![0u8; usize::from(head[1])];
    client.read_exact(&mut methods).await?;
    client.write_all(&[5, 0]).await?;
    let mut request = [0u8; 4];
    client.read_exact(&mut request).await?;
    if request[1] != 1 {
        return client.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await;
    }
    let host = match request[3] {
        1 => {
            let mut ip = [0u8; 4];
            client.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        3 => {
            let len = client.read_u8().await?;
            let mut name = vec![0u8; usize::from(len)];
            client.read_exact(&mut name).await?;
            String::from_utf8_lossy(&name).into_owned()
        }
        4 => {
            let mut ip = [0u8; 16];
            client.read_exact(&mut ip).await?;
            format!("[{}]", Ipv6Addr::from(ip))
        }
        _ => return Ok(()),
    };
    let port = client.read_u16().await?;
    let target = format!("{host}:{port}");
    if request[1] != 1 {
        seen.lock().unwrap_or_else(PoisonError::into_inner).push(target);
        return client.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await;
    }
    let (yes, no) = ([5, 0, 0, 1, 0, 0, 0, 0, 0, 0], [5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
    carry(client, target, seen, &yes, &no).await
}
