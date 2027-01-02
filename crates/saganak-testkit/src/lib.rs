//! A minimal HTTP/1.1 server for tests: ranges, and faults to inject.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

mod files;
mod ftp;
pub mod import;
pub mod swarm;

pub use files::{FileServer, Reply};
pub use ftp::FtpServer;

/// What goes wrong in one file reply.
#[derive(Clone, Copy, Debug)]
pub enum Fault {
    /// Sends nothing more after this many body bytes, but keeps the connection open.
    StallAfter(usize),
    /// Waits this long after each 16 KB once this many body bytes are out.
    SlowAfter(usize, Duration),
}

/// How the server behaves; change it while it runs with [`TestServer::set`].
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug)]
pub struct Config {
    pub support_range: bool,
    pub etag: Option<String>,
    pub content_disposition: Option<String>,
    pub content_type: String,
    /// Cuts the connection after this many body bytes, in the first `cut_responses` replies.
    pub cut_after_bytes: Option<usize>,
    pub cut_responses: usize,
    /// A wait after each 16 KB; a change also applies to replies already on their way.
    pub chunk_delay: Duration,
    /// A wait after each 16 KB of a ranged reply, like servers that slow download managers down.
    pub ranged_chunk_delay: Duration,
    /// Answer every request with this status, and `limit_retry_after_secs` when given.
    pub status: Option<u16>,
    pub send_length: bool,
    /// Serves ranges but ignores `bytes=0-` and sends `Accept-Ranges: none`.
    pub misreport_ranges: bool,
    /// Requests beyond this many at once are refused with `limit_status`.
    pub max_concurrent: Option<usize>,
    pub limit_status: u16,
    pub limit_retry_after_secs: Option<u64>,
    /// Refused requests are redirected to this path, which answers `limit_status`.
    pub limit_redirect: Option<String>,
    /// Requests without this cookie get a Cloudflare check page.
    pub clearance_cookie: Option<String>,
    /// Requests with a browser identity are closed without a reply.
    pub drop_browser_agents: bool,
    /// Requests with a referrer get 403.
    pub refuse_referer: bool,
    /// Requests without a referrer get 404, like players that only serve their own pages.
    pub need_referer: bool,
    /// Requests without a browser's client hints get 403, like sites that turn away clients other than browsers.
    pub need_browser: bool,
    /// Only bounded ranges up to this size are served; anything else gets a page.
    pub bounded_only: Option<u64>,
    /// Every request is redirected to this address.
    pub redirect: Option<String>,
    /// Requests whose path contains this are refused with `limit_status`.
    pub refuse_path: Option<String>,
    /// Ranged replies hold at most this many bytes.
    pub max_reply: Option<u64>,
    /// A wait before a new connection's request is read, as over a long way.
    pub accept_delay: Duration,
    /// Faults by reply: the n-th file reply since [`TestServer::restart_replies`], counted from 0.
    pub faults: Vec<(usize, Fault)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            support_range: true,
            etag: Some("\"v1\"".into()),
            content_disposition: None,
            content_type: "application/octet-stream".into(),
            cut_after_bytes: None,
            cut_responses: 0,
            chunk_delay: Duration::ZERO,
            ranged_chunk_delay: Duration::ZERO,
            status: None,
            send_length: true,
            misreport_ranges: false,
            max_concurrent: None,
            limit_status: 429,
            limit_retry_after_secs: None,
            limit_redirect: None,
            clearance_cookie: None,
            drop_browser_agents: false,
            refuse_referer: false,
            need_referer: false,
            need_browser: false,
            bounded_only: None,
            redirect: None,
            refuse_path: None,
            max_reply: None,
            accept_delay: Duration::ZERO,
            faults: Vec::new(),
        }
    }
}

/// One request the server saw; header names are lower-case.
#[derive(Clone, Debug)]
pub struct Request {
    pub line: String,
    pub headers: HashMap<String, String>,
}

#[derive(Default)]
struct Counters {
    range_requests: AtomicUsize,
    cuts: AtomicUsize,
    active: AtomicUsize,
    refused: AtomicUsize,
    peak: AtomicUsize,
    replies: AtomicUsize,
}

struct Inner {
    data: Arc<Vec<u8>>,
    config: Mutex<Config>,
    requests: Mutex<Vec<Request>>,
    counters: Counters,
}

pub struct TestServer {
    addr: SocketAddr,
    inner: Arc<Inner>,
    accept: JoinHandle<()>,
}

impl TestServer {
    pub async fn start(data: Vec<u8>, config: Config) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a local port");
        let addr = listener.local_addr().expect("local address");
        let inner = Arc::new(Inner {
            data: Arc::new(data),
            config: Mutex::new(config),
            requests: Mutex::default(),
            counters: Counters::default(),
        });
        let shared = Arc::clone(&inner);
        let accept = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let inner = Arc::clone(&shared);
                tokio::spawn(async move {
                    let now = inner.counters.active.fetch_add(1, Ordering::SeqCst) + 1;
                    let max = inner.config().max_concurrent;
                    let refuse = max.is_some_and(|m| m < now);
                    if !refuse {
                        inner.counters.peak.fetch_max(now, Ordering::SeqCst);
                    }
                    let _ = handle(&inner, socket, refuse).await;
                    inner.counters.active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Self { addr, inner, accept }
    }

    pub fn url(&self) -> String {
        format!("http://{}/files/test%20file.bin", self.addr)
    }

    pub fn set(&self, change: impl FnOnce(&mut Config)) {
        change(&mut self.inner.config.lock().unwrap_or_else(PoisonError::into_inner));
    }

    pub fn requests(&self) -> Vec<Request> {
        self.inner
            .requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn range_requests(&self) -> usize {
        self.inner.counters.range_requests.load(Ordering::SeqCst)
    }

    pub fn refused(&self) -> usize {
        self.inner.counters.refused.load(Ordering::SeqCst)
    }

    pub fn peak_concurrent(&self) -> usize {
        self.inner.counters.peak.load(Ordering::SeqCst)
    }

    /// Counts file replies from 0 again, for [`Config::faults`].
    pub fn restart_replies(&self) {
        self.inner.counters.replies.store(0, Ordering::SeqCst);
    }

    pub fn active(&self) -> usize {
        self.inner.counters.active.load(Ordering::SeqCst)
    }

    /// Waits until no reply is being served, so an earlier connection doesn't hold one of the server's slots.
    pub async fn wait_idle(&self) {
        while self.active() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl Inner {
    fn config(&self) -> Config {
        self.config.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Counts a file reply and tells what goes wrong in it.
    fn next_fault(&self) -> Option<Fault> {
        let reply = self.counters.replies.fetch_add(1, Ordering::SeqCst);
        let config = self.config.lock().unwrap_or_else(PoisonError::into_inner);
        config.faults.iter().find(|(n, _)| *n == reply).map(|(_, f)| *f)
    }
}

/// Keeps the connection open without sending until the client lets go.
pub(crate) async fn stall(out: &mut TcpStream) -> std::io::Result<()> {
    out.flush().await?;
    let mut end = [0u8; 1];
    let _ = out.read(&mut end).await;
    Ok(())
}

#[allow(clippy::too_many_lines)]
async fn handle(inner: &Inner, socket: TcpStream, refuse: bool) -> std::io::Result<()> {
    let wait = inner.config().accept_delay;
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let request_line = line.trim_end().to_owned();
    let mut headers = HashMap::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    inner
        .requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Request {
            line: request_line.clone(),
            headers: headers.clone(),
        });
    let mut out = reader.into_inner();
    let config = inner.config();
    let path = request_line.split(' ').nth(1).unwrap_or_default();

    if let Some(target) = &config.redirect {
        return reply(&mut out, "302 Found", &[&format!("Location: {target}")], b"").await;
    }
    let retry = config.limit_retry_after_secs.map(|s| format!("Retry-After: {s}"));
    let extra: Vec<&str> = retry.iter().map(String::as_str).collect();
    let refuse = refuse || config.refuse_path.as_ref().is_some_and(|p| path.contains(p.as_str()));
    if config.drop_browser_agents && headers.get("user-agent").is_some_and(|a| a.starts_with("Mozilla/")) {
        return Ok(());
    }
    if config.refuse_referer && headers.contains_key("referer") {
        return reply(&mut out, "403 Forbidden", &[], b"").await;
    }
    if config.need_browser && !headers.contains_key("sec-ch-ua") {
        return reply(&mut out, "403 Forbidden", &["Content-Type: text/html"], b"").await;
    }
    if config.need_referer && !headers.contains_key("referer") {
        return reply(&mut out, "404 Not Found", &["Content-Type: text/html"], b"").await;
    }
    if let Some(page) = &config.limit_redirect {
        if path == page {
            let status = format!("{} Locked", config.limit_status);
            return reply(&mut out, &status, &["Content-Type: text/html"], b"<html>Locked</html>").await;
        }
        if refuse {
            inner.counters.refused.fetch_add(1, Ordering::SeqCst);
            return reply(&mut out, "307 Temporary Redirect", &[&format!("Location: {page}")], b"").await;
        }
    }
    if refuse {
        inner.counters.refused.fetch_add(1, Ordering::SeqCst);
        return reply(&mut out, &format!("{} Too Many", config.limit_status), &extra, b"").await;
    }
    if let Some(need) = &config.clearance_cookie {
        let has = headers
            .get("cookie")
            .is_some_and(|c| c.split(';').any(|p| p.trim() == need));
        if !has {
            let page =
                b"<html><title>Just a moment...</title><script src=\"/cdn-cgi/challenge-platform/x\"></script></html>";
            let extra = [
                "Server: cloudflare",
                "cf-mitigated: challenge",
                "Content-Type: text/html",
            ];
            return reply(&mut out, "403 Forbidden", &extra, page).await;
        }
    }
    if let Some(status) = config.status {
        return reply(&mut out, &format!("{status} Err"), &extra, b"").await;
    }
    let data = &inner.data;
    let range = headers.get("range").cloned();
    if let Some(limit) = config.bounded_only {
        let bounded = range
            .as_deref()
            .and_then(parse_range)
            .and_then(|(a, b)| b.map(|b| b - a + 1));
        if bounded.is_none_or(|len| len > limit) {
            let extra = ["Content-Type: text/html; charset=utf-8"];
            return reply(
                &mut out,
                "200 OK",
                &extra,
                b"<html><title>Quota exceeded</title></html>",
            )
            .await;
        }
    }
    let size = data.len() as u64;
    let (mut from, mut to, mut partial) = (0, size.saturating_sub(1), false);
    let ignored = config.misreport_ranges && range.as_deref().map(str::trim) == Some("bytes=0-");
    let if_range_ok = headers.get("if-range").is_none_or(|v| Some(v) == config.etag.as_ref());
    if let Some((a, b)) = range.as_deref().and_then(parse_range)
        && config.support_range
        && !ignored
        && if_range_ok
    {
        inner.counters.range_requests.fetch_add(1, Ordering::SeqCst);
        if a >= size {
            let cr = format!("Content-Range: bytes */{size}");
            return reply(&mut out, "416 Range Not Satisfiable", &[&cr], b"").await;
        }
        from = a;
        to = b.map_or(size - 1, |b| b.min(size - 1));
        to = config.max_reply.map_or(to, |max| to.min(from + max - 1));
        partial = true;
    }
    let mut head = String::from(if partial {
        "HTTP/1.1 206 Partial Content\r\n"
    } else {
        "HTTP/1.1 200 OK\r\n"
    });
    let _ = write!(head, "Content-Type: {}\r\n", config.content_type);
    if config.send_length {
        let _ = write!(head, "Content-Length: {}\r\n", to - from + 1);
    }
    if partial {
        let _ = write!(head, "Content-Range: bytes {from}-{to}/{size}\r\n");
    }
    if config.misreport_ranges {
        head.push_str("Accept-Ranges: none\r\n");
    } else if config.support_range {
        head.push_str("Accept-Ranges: bytes\r\n");
    }
    if let Some(etag) = &config.etag {
        let _ = write!(head, "ETag: {etag}\r\n");
    }
    if let Some(cd) = &config.content_disposition {
        let _ = write!(head, "Content-Disposition: {cd}\r\n");
    }
    head.push_str("Connection: close\r\n\r\n");
    let fault = inner.next_fault();
    out.write_all(head.as_bytes()).await?;
    let cut = config
        .cut_after_bytes
        .filter(|_| inner.counters.cuts.fetch_add(1, Ordering::SeqCst) < config.cut_responses);
    let (mut pos, mut sent) = (usize::try_from(from).unwrap_or(0), 0usize);
    let end = usize::try_from(to).unwrap_or(0);
    while pos <= end && !data.is_empty() {
        let mut n = (16 * 1024).min(end - pos + 1);
        if let Some(Fault::StallAfter(most)) = fault {
            n = n.min(most.saturating_sub(sent));
            if n == 0 {
                return stall(&mut out).await;
            }
        }
        let len = cut.map_or(n, |c| n.min(c.saturating_sub(sent)));
        if len == 0 {
            out.flush().await?;
            return Ok(());
        }
        out.write_all(&data[pos..pos + len]).await?;
        pos += len;
        sent += len;
        let delay = if let Some(Fault::SlowAfter(from, delay)) = fault
            && sent >= from
        {
            delay
        } else {
            let now = inner.config.lock().unwrap_or_else(PoisonError::into_inner);
            if partial && !now.ranged_chunk_delay.is_zero() {
                now.ranged_chunk_delay
            } else {
                now.chunk_delay
            }
        };
        if !delay.is_zero() {
            out.flush().await?;
            tokio::time::sleep(delay).await;
        }
    }
    out.flush().await
}

/// `bytes=a-` or `bytes=a-b`.
pub(crate) fn parse_range(value: &str) -> Option<(u64, Option<u64>)> {
    let (a, b) = value.trim().strip_prefix("bytes=")?.split_once('-')?;
    let b = if b.trim().is_empty() {
        None
    } else {
        Some(b.trim().parse().ok()?)
    };
    Some((a.trim().parse().ok()?, b))
}

async fn reply(out: &mut TcpStream, status: &str, extra: &[&str], body: &[u8]) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {status}\r\n");
    for line in extra {
        head.push_str(line);
        head.push_str("\r\n");
    }
    let _ = write!(head, "Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    out.write_all(head.as_bytes()).await?;
    out.write_all(body).await?;
    out.flush().await
}

/// The same random-looking bytes on every run.
pub fn sample_data(len: usize) -> Vec<u8> {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}
