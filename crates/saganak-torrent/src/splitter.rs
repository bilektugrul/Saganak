//! A local SOCKS5 proxy between librqbit and the user's one. librqbit sends everything through a single proxy, but
//! its tracker requests have to reach the relay on this computer, where the user's proxy can't connect. It also
//! speaks SOCKS4 and HTTP to the user's proxy, which librqbit doesn't, and holds connections to one network device,
//! where librqbit would hold those to the relay too.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use base64::Engine as _;
use saganak_net::hold::hold_tcp;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio_socks::TargetAddr;
use tokio_socks::tcp::{Socks4Stream, Socks5Stream};

const USER: &str = "saganak";
const CONNECT_TIME: Duration = Duration::from_secs(30);
const BUFFER: usize = 64 * 1024;
/// An HTTP proxy's answer may not be longer.
const HEAD_LIMIT: usize = 16 * 1024;

const VERSION: u8 = 5;
const WITH_PASSWORD: u8 = 2;
const CONNECT: u8 = 1;
const FAILED: u8 = 5;
const UNSUPPORTED: u8 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpstreamKind {
    Http,
    Socks4,
    Socks5,
}

/// The user's proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub kind: UpstreamKind,
    pub host: String,
    pub port: u16,
    pub login: Option<(String, String)>,
}

/// How connections leave this computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Way {
    pub proxy: Option<Upstream>,
    /// The network device they are held to.
    pub device: Option<String>,
}

#[derive(Default)]
struct Rules {
    way: Option<Way>,
    /// Keeps other programs on this computer from using the user's proxy through this one.
    password: String,
    relay: Option<SocketAddr>,
}

pub struct Splitter {
    addr: SocketAddr,
    rules: Arc<RwLock<Rules>>,
    accept: tokio::task::AbortHandle,
}

impl Drop for Splitter {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl Splitter {
    /// Has to be called on a runtime.
    ///
    /// # Errors
    /// No local port could be opened.
    pub fn start() -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let addr = listener.local_addr()?;
        let rules = Arc::new(RwLock::new(Rules::default()));
        let shared = Arc::clone(&rules);
        let accept = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((socket, _)) => {
                        let rules = Arc::clone(&shared);
                        tokio::spawn(async move {
                            let _ = serve(socket, &rules).await;
                        });
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        })
        .abort_handle();
        Ok(Self { addr, rules, accept })
    }

    /// The address librqbit is given; it changes with the way, so the engine starts anew.
    pub fn through(&self, way: &Way) -> String {
        let mut rules = self.rules.write().unwrap_or_else(PoisonError::into_inner);
        if rules.way.as_ref() != Some(way) {
            let mut secret = [0; 16];
            let _ = getrandom::fill(&mut secret);
            rules.password = crate::bitv::hex_bytes(&secret);
            rules.way = Some(way.clone());
        }
        format!("socks5h://{USER}:{}@{}", rules.password, self.addr)
    }

    /// The same address for a program that looks names up itself, so that it can check what they lead to.
    pub fn plainly(&self) -> String {
        let rules = self.rules.read().unwrap_or_else(PoisonError::into_inner);
        format!("socks5://{USER}:{}@{}", rules.password, self.addr)
    }

    pub fn reach_directly(&self, relay: SocketAddr) {
        self.rules.write().unwrap_or_else(PoisonError::into_inner).relay = Some(relay);
    }
}

async fn read_text(client: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let len = client.read_u8().await?;
    let mut text = vec![0; usize::from(len)];
    client.read_exact(&mut text).await?;
    Ok(text)
}

async fn sign_in(client: &mut TcpStream, password: &str) -> std::io::Result<bool> {
    let _version = client.read_u8().await?;
    let methods = read_text(client).await?;
    if !methods.contains(&WITH_PASSWORD) {
        client.write_all(&[VERSION, 0xff]).await?;
        return Ok(false);
    }
    client.write_all(&[VERSION, WITH_PASSWORD]).await?;
    let _version = client.read_u8().await?;
    let user = read_text(client).await?;
    let given = read_text(client).await?;
    let ok = !password.is_empty() && user == USER.as_bytes() && given == password.as_bytes();
    client.write_all(&[1, u8::from(!ok)]).await?;
    Ok(ok)
}

/// `None` for anything but a connection to an address.
async fn read_target(client: &mut TcpStream) -> std::io::Result<Option<TargetAddr<'static>>> {
    let mut request = [0; 4];
    client.read_exact(&mut request).await?;
    let host = match request[3] {
        1 => Ok(Ipv4Addr::from(client.read_u32().await?).into()),
        4 => Ok(std::net::Ipv6Addr::from(client.read_u128().await?).into()),
        3 => Err(String::from_utf8_lossy(&read_text(client).await?).into_owned()),
        _ => return Ok(None),
    };
    let port = client.read_u16().await?;
    if request[1] != CONNECT {
        return Ok(None);
    }
    Ok(Some(match host {
        Ok(ip) => TargetAddr::Ip(SocketAddr::new(ip, port)),
        Err(name) => TargetAddr::Domain(name.into(), port),
    }))
}

async fn answer(client: &mut TcpStream, code: u8) -> std::io::Result<()> {
    client.write_all(&[VERSION, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

async fn dial(host: &str, port: u16, device: Option<&str>) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    for addr in tokio::net::lookup_host((host, port)).await? {
        let socket = if addr.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        if let Some(device) = device
            && let Err(e) = hold_tcp(&socket, device, addr.is_ipv6())
        {
            last = e;
            continue;
        }
        match socket.connect(addr).await {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e,
        }
    }
    Err(last)
}

async fn connect(target: TargetAddr<'static>, way: &Way, relay: Option<SocketAddr>) -> Option<TcpStream> {
    if let (TargetAddr::Ip(addr), Some(relay)) = (&target, relay)
        && *addr == relay
    {
        return TcpStream::connect(relay).await.ok();
    }
    let device = way.device.as_deref();
    let Some(upstream) = &way.proxy else {
        return match &target {
            TargetAddr::Ip(addr) => dial(&addr.ip().to_string(), addr.port(), device).await.ok(),
            TargetAddr::Domain(name, port) => dial(name, *port, device).await.ok(),
        };
    };
    let proxy = dial(&upstream.host, upstream.port, device).await.ok()?;
    let login = upstream.login.as_ref();
    match upstream.kind {
        UpstreamKind::Socks5 => {
            let stream = match login {
                Some((user, password)) => {
                    Socks5Stream::connect_with_password_and_socket(proxy, target, user, password).await
                }
                None => Socks5Stream::connect_with_socket(proxy, target).await,
            };
            stream.ok().map(Socks5Stream::into_inner)
        }
        UpstreamKind::Socks4 => {
            let stream = match login {
                Some((user, _)) => Socks4Stream::connect_with_userid_and_socket(proxy, target, user).await,
                None => Socks4Stream::connect_with_socket(proxy, target).await,
            };
            stream.ok().map(Socks4Stream::into_inner)
        }
        UpstreamKind::Http => connect_http(proxy, &target, login).await.ok().flatten(),
    }
}

async fn connect_http(
    mut proxy: TcpStream,
    target: &TargetAddr<'_>,
    login: Option<&(String, String)>,
) -> std::io::Result<Option<TcpStream>> {
    let host = match target {
        TargetAddr::Ip(addr) => addr.to_string(),
        TargetAddr::Domain(name, port) => format!("{name}:{port}"),
    };
    let login = login.map_or_else(String::new, |(user, password)| {
        let both = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
        format!("Proxy-Authorization: Basic {both}\r\n")
    });
    let request = format!("CONNECT {host} HTTP/1.1\r\nHost: {host}\r\n{login}\r\n");
    proxy.write_all(request.as_bytes()).await?;
    let mut head = Vec::with_capacity(256);
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= HEAD_LIMIT {
            return Ok(None);
        }
        head.push(proxy.read_u8().await?);
    }
    let status = head.split(|b| *b == b' ').nth(1).unwrap_or_default();
    Ok((head.starts_with(b"HTTP/1.") && status.starts_with(b"2")).then_some(proxy))
}

async fn serve(mut client: TcpStream, rules: &RwLock<Rules>) -> std::io::Result<()> {
    let (way, password, relay) = {
        let rules = rules.read().unwrap_or_else(PoisonError::into_inner);
        let Some(way) = rules.way.clone() else {
            return Ok(());
        };
        (way, rules.password.clone(), rules.relay)
    };
    let opening = async {
        if !sign_in(&mut client, &password).await? {
            return Ok(None);
        }
        let Some(target) = read_target(&mut client).await? else {
            answer(&mut client, UNSUPPORTED).await?;
            return Ok(None);
        };
        connect_or_refuse(&mut client, target, &way, relay).await
    };
    let Some(mut server) = tokio::time::timeout(CONNECT_TIME, opening)
        .await
        .unwrap_or(Ok::<_, std::io::Error>(None))?
    else {
        return Ok(());
    };
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);
    tokio::io::copy_bidirectional_with_sizes(&mut client, &mut server, BUFFER, BUFFER).await?;
    Ok(())
}

async fn connect_or_refuse(
    client: &mut TcpStream,
    target: TargetAddr<'static>,
    way: &Way,
    relay: Option<SocketAddr>,
) -> std::io::Result<Option<TcpStream>> {
    let server = connect(target, way, relay).await;
    answer(client, if server.is_some() { 0 } else { FAILED }).await?;
    Ok(server)
}

#[cfg(test)]
mod tests {
    use saganak_testkit::swarm::{TestProxy, http_connect, socks4, socks5};

    use super::*;

    /// A server that sends back what it gets.
    async fn echo() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (mut from, mut to) = socket.split();
                    let _ = tokio::io::copy(&mut from, &mut to).await;
                });
            }
        });
        addr
    }

    async fn talk(url: &str, target: SocketAddr) -> Option<[u8; 4]> {
        let url = url::Url::parse(url).unwrap();
        let proxy = (url.host_str().unwrap(), url.port().unwrap());
        let mut stream = Socks5Stream::connect_with_password(proxy, target, url.username(), url.password().unwrap())
            .await
            .ok()?;
        stream.write_all(b"ping").await.ok()?;
        let mut back = [0; 4];
        stream.read_exact(&mut back).await.ok()?;
        Some(back)
    }

    fn through(proxy: &TestProxy, kind: UpstreamKind) -> Way {
        Way {
            proxy: Some(Upstream {
                kind,
                host: proxy.addr.ip().to_string(),
                port: proxy.addr.port(),
                login: None,
            }),
            device: None,
        }
    }

    #[tokio::test]
    async fn a_device_that_is_not_there_carries_nothing() {
        let (peer, relay) = (echo().await, echo().await);
        let splitter = Splitter::start().unwrap();
        splitter.reach_directly(relay);
        let held = |name: &str| Way {
            proxy: None,
            device: Some(name.into()),
        };
        let url = splitter.through(&held("no-such-device"));
        assert_eq!(talk(&url, peer).await, None);
        assert_eq!(talk(&url, relay).await, Some(*b"ping"), "the relay is always in reach");
        let loopback = saganak_net::iface::device_for_address(Ipv4Addr::LOCALHOST.into()).unwrap();
        assert_eq!(talk(&splitter.through(&held(&loopback)), peer).await, Some(*b"ping"));
        assert!(splitter.plainly().starts_with("socks5://"));
    }

    #[tokio::test]
    async fn every_kind_of_proxy_carries_connections() {
        let peer = echo().await;
        for (proxy, kind) in [
            (http_connect().await, UpstreamKind::Http),
            (socks4().await, UpstreamKind::Socks4),
        ] {
            let splitter = Splitter::start().unwrap();
            let plain = through(&proxy, kind);
            assert_eq!(talk(&splitter.through(&plain), peer).await, Some(*b"ping"), "{kind:?}");
            let mut signed = plain;
            if let Some(upstream) = &mut signed.proxy {
                upstream.login = Some(("me".into(), "secret".into()));
            }
            assert_eq!(talk(&splitter.through(&signed), peer).await, Some(*b"ping"), "{kind:?}");
            assert_eq!(proxy.seen(), [peer.to_string(), peer.to_string()]);
            let nobody = SocketAddr::from((Ipv4Addr::LOCALHOST, 1));
            assert_eq!(talk(&splitter.through(&signed), nobody).await, None, "{kind:?}");
        }
    }

    #[tokio::test]
    async fn only_the_relay_is_reached_directly() {
        let proxy = socks5().await;
        let (peer, relay) = (echo().await, echo().await);
        let splitter = Splitter::start().unwrap();
        let upstream = through(&proxy, UpstreamKind::Socks5);
        let url = splitter.through(&upstream);
        splitter.reach_directly(relay);
        assert_eq!(talk(&url, peer).await, Some(*b"ping"));
        assert_eq!(talk(&url, relay).await, Some(*b"ping"));
        assert_eq!(proxy.seen(), [peer.to_string()]);
        assert_eq!(splitter.through(&upstream), url, "the same proxy keeps its address");

        let mut gone = upstream;
        if let Some(upstream) = &mut gone.proxy {
            upstream.port = 1;
        }
        let other = splitter.through(&gone);
        assert_ne!(other, url);
        assert_eq!(talk(&url, peer).await, None, "the old password no longer works");
        assert_eq!(
            talk(&other, peer).await,
            None,
            "nothing goes around a proxy that is gone"
        );
    }
}
