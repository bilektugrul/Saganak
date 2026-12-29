//! One request to another device over a connection of its own.

use std::collections::BTreeMap;
use std::net::SocketAddrV4;
use std::time::Duration;

use saganak_ipc::device_server::{read_body, read_head};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use super::tls::{Identity, peer_id, server_name};

const CONNECT: Duration = Duration::from_secs(5);
const MAX_ANSWER: usize = 1024 * 1024;
/// How long the other device may take to begin sending a file; it may have to wake a disk.
const BEGIN: Duration = Duration::from_secs(20);
/// Read from the network at once. TLS alone would ask for a few KB at a time.
const READ_AHEAD: usize = 256 * 1024;

/// What a device sends after the head of its answer.
pub(crate) type Incoming = BufReader<TlsStream<BufReader<TcpStream>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClientError {
    /// Nothing answers at the address.
    Unreachable,
    /// Something else is there, or the connection broke.
    Broken,
}

#[derive(Debug)]
pub(crate) struct Answered {
    /// Who answered, by the key it proved to hold.
    pub id: String,
    pub status: u16,
    pub body: Vec<u8>,
}

/// `expect` is the device that must answer; any other one fails the handshake. `body` `None` sends a GET.
pub(crate) async fn send(
    me: &Identity,
    address: SocketAddrV4,
    expect: Option<&str>,
    path: &str,
    body: Option<&[u8]>,
    wait: Duration,
) -> Result<Answered, ClientError> {
    let config = me.client(expect.map(str::to_owned)).ok_or(ClientError::Broken)?;
    let socket = tokio::time::timeout(CONNECT.min(wait), TcpStream::connect(address))
        .await
        .map_err(|_| ClientError::Unreachable)?
        .map_err(|_| ClientError::Unreachable)?;
    tokio::time::timeout(wait, exchange(TlsConnector::from(config), socket, address, path, body))
        .await
        .ok()
        .flatten()
        .ok_or(ClientError::Broken)
}

/// Asks a device for a part of a file and returns the status, the headers and what follows them. `head` is the request
/// without its last, empty line.
pub(crate) async fn fetch(
    me: &Identity,
    address: SocketAddrV4,
    expect: &str,
    head: &str,
) -> Result<(u16, BTreeMap<String, String>, Incoming), ClientError> {
    let config = me.client(Some(expect.to_owned())).ok_or(ClientError::Broken)?;
    let socket = tokio::time::timeout(CONNECT, TcpStream::connect(address))
        .await
        .map_err(|_| ClientError::Unreachable)?
        .map_err(|_| ClientError::Unreachable)?;
    let _ = socket.set_nodelay(true);
    let begin = async {
        let socket = BufReader::with_capacity(READ_AHEAD, socket);
        let tls = TlsConnector::from(config).connect(server_name(*address.ip()), socket);
        let mut stream = BufReader::new(tls.await.ok()?);
        stream.write_all(head.as_bytes()).await.ok()?;
        stream.write_all(b"\r\n").await.ok()?;
        stream.flush().await.ok()?;
        let (first, headers) = read_head(&mut stream).await?;
        let status = first.split(' ').nth(1)?.parse().ok()?;
        Some((status, headers, stream))
    };
    tokio::time::timeout(BEGIN, begin)
        .await
        .ok()
        .flatten()
        .ok_or(ClientError::Broken)
}

async fn exchange(
    tls: TlsConnector,
    socket: TcpStream,
    address: SocketAddrV4,
    path: &str,
    body: Option<&[u8]>,
) -> Option<Answered> {
    let mut stream = BufReader::new(tls.connect(server_name(*address.ip()), socket).await.ok()?);
    let id = peer_id(stream.get_ref().get_ref().1.peer_certificates())?;
    let method = if body.is_some() { "POST" } else { "GET" };
    let body = body.unwrap_or_default();
    let head = format!("{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n\r\n", body.len());
    stream.write_all(head.as_bytes()).await.ok()?;
    stream.write_all(body).await.ok()?;
    stream.flush().await.ok()?;
    let (first, headers) = read_head(&mut stream).await?;
    let status = first.split(' ').nth(1)?.parse().ok()?;
    let body = read_body(&mut stream, &headers, MAX_ANSWER).await.ok()?;
    Some(Answered { id, status, body })
}
