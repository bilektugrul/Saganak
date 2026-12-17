//! Downloading over FTP: one control connection per request, a passive data connection, `REST` for ranges. The reply
//! is dressed as HTTP (200 or 206 with `Content-Range`, `Content-Length`, `Last-Modified`) so the probe and the
//! downloader treat it like any other.

use std::time::Duration;

use bytes::Bytes;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, HeaderMap, HeaderValue, LAST_MODIFIED};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

use crate::error::{DownloadError, NetCause};

/// What to fetch: the file at `url`, from byte `first`, up to and including `last`.
#[derive(Clone, Debug)]
pub struct FtpRequest {
    pub url: String,
    pub first: u64,
    pub last: Option<u64>,
    /// Asked as a range, so the reply is a 206 with `Content-Range` when the size is known.
    pub ranged: bool,
    /// `user:password` given with the download; the address's own credentials come first.
    pub auth: Option<String>,
}

/// The reply as HTTP sees it.
pub struct FtpReply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub length: Option<u64>,
    pub body: ByteStream,
}

struct Control {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    timeout: Duration,
}

impl Control {
    async fn reply(&mut self) -> Result<(u16, String), DownloadError> {
        let mut text = String::new();
        let mut line = String::new();
        loop {
            line.clear();
            let read = tokio::time::timeout(self.timeout, self.reader.read_line(&mut line))
                .await
                .map_err(|_| DownloadError::network("The FTP server did not answer", NetCause::Timeout))?
                .map_err(|e| DownloadError::network(format!("FTP: {e}"), NetCause::Closed))?;
            if read == 0 {
                return Err(DownloadError::network(
                    "The FTP server closed the connection",
                    NetCause::Closed,
                ));
            }
            text.push_str(line.trim_end());
            text.push('\n');
            // The last line of a reply is the code followed by a space; `123-` lines continue it.
            let bytes = line.as_bytes();
            if bytes.len() >= 4 && bytes[..3].iter().all(u8::is_ascii_digit) && bytes[3] == b' ' {
                let code = line[..3].parse().unwrap_or(0);
                return Ok((code, text.trim_end().to_owned()));
            }
        }
    }

    async fn command(&mut self, command: &str) -> Result<(u16, String), DownloadError> {
        self.writer
            .write_all(format!("{command}\r\n").as_bytes())
            .await
            .map_err(|e| DownloadError::network(format!("FTP: {e}"), NetCause::Closed))?;
        self.reply().await
    }
}

/// A reply code that ends the request: login refused, file missing, or the server busy.
fn failure(code: u16, text: &str) -> DownloadError {
    let message = format!(
        "FTP {code}: {}",
        text.lines().last().unwrap_or(text).get(4..).unwrap_or(text)
    );
    match code {
        530 | 532 => DownloadError::Http { code: 401, message },
        550 | 553 => DownloadError::Http { code: 404, message },
        421 | 425 | 426 | 450 | 451 => DownloadError::network(message, NetCause::Closed),
        _ => DownloadError::Http { code: 502, message },
    }
}

fn expect(reply: (u16, String), ok: impl Fn(u16) -> bool) -> Result<(u16, String), DownloadError> {
    if ok(reply.0) {
        Ok(reply)
    } else {
        Err(failure(reply.0, &reply.1))
    }
}

/// `user` and `password` from the address or from `auth`; anonymous otherwise.
fn credentials(url: &url::Url, auth: Option<&str>) -> (String, String) {
    let decode = |s: &str| {
        url::form_urlencoded::parse(format!("x={s}").as_bytes())
            .next()
            .map_or_default(|(_, v)| v.into_owned())
    };
    if !url.username().is_empty() {
        return (decode(url.username()), decode(url.password().unwrap_or_default()));
    }
    if let Some((user, password)) = auth.and_then(|a| a.split_once(':')) {
        return (user.to_owned(), password.to_owned());
    }
    ("anonymous".into(), "saganak@".into())
}

/// The data port from a `227 Entering Passive Mode (h1,h2,h3,h4,p1,p2)` or `229 (|||port|)` reply.
fn passive_port(text: &str) -> Option<u16> {
    if let Some(start) = text.find("(|||") {
        let rest = &text[start + 4..];
        return rest[..rest.find('|')?].parse().ok();
    }
    let inside = &text[text.find('(')? + 1..text.rfind(')')?];
    let numbers: Vec<u16> = inside.split(',').filter_map(|n| n.trim().parse().ok()).collect();
    (numbers.len() == 6).then(|| numbers[4] * 256 + numbers[5])
}

/// `MDTM`'s `YYYYMMDDhhmmss` as an HTTP date.
fn http_date(mdtm: &str) -> Option<String> {
    let d = mdtm.split_whitespace().last()?.get(..14)?;
    let n = |r: std::ops::Range<usize>| d.get(r).and_then(|s| s.parse::<u32>().ok());
    let (year, month, day, hour, minute, second) = (n(0..4)?, n(4..6)?, n(6..8)?, n(8..10)?, n(10..12)?, n(12..14)?);
    let days = days_from_civil(i64::from(year), month, day)?;
    let secs = u64::try_from(days).ok()? * 86_400 + u64::from(hour * 3600 + minute * 60 + second);
    Some(httpdate::fmt_http_date(
        std::time::UNIX_EPOCH + Duration::from_secs(secs),
    ))
}

fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

async fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, DownloadError> {
    let stream = tokio::time::timeout(timeout, TcpStream::connect((host, port)))
        .await
        .map_err(|_| DownloadError::network(format!("Could not reach {host}:{port} in time"), NetCause::Timeout))?
        .map_err(|e| DownloadError::network(format!("Could not connect to {host}:{port}: {e}"), NetCause::Connect))?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// Logs in, asks the size and date, and opens the data connection from `first`.
pub async fn fetch(request: FtpRequest, timeout: Duration) -> Result<FtpReply, DownloadError> {
    let url = url::Url::parse(&request.url).map_err(|e| DownloadError::Http {
        code: 400,
        message: format!("Bad FTP address: {e}"),
    })?;
    let host = url
        .host_str()
        .ok_or_else(|| DownloadError::Http {
            code: 400,
            message: "The FTP address has no host".into(),
        })?
        .trim_matches(['[', ']'])
        .to_owned();
    let path = url::form_urlencoded::parse(format!("p={}", url.path()).as_bytes())
        .next()
        .map_or_default(|(_, v)| v.into_owned());
    let (reader, writer) = connect(&host, url.port().unwrap_or(21), timeout).await?.into_split();
    let mut control = Control {
        reader: BufReader::new(reader),
        writer,
        timeout,
    };
    login(&mut control, &url, request.auth.as_deref()).await?;
    let size = match control.command(&format!("SIZE {path}")).await? {
        (213, text) => text.split_whitespace().last().and_then(|s| s.parse::<u64>().ok()),
        (550, text) => return Err(failure(550, &text)),
        _ => None,
    };
    let modified = match control.command(&format!("MDTM {path}")).await? {
        (213, text) => http_date(&text),
        _ => None,
    };
    let data = open_data(&mut control, &host).await?;
    if request.first > 0 {
        expect(control.command(&format!("REST {}", request.first)).await?, |c| c == 350)?;
    }
    expect(control.command(&format!("RETR {path}")).await?, |c| {
        c == 125 || c == 150
    })?;
    let (status, headers, length) = head(&request, size, modified);
    Ok(FtpReply {
        status,
        headers,
        length,
        body: body(data, control, length),
    })
}

async fn login(control: &mut Control, url: &url::Url, auth: Option<&str>) -> Result<(), DownloadError> {
    expect(control.reply().await?, |c| c == 220)?;
    let (user, password) = credentials(url, auth);
    let (code, text) = control.command(&format!("USER {user}")).await?;
    if code == 331 || code == 332 {
        expect(control.command(&format!("PASS {password}")).await?, |c| {
            c == 230 || c == 202
        })?;
    } else {
        expect((code, text), |c| c == 230)?;
    }
    expect(control.command("TYPE I").await?, |c| c == 200)?;
    Ok(())
}

/// A passive data connection: `EPSV`, or `PASV` on servers without it.
async fn open_data(control: &mut Control, host: &str) -> Result<TcpStream, DownloadError> {
    let port = match control.command("EPSV").await? {
        (229, text) => passive_port(&text),
        _ => None,
    };
    let port = if let Some(p) = port {
        p
    } else {
        let (_, text) = expect(control.command("PASV").await?, |c| c == 227)?;
        passive_port(&text).ok_or_else(|| failure(502, &text))?
    };
    connect(host, port, control.timeout).await
}

/// The reply's status, headers and body length, as an HTTP server would send them.
fn head(request: &FtpRequest, size: Option<u64>, modified: Option<String>) -> (StatusCode, HeaderMap, Option<u64>) {
    let first = request.first;
    let mut headers = HeaderMap::new();
    if let Some(date) = modified.and_then(|d| HeaderValue::from_str(&d).ok()) {
        headers.insert(LAST_MODIFIED, date);
    }
    let last = match (request.last, size) {
        (Some(l), Some(s)) => Some(l.min(s.saturating_sub(1))),
        (Some(l), None) => Some(l),
        (None, Some(s)) => Some(s.saturating_sub(1)),
        (None, None) => None,
    };
    let length = last.map(|l| (l + 1).saturating_sub(first));
    let status = if request.ranged && size.is_some() {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    if status == StatusCode::PARTIAL_CONTENT
        && let (Some(l), Some(s)) = (last, size)
        && let Ok(v) = HeaderValue::from_str(&format!("bytes {first}-{l}/{s}"))
    {
        headers.insert(CONTENT_RANGE, v);
    }
    if let Some(len) = length
        && let Ok(v) = HeaderValue::from_str(&len.to_string())
    {
        headers.insert(CONTENT_LENGTH, v);
    }
    (status, headers, length)
}

type ByteStream = std::pin::Pin<Box<dyn futures_util::Stream<Item = Result<Bytes, DownloadError>> + Send>>;

/// The data connection read to `length` bytes; the control connection stays open until then.
fn body(data: TcpStream, control: Control, length: Option<u64>) -> ByteStream {
    let state = (data, control, length, vec![0u8; 64 * 1024]);
    Box::pin(futures_util::stream::unfold(Some(state), |state| async move {
        let (mut data, control, left, mut buf) = state?;
        if left == Some(0) {
            return None;
        }
        let want = left.map_or(buf.len(), |l| buf.len().min(usize::try_from(l).unwrap_or(usize::MAX)));
        let read = tokio::time::timeout(control.timeout, data.read(&mut buf[..want])).await;
        match read {
            Err(_) => Some((
                Err(DownloadError::network("The FTP transfer stalled", NetCause::Timeout)),
                None,
            )),
            Ok(Err(e)) => Some((Err(DownloadError::network(format!("FTP: {e}"), NetCause::Closed)), None)),
            Ok(Ok(0)) => match left {
                Some(l) if l > 0 => Some((
                    Err(DownloadError::network("The FTP transfer ended early", NetCause::Closed)),
                    None,
                )),
                _ => None,
            },
            Ok(Ok(n)) => {
                let chunk = Bytes::copy_from_slice(&buf[..n]);
                let left = left.map(|l| l - n as u64);
                Some((Ok(chunk), Some((data, control, left, buf))))
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::{http_date, passive_port};

    #[test]
    fn reads_passive_ports_and_dates() {
        assert_eq!(
            passive_port("227 Entering Passive Mode (127,0,0,1,195,80)."),
            Some(195 * 256 + 80)
        );
        assert_eq!(
            passive_port("229 Entering Extended Passive Mode (|||50123|)"),
            Some(50123)
        );
        assert_eq!(
            http_date("213 20261217093000").as_deref(),
            Some("Thu, 17 Dec 2026 09:30:00 GMT")
        );
    }
}
