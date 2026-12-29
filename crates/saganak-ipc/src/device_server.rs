//! The paired devices' side of the local network server: TLS on the same port, told apart by its first byte. Only
//! `/device/…` is answered in it, and who calls is known from the key it proved to hold.

use std::collections::BTreeMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::CertificateDer;

const MAX_HEAD: usize = 16 * 1024;
const LARGE_BODY: usize = 4 * 1024 * 1024;
/// Large messages read at the same time.
pub(crate) const LARGE_AT_ONCE: usize = 2;
const STEP: Duration = Duration::from_secs(10);
const LARGE_STEP: Duration = Duration::from_secs(60);
/// Longer than a person gets to compare the numbers.
const ANSWER: Duration = Duration::from_secs(130);

/// What the path of an offered file starts with.
const FILE: &str = "/device/file/";
/// How much of a file is written at once, and how long the other device may take to read it.
const PIECE: usize = 64 * 1024;
const PIECE_WAIT: Duration = Duration::from_secs(60);
/// How long opening a file may take.
const OPEN: Duration = Duration::from_secs(30);

/// A part of a file, as it is read.
pub struct FilePart {
    pub first: u64,
    pub last: u64,
    pub total: u64,
    /// The file's `ETag`, quotes included.
    pub tag: String,
    /// The bytes from `first` to `last`; ends early when they can't be read.
    pub chunks: mpsc::Receiver<Bytes>,
    /// Told the size of every piece written.
    pub sent: Box<dyn Fn(u64) + Send + Sync>,
    /// Cuts the connection once true.
    pub stopped: watch::Receiver<bool>,
    /// Kept as long as the connection lasts.
    pub place: Box<dyn Send>,
}

pub type FileAnswer = Result<FilePart, (u16, &'static str)>;

/// A status and a JSON body.
pub type DeviceAnswer = (u16, Vec<u8>);

/// What answers the devices.
pub trait Devices: Send + Sync {
    fn tls(&self) -> Arc<ServerConfig>;

    /// The caller's id from its key; `None` drops the connection.
    fn who(&self, certs: Option<&[CertificateDer<'_>]>) -> Option<String>;

    /// The largest body to read from this device, or the status and error to answer without reading it.
    fn admits(&self, method: &str, path: &str, from: &str) -> Result<usize, (u16, &'static str)>;

    fn answer<'a>(
        &'a self,
        path: &'a str,
        from: &'a str,
        ip: IpAddr,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = DeviceAnswer> + Send + 'a>>;

    /// A part of the offered file that `path`, without its beginning, names; also decides whether the caller may have it.
    fn file<'a>(
        &'a self,
        path: &'a str,
        from: &'a str,
        ip: IpAddr,
        headers: &'a BTreeMap<String, String>,
    ) -> Pin<Box<dyn Future<Output = FileAnswer> + Send + 'a>>;
}

/// `place` is this connection's among those of the server; one that sends a file gives it up, as files have their own.
pub(crate) async fn serve(socket: TcpStream, ip: IpAddr, devices: &dyn Devices, large: &Semaphore, place: impl Send) {
    let _ = socket.set_nodelay(true);
    let Ok(Ok(tls)) = timeout(STEP, TlsAcceptor::from(devices.tls()).accept(socket)).await else {
        return;
    };
    let Some(from) = devices.who(tls.get_ref().1.peer_certificates()) else {
        return;
    };
    let mut input = BufReader::new(tls);
    let Ok(Some((first, headers))) = timeout(STEP, read_head(&mut input)).await else {
        return;
    };
    let mut parts = first.split(' ');
    let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    if method == "GET"
        && let Some(file) = path.strip_prefix(FILE)
    {
        let part = timeout(OPEN, devices.file(file, &from, ip, &headers)).await;
        match part.unwrap_or(Err((503, "busy"))) {
            Ok(part) => {
                drop(place);
                write_part(&mut input, part).await;
            }
            Err((status, error)) => write_answer(&mut input, failure(status, error)).await,
        }
        return;
    }
    let answer = match take_body(&mut input, &headers, devices.admits(method, path, &from), large).await {
        Ok(body) => timeout(ANSWER, devices.answer(path, &from, ip, body))
            .await
            .unwrap_or_else(|_| failure(500, "timeout")),
        Err((status, error)) => failure(status, error),
    };
    write_answer(&mut input, answer).await;
}

async fn write_answer<S: AsyncWrite + Unpin>(out: &mut S, (status, body): DeviceAnswer) {
    let head = format!(
        "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = timeout(STEP, async {
        out.write_all(head.as_bytes()).await?;
        out.write_all(&body).await?;
        out.shutdown().await
    })
    .await;
}

/// False when the other device is gone or doesn't read.
async fn put<S: AsyncWrite + Unpin>(out: &mut S, bytes: &[u8]) -> bool {
    let written = timeout(PIECE_WAIT, async {
        out.write_all(bytes).await?;
        out.flush().await
    });
    matches!(written.await, Ok(Ok(())))
}

/// Writes the part. A part that ends early is told by its length, so the connection then just ends.
async fn write_part<S: AsyncWrite + Unpin>(out: &mut S, part: FilePart) {
    let FilePart {
        first,
        last,
        total,
        tag,
        mut chunks,
        sent,
        mut stopped,
        place: _place,
    } = part;
    let mut left = last - first + 1;
    let head = format!(
        "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Length: {left}\r\n\
         Content-Range: bytes {first}-{last}/{total}\r\nETag: {tag}\r\nConnection: close\r\n\r\n"
    );
    let cut = async {
        // The other side of the switch is also dropped when everything was read, and the rest still has to go.
        if stopped.wait_for(|s| *s).await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    let pass_on = async {
        if !put(out, head.as_bytes()).await {
            return;
        }
        while left > 0 {
            let Some(chunk) = chunks.recv().await else { return };
            for piece in chunk.chunks(PIECE) {
                if !put(out, piece).await {
                    return;
                }
                sent(piece.len() as u64);
            }
            left = left.saturating_sub(chunk.len() as u64);
        }
        let _ = timeout(STEP, out.shutdown()).await;
    };
    tokio::select! {
        () = cut => {}
        () = pass_on => {}
    }
}

fn failure(status: u16, error: &str) -> DeviceAnswer {
    (status, json!({"ok": false, "error": error}).to_string().into_bytes())
}

async fn take_body<S: AsyncRead + Unpin>(
    input: &mut S,
    headers: &BTreeMap<String, String>,
    admitted: Result<usize, (u16, &'static str)>,
    large: &Semaphore,
) -> Result<Vec<u8>, (u16, &'static str)> {
    let most = admitted?;
    if most == 0 {
        return Ok(Vec::new());
    }
    let size = headers.get("content-length").and_then(|l| l.parse::<usize>().ok());
    let is_large = size.is_some_and(|n| n > LARGE_BODY);
    let _permit = if is_large {
        Some(large.try_acquire().map_err(|_| (429, "busy"))?)
    } else {
        None
    };
    let limit = if is_large { LARGE_STEP } else { STEP };
    timeout(limit, read_body(input, headers, most))
        .await
        .map_err(|_| (408, "body"))?
        .map_err(|status| (status, "body"))
}

/// The first line and lowercase headers; `None` if the connection closes early or the head is too long.
pub async fn read_head<S: AsyncRead + Unpin>(input: &mut S) -> Option<(String, BTreeMap<String, String>)> {
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut size = 0;
    loop {
        let byte = input.read_u8().await.ok()?;
        size += 1;
        if size > MAX_HEAD {
            return None;
        }
        if byte == b'\n' {
            let text = String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned();
            line.clear();
            if text.is_empty() {
                break;
            }
            lines.push(text);
        } else {
            line.push(byte);
        }
    }
    let first = lines.first()?.clone();
    let headers = lines
        .iter()
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    Some((first, headers))
}

/// A body of at most `most` bytes, or the status to answer when it is missing, too large or cut short.
pub async fn read_body<S: AsyncRead + Unpin>(
    input: &mut S,
    headers: &BTreeMap<String, String>,
    most: usize,
) -> Result<Vec<u8>, u16> {
    match headers.get("content-length").and_then(|l| l.parse::<usize>().ok()) {
        None => Err(411),
        Some(n) if n == 0 || n > most => Err(413),
        Some(n) => {
            let mut body = Vec::new();
            input.take(n as u64).read_to_end(&mut body).await.map_err(|_| 400_u16)?;
            if body.len() == n { Ok(body) } else { Err(400) }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// The bytes 2 to 5 of a file of 10.
    fn part(chunks: mpsc::Receiver<Bytes>, stopped: watch::Receiver<bool>) -> (FilePart, Arc<AtomicU64>) {
        let sent = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&sent);
        let part = FilePart {
            first: 2,
            last: 5,
            total: 10,
            tag: "\"a-1\"".into(),
            chunks,
            sent: Box::new(move |n| {
                count.fetch_add(n, Ordering::SeqCst);
            }),
            stopped,
            place: Box::new(()),
        };
        (part, sent)
    }

    async fn written(part: FilePart) -> String {
        let (mut near, mut far) = tokio::io::duplex(4096);
        timeout(STEP, write_part(&mut near, part)).await.unwrap();
        drop(near);
        let mut out = String::new();
        far.read_to_string(&mut out).await.unwrap();
        out
    }

    const HEAD: &str = "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\n\
        Content-Length: 4\r\nContent-Range: bytes 2-5/10\r\nETag: \"a-1\"\r\nConnection: close\r\n\r\n";

    #[tokio::test]
    async fn a_part_goes_out_whole_after_its_reader_is_done() {
        let (to, chunks) = mpsc::channel(2);
        let (stop, stopped) = watch::channel(false);
        let (part, sent) = part(chunks, stopped);
        to.send(Bytes::from_static(b"cd")).await.unwrap();
        to.send(Bytes::from_static(b"ef")).await.unwrap();
        drop((to, stop));
        assert_eq!(written(part).await, format!("{HEAD}cdef"));
        assert_eq!(sent.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn a_part_that_cant_be_read_to_its_end_is_cut_short() {
        let (to, chunks) = mpsc::channel(2);
        let (_stop, stopped) = watch::channel(false);
        let (part, sent) = part(chunks, stopped);
        to.send(Bytes::from_static(b"cd")).await.unwrap();
        drop(to);
        assert_eq!(written(part).await, format!("{HEAD}cd"));
        assert_eq!(sent.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_part_ends_once_it_is_stopped() {
        let (to, chunks) = mpsc::channel(2);
        let (stop, stopped) = watch::channel(false);
        let (part, sent) = part(chunks, stopped);
        to.send(Bytes::from_static(b"cd")).await.unwrap();
        let writing = tokio::spawn(written(part));
        while sent.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        stop.send_replace(true);
        assert_eq!(writing.await.unwrap(), format!("{HEAD}cd"));
        assert!(to.is_closed(), "its reader ends too");
    }
}
