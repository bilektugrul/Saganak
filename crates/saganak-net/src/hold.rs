//! Sockets that send through one network device only, whatever the system's routes say.
#![allow(unsafe_code)]

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

use tokio::net::TcpSocket;

/// Holds a socket that isn't connected yet to `device`; `v6` says which kind of address it connects to.
///
/// # Errors
/// The device is gone, has no address of that kind, or the system refuses.
pub fn hold_tcp(socket: &TcpSocket, device: &str, v6: bool) -> io::Result<()> {
    #[cfg(windows)]
    socket.bind(SocketAddr::new(windows::address(device, v6)?, 0))?;
    hold(socket, device, v6)
}

/// A UDP socket on a free port, held to `device` if there is one.
///
/// # Errors
/// As for [`hold_tcp`], or there is no such network.
pub fn open_udp(device: Option<&str>, v6: bool) -> io::Result<UdpSocket> {
    let any = if v6 {
        Ipv6Addr::UNSPECIFIED.into()
    } else {
        Ipv4Addr::UNSPECIFIED.into()
    };
    let Some(device) = device else {
        return UdpSocket::bind(SocketAddr::new(any, 0));
    };
    #[cfg(windows)]
    let any = windows::address(device, v6)?;
    let socket = UdpSocket::bind(SocketAddr::new(any, 0))?;
    hold(&socket, device, v6)?;
    Ok(socket)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn hold(socket: &impl std::os::fd::AsRawFd, device: &str, _: bool) -> io::Result<()> {
    set(socket, libc::SOL_SOCKET, libc::SO_BINDTODEVICE, device.as_bytes())
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn hold(socket: &impl std::os::fd::AsRawFd, device: &str, v6: bool) -> io::Result<()> {
    let index = crate::iface::index_when_up(device).ok_or(io::ErrorKind::NotFound)?;
    let (level, name) = if v6 {
        (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF)
    } else {
        (libc::IPPROTO_IP, libc::IP_BOUND_IF)
    };
    set(socket, level, name, &index.to_ne_bytes())
}

#[cfg(unix)]
fn set(socket: &impl std::os::fd::AsRawFd, level: libc::c_int, name: libc::c_int, value: &[u8]) -> io::Result<()> {
    let len = libc::socklen_t::try_from(value.len()).map_err(io::Error::other)?;
    match unsafe { libc::setsockopt(socket.as_raw_fd(), level, name, value.as_ptr().cast(), len) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(windows)]
use windows::hold;

#[cfg(windows)]
mod windows {
    use std::io;
    use std::net::IpAddr;
    use std::os::windows::io::AsRawSocket;

    use windows_sys::Win32::Networking::WinSock::{
        IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, setsockopt,
    };

    use crate::iface;

    /// The device's address the socket sends from, so that it is right even where a route gets around the rule.
    pub fn address(device: &str, v6: bool) -> io::Result<IpAddr> {
        iface::named(device)
            .ok_or(io::ErrorKind::NotFound)?
            .addresses
            .into_iter()
            .find(|ip| ip.is_ipv6() == v6 && !iface::is_link_local(*ip))
            .ok_or_else(|| io::ErrorKind::AddrNotAvailable.into())
    }

    pub fn hold(socket: &impl AsRawSocket, device: &str, v6: bool) -> io::Result<()> {
        let index = iface::index_when_up(device).ok_or(io::ErrorKind::NotFound)?;
        // Only the option for IPv4 takes the number in network order.
        let (level, name, value) = if v6 {
            (IPPROTO_IPV6, IPV6_UNICAST_IF, index.to_ne_bytes())
        } else {
            (IPPROTO_IP, IP_UNICAST_IF, index.to_be_bytes())
        };
        let socket = usize::try_from(socket.as_raw_socket()).map_err(io::Error::other)?;
        match unsafe { setsockopt(socket, level, name, value.as_ptr(), 4) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sockets_are_held_to_a_device() {
        let loopback = crate::iface::device_for_address(Ipv4Addr::LOCALHOST.into()).expect("a loopback device");
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        let held = open_udp(Some(&loopback), false).unwrap();
        held.send_to(b"hello", peer.local_addr().unwrap()).unwrap();
        let mut got = [0; 8];
        assert_eq!(peer.recv_from(&mut got).unwrap().0, 5);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socket = TcpSocket::new_v4().unwrap();
        hold_tcp(&socket, &loopback, false).unwrap();
        socket.connect(listener.local_addr().unwrap()).await.unwrap();
    }

    #[tokio::test]
    async fn a_device_that_is_gone_is_an_error() {
        assert!(open_udp(Some("no-such-device"), false).is_err());
        assert!(hold_tcp(&TcpSocket::new_v4().unwrap(), "no-such-device", false).is_err());
        assert!(open_udp(None, false).is_ok());
    }
}
