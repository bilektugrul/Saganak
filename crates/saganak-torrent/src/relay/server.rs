//! The relay's HTTP side: tiny, local only, and refusing anything that isn't librqbit announcing.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use super::{Relay, RouteId};

pub const MAX_HEAD: usize = 8 * 1024;
pub const MAX_BODY: usize = 2 * 1024 * 1024;
pub const REQUEST_TIME: Duration = Duration::from_secs(20);

pub struct Head {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
}

pub fn parse_head(raw: &[u8]) -> Option<Head> {
    let text = std::str::from_utf8(raw).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let target = first.next()?.to_owned();
    let headers = lines
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    Some(Head {
        method,
        target,
        headers,
    })
}

/// The status to refuse a request with, or the route and query to forward.
pub fn check(head: &Head, own_host: &str) -> Result<(RouteId, String), u16> {
    if head.method != "GET" {
        return Err(405);
    }
    let header = |name: &str| head.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    if header("host") != Some(own_host) {
        return Err(421);
    }
    if header("origin").is_some()
        || header("referer").is_some()
        || head.headers.iter().any(|(k, _)| k.starts_with("sec-fetch-"))
    {
        return Err(403);
    }
    let (path, query) = head.target.split_once('?').unwrap_or((&head.target, ""));
    let id = path.strip_prefix("/t/").and_then(RouteId::from_hex).ok_or(404_u16)?;
    Ok((id, query.to_owned()))
}

async fn read_head(socket: &mut TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        if buf.len() > MAX_HEAD {
            return None;
        }
        let n = socket.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Some(buf)
}

pub async fn reply(socket: &mut TcpStream, status: u16, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = socket.write_all(head.as_bytes()).await;
    let _ = socket.write_all(body).await;
    let _ = socket.shutdown().await;
}

pub async fn serve(relay: Arc<Relay>, mut socket: TcpStream) {
    let work = async {
        let Some(raw) = read_head(&mut socket).await else {
            return;
        };
        let Some(head) = parse_head(&raw) else {
            reply(&mut socket, 400, b"").await;
            return;
        };
        match check(&head, &relay.host()) {
            Err(status) => reply(&mut socket, status, b"").await,
            Ok((id, query)) => match relay.route_of(&id) {
                None => reply(&mut socket, 404, b"").await,
                Some(route) => match relay.forward(&route, &query).await {
                    Some((status, body)) => reply(&mut socket, status, &body).await,
                    None => reply(&mut socket, 502, b"").await,
                },
            },
        }
    };
    let _ = tokio::time::timeout(REQUEST_TIME, work).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Head {
        parse_head(text.as_bytes()).unwrap()
    }

    #[test]
    fn only_librqbit_announces_pass() {
        let id = RouteId([3; 16]);
        let path = format!("/t/{}?info_hash=%01", id.hex());
        let ok = head(&format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:9\r\n\r\n"));
        assert_eq!(check(&ok, "127.0.0.1:9"), Ok((id, "info_hash=%01".into())));
        let evil = head(&format!("GET {path} HTTP/1.1\r\nHost: evil.example\r\n\r\n"));
        assert_eq!(check(&evil, "127.0.0.1:9"), Err(421));
        let browser = head(&format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:9\r\nOrigin: https://x\r\n\r\n"
        ));
        assert_eq!(check(&browser, "127.0.0.1:9"), Err(403));
        let fetch = head(&format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:9\r\nSec-Fetch-Mode: cors\r\n\r\n"
        ));
        assert_eq!(check(&fetch, "127.0.0.1:9"), Err(403));
        let random = head("GET /t/00112233 HTTP/1.1\r\nHost: 127.0.0.1:9\r\n\r\n");
        assert_eq!(check(&random, "127.0.0.1:9"), Err(404));
        let post = head(&format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1:9\r\n\r\n"));
        assert_eq!(check(&post, "127.0.0.1:9"), Err(405));
    }
}
