#![allow(unsafe_code)]

use std::ffi::{CStr, c_int};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use super::Device;

struct Entries(*mut libc::ifaddrs);

impl Drop for Entries {
    fn drop(&mut self) {
        unsafe { libc::freeifaddrs(self.0) };
    }
}

fn address(at: *const libc::sockaddr) -> Option<IpAddr> {
    let family = unsafe { at.as_ref() }?.sa_family;
    match c_int::from(family) {
        libc::AF_INET => {
            let v4 = unsafe { at.cast::<libc::sockaddr_in>().read_unaligned() };
            Some(Ipv4Addr::from(v4.sin_addr.s_addr.to_ne_bytes()).into())
        }
        libc::AF_INET6 => {
            let v6 = unsafe { at.cast::<libc::sockaddr_in6>().read_unaligned() };
            let mut bytes = v6.sin6_addr.s6_addr;
            // macOS writes the device's number into its link-local addresses.
            if bytes[0] == 0xfe && bytes[1] & 0xc0 == 0x80 {
                bytes[2..4].fill(0);
            }
            Some(Ipv6Addr::from(bytes).into())
        }
        _ => None,
    }
}

pub(super) fn all() -> Vec<Device> {
    let mut first = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&raw mut first) } != 0 {
        return Vec::new();
    }
    let entries = Entries(first);
    let mut out: Vec<Device> = Vec::new();
    let mut next = entries.0;
    while let Some(entry) = unsafe { next.as_ref() } {
        next = entry.ifa_next;
        let Ok(name) = (unsafe { CStr::from_ptr(entry.ifa_name) }).to_str() else {
            continue;
        };
        let found = address(entry.ifa_addr);
        if let Some(known) = out.iter_mut().find(|d| d.name == name) {
            known.addresses.extend(found);
            continue;
        }
        let has = |flag: c_int| entry.ifa_flags & flag.cast_unsigned() != 0;
        out.push(Device {
            id: name.to_owned(),
            name: name.to_owned(),
            index: unsafe { libc::if_nametoindex(entry.ifa_name) },
            up: has(libc::IFF_UP) && has(libc::IFF_RUNNING),
            loopback: has(libc::IFF_LOOPBACK),
            addresses: found.into_iter().collect(),
        });
    }
    out
}
