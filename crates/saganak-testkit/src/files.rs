use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use crate::{parse_range, stall};

/// What a route answers.
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: &'static str,
    /// A wait before the reply is sent.
    pub delay: Duration,
    /// Sent as `Content-Encoding`; the body is served as given.
    pub encoding: Option<&'static str>,
    /// Sent whole even when a range is asked for.
    pub whole: bool,
    /// Sends nothing more after this many body bytes, but keeps the connection open.
    pub stall_after: Option<usize>,
}

impl Reply {
    pub fn status(status: u16) -> Self {
        Self {
            status,
            body: Vec::new(),
            content_type: "text/plain",
            delay: Duration::ZERO,
            encoding: None,
            whole: false,
            stall_after: None,
        }
    }

    pub fn ok(body: Vec<u8>) -> Self {
        Self {
            status: 200,
            body,
            content_type: "application/octet-stream",
            delay: Duration::ZERO,
            encoding: None,
            whole: false,
            stall_after: None,
        }
    }
}

type Route = Arc<dyn Fn(&str, Option<Vec<u8>>) -> Reply + Send + Sync>;

#[derive(Default)]
struct Inner {
    files: Mutex<HashMap<String, Vec<u8>>>,
    routes: Mutex<Vec<(String, Route)>>,
    hits: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
}

/// Serves files by path, with routes that can answer some paths their own way. Ranges are served.
pub struct FileServer {
    addr: SocketAddr,
    inner: Arc<Inner>,
    accept: JoinHandle<()>,
}

impl FileServer {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a local port");
        let addr = listener.local_addr().expect("local address");
        let inner = Arc::new(Inner::default());
        let shared = Arc::clone(&inner);
        let accept = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let inner = Arc::clone(&shared);
                tokio::spawn(async move {
                    let now = inner.active.fetch_add(1, Ordering::SeqCst) + 1;
                    inner.peak.fetch_max(now, Ordering::SeqCst);
                    let _ = serve(&inner, socket).await;
                    inner.active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Self { addr, inner, accept }
    }

    pub fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.inner
            .files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_owned(), body.into());
    }

    /// Answers paths under `prefix` with `route`, which gets the path and the file there, if any.
    pub fn route(&self, prefix: &str, route: impl Fn(&str, Option<Vec<u8>>) -> Reply + Send + Sync + 'static) {
        self.inner
            .routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((prefix.to_owned(), Arc::new(route)));
    }

    pub fn hits(&self) -> usize {
        self.inner.hits.load(Ordering::SeqCst)
    }

    pub fn reset_hits(&self) {
        self.inner.hits.store(0, Ordering::SeqCst);
    }

    pub fn peak_concurrent(&self) -> usize {
        self.inner.peak.load(Ordering::SeqCst)
    }

    pub fn reset_peak(&self) {
        self.inner.peak.store(0, Ordering::SeqCst);
    }
}

impl Drop for FileServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("m3u8") => "application/vnd.apple.mpegurl",
        Some("mpd") => "application/dash+xml",
        Some("txt" | "vtt" | "srt") => "text/plain",
        Some("ts") => "video/mp2t",
        Some("png" | "jpg") => "image/png",
        _ => "video/mp4",
    }
}

async fn serve(inner: &Inner, socket: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let path = line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .to_owned();
    let mut range = None;
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("range")
        {
            range = parse_range(value.trim());
        }
    }
    inner.hits.fetch_add(1, Ordering::SeqCst);
    let file = inner
        .files
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&path)
        .cloned();
    let route = inner
        .routes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(prefix, _)| path.starts_with(prefix.as_str()))
        .map(|(_, r)| Arc::clone(r));
    let reply = match (route, file) {
        (Some(route), file) => route(&path, file),
        (None, Some(body)) => Reply {
            content_type: content_type(&path),
            ..Reply::ok(body)
        },
        (None, None) => Reply::status(404),
    };
    if !reply.delay.is_zero() {
        tokio::time::sleep(reply.delay).await;
    }
    let mut out = reader.into_inner();
    let mut status = reply.status;
    let mut body: &[u8] = &reply.body;
    let mut head = String::new();
    if status == 200
        && !reply.whole
        && let Some((from, to)) = range
    {
        let size = body.len() as u64;
        let last = to.unwrap_or(size.saturating_sub(1)).min(size.saturating_sub(1));
        if from < size {
            status = 206;
            let _ = write!(head, "Content-Range: bytes {from}-{last}/{size}\r\n");
            body = &body[usize::try_from(from).unwrap_or(0)..=usize::try_from(last).unwrap_or(0)];
        }
    }
    let reason = match status {
        200 => "OK",
        206 => "Partial Content",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Status",
    };
    let mut text = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: {}\r\n", reply.content_type);
    text.push_str(&head);
    if let Some(encoding) = reply.encoding {
        let _ = write!(text, "Content-Encoding: {encoding}\r\n");
    }
    let _ = write!(text, "Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    out.write_all(text.as_bytes()).await?;
    if let Some(sent) = reply.stall_after {
        out.write_all(&body[..sent.min(body.len())]).await?;
        return stall(&mut out).await;
    }
    out.write_all(body).await?;
    out.flush().await
}
