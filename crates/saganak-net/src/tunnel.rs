//! A proxy on 127.0.0.1 that a helper program (yt-dlp) connects through, so its requests use Sağanak's DNS
//! choice (`DoH`) and network adapter, and leave from the same address as the downloads (sites tie signed links to
//! the address that asked for them).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::task::AbortHandle;

use crate::dns::FallbackResolver;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const HEAD_LIMIT: usize = 16 * 1024;
const USER: &str = "saganak";

/// A running proxy; it stops when dropped.
pub struct Tunnel {
    addr: SocketAddr,
    token: String,
    task: AbortHandle,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn token() -> String {
    (0..2).fold(String::new(), |mut s, _| {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(u64::from(std::process::id()));
        let _ = std::fmt::Write::write_fmt(&mut s, format_args!("{:016x}", h.finish()));
        s
    })
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(T[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

impl Tunnel {
    /// Starts a proxy that looks hosts up with `resolver` and connects from `local_address` when set.
    pub async fn start(resolver: FallbackResolver, local_address: Option<IpAddr>) -> std::io::Result<Self> {
        let listener = TcpListener::bind((IpAddr::from([127, 0, 0, 1]), 0)).await?;
        let addr = listener.local_addr()?;
        let token = token();
        let auth = format!("Basic {}", base64(format!("{USER}:{token}").as_bytes()));
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let resolver = resolver.clone();
                let auth = auth.clone();
                tokio::spawn(async move {
                    let _ = serve(stream, &resolver, local_address, &auth).await;
                });
            }
        })
        .abort_handle();
        Ok(Self { addr, token, task })
    }

    /// The address to give the helper (`--proxy`).
    pub fn proxy_url(&self) -> String {
        format!("http://{USER}:{}@{}", self.token, self.addr)
    }
}

struct Head {
    method: String,
    target: String,
    version: String,
    auth: Option<String>,
    /// The bytes after the request line (headers and anything already read past them).
    rest: Vec<u8>,
}

async fn read_head(stream: &mut TcpStream) -> std::io::Result<Head> {
    let mut buf = Vec::with_capacity(1024);
    let end = loop {
        let mut chunk = [0u8; 2048];
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > HEAD_LIMIT {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    };
    let text = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target, version) = (
        first.next().unwrap_or_default().to_owned(),
        first.next().unwrap_or_default().to_owned(),
        first.next().unwrap_or("HTTP/1.1").to_owned(),
    );
    let auth = lines.find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("proxy-authorization")
            .then(|| value.trim().to_owned())
    });
    let line_end = buf.windows(2).position(|w| w == b"\r\n").map_or(0, |i| i + 2);
    Ok(Head {
        method,
        target,
        version,
        auth,
        rest: buf[line_end..].to_vec(),
    })
}

/// `host:port` split, with brackets taken off an IPv6 host.
fn split_host(authority: &str, default_port: u16) -> Option<(String, u16)> {
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(':') && p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse().ok()?),
        _ => (authority, default_port),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (!host.is_empty()).then(|| (host.to_owned(), port))
}

async fn connect(
    resolver: &FallbackResolver,
    local: Option<IpAddr>,
    host: &str,
    port: u16,
) -> std::io::Result<TcpStream> {
    let addrs = resolver
        .lookup(host)
        .await
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::NotFound, e.to_string()))?;
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    for ip in addrs {
        if local.is_some_and(|l| l.is_ipv4() != ip.is_ipv4()) {
            continue;
        }
        let socket = if ip.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        if let Some(l) = local {
            socket.bind(SocketAddr::new(l, 0))?;
        }
        match tokio::time::timeout(CONNECT_TIMEOUT, socket.connect(SocketAddr::new(ip, port))).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last = e,
            Err(_) => last = std::io::ErrorKind::TimedOut.into(),
        }
    }
    Err(last)
}

/// Drops the `Proxy-Authorization` header from the headers in `rest`.
fn without_auth(rest: &[u8]) -> Vec<u8> {
    let end = rest
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(rest.len(), |i| i + 4);
    let head = String::from_utf8_lossy(&rest[..end]);
    let mut out: Vec<u8> = head
        .split_inclusive("\r\n")
        .filter(|l| !l.to_ascii_lowercase().starts_with("proxy-"))
        .collect::<String>()
        .into_bytes();
    out.extend_from_slice(&rest[end..]);
    out
}

async fn serve(
    mut client: TcpStream,
    resolver: &FallbackResolver,
    local: Option<IpAddr>,
    auth: &str,
) -> std::io::Result<()> {
    let head = read_head(&mut client).await?;
    if head.auth.as_deref() != Some(auth) {
        client
            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"saganak\"\r\nContent-Length: 0\r\n\r\n")
            .await?;
        return Ok(());
    }
    if head.method.eq_ignore_ascii_case("CONNECT") {
        let Some((host, port)) = split_host(&head.target, 443) else {
            return client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
        };
        let Ok(mut server) = connect(resolver, local, &host, port).await else {
            return client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await;
        };
        client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await?;
        let leftover = &head.rest[head.rest.windows(4).position(|w| w == b"\r\n\r\n").map_or(0, |i| i + 4)..];
        server.write_all(leftover).await?;
        tokio::io::copy_bidirectional(&mut client, &mut server).await?;
        return Ok(());
    }
    let Some(after) = head.target.strip_prefix("http://") else {
        return client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
    };
    let (authority, path) = after
        .split_once('/')
        .map_or((after, "/".to_owned()), |(a, p)| (a, format!("/{p}")));
    let Some((host, port)) = split_host(authority, 80) else {
        return client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
    };
    let Ok(mut server) = connect(resolver, local, &host, port).await else {
        return client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await;
    };
    server
        .write_all(format!("{} {path} {}\r\n", head.method, head.version).as_bytes())
        .await?;
    server.write_all(&without_auth(&head.rest)).await?;
    tokio::io::copy_bidirectional(&mut client, &mut server).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_base64_like_the_standard() {
        assert_eq!(base64(b"saganak:abc"), "c2FnYW5hazphYmM=");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"abc"), "YWJj");
    }

    #[test]
    fn splits_hosts_and_ports() {
        assert_eq!(split_host("example.com:443", 80), Some(("example.com".into(), 443)));
        assert_eq!(split_host("example.com", 80), Some(("example.com".into(), 80)));
        assert_eq!(split_host("[::1]:8080", 80), Some(("::1".into(), 8080)));
        assert_eq!(split_host(":443", 80), None);
    }

    async fn echo_server() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let body = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    let _ = s.write_all(reply.as_bytes()).await;
                });
            }
        });
        addr
    }

    async fn ask(proxy: SocketAddr, request: &str) -> String {
        let mut s = TcpStream::connect(proxy).await.unwrap();
        s.write_all(request.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
        String::from_utf8_lossy(&out).into_owned()
    }

    #[tokio::test]
    async fn tunnels_and_forwards_only_with_the_token() {
        let target = echo_server().await;
        let tunnel = Tunnel::start(FallbackResolver::new(), None).await.unwrap();
        let auth = format!("Basic {}", base64(format!("{USER}:{}", tunnel.token).as_bytes()));
        assert!(tunnel.proxy_url().starts_with("http://saganak:"));

        let refused = ask(tunnel.addr, &format!("CONNECT {target} HTTP/1.1\r\n\r\n")).await;
        assert!(refused.starts_with("HTTP/1.1 407"), "{refused}");

        let mut s = TcpStream::connect(tunnel.addr).await.unwrap();
        s.write_all(format!("CONNECT {target} HTTP/1.1\r\nProxy-Authorization: {auth}\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut buf = vec![0; 512];
        let n = s.read(&mut buf).await.unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"));
        s.write_all(b"hello through").await.unwrap();
        let mut out = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
        assert!(String::from_utf8_lossy(&out).ends_with("hello through"));

        let plain = ask(
            tunnel.addr,
            &format!("GET http://{target}/p?q=1 HTTP/1.1\r\nHost: x\r\nProxy-Authorization: {auth}\r\n\r\n"),
        )
        .await;
        assert!(plain.contains("GET /p?q=1 HTTP/1.1"), "{plain}");
        assert!(!plain.to_ascii_lowercase().contains("proxy-authorization"), "{plain}");
    }
}
