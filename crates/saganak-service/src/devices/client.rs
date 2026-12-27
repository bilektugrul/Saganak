//! One request to another device over a connection of its own.

use std::net::SocketAddrV4;
use std::time::Duration;

use saganak_ipc::device_server::{read_body, read_head};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use super::tls::{Identity, peer_id, server_name};

const CONNECT: Duration = Duration::from_secs(5);
const MAX_ANSWER: usize = 1024 * 1024;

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
