//! The paired devices' side of the local network server: TLS on the same port, told apart by its first byte. Only
//! `/device/…` is answered in it, and who calls is known from the key it proved to hold.

use std::collections::BTreeMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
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
}

pub(crate) async fn serve(socket: TcpStream, ip: IpAddr, devices: &dyn Devices, large: &Semaphore) {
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
    let (status, body) = match take_body(&mut input, &headers, devices.admits(method, path, &from), large).await {
        Ok(body) => timeout(ANSWER, devices.answer(path, &from, ip, body))
            .await
            .unwrap_or_else(|_| failure(500, "timeout")),
        Err((status, error)) => failure(status, error),
    };
    let head = format!(
        "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = timeout(STEP, async {
        input.write_all(head.as_bytes()).await?;
        input.write_all(&body).await?;
        input.shutdown().await
    })
    .await;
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
