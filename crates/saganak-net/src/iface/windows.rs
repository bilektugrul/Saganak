#![allow(unsafe_code)]

use std::ffi::CStr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, IpDadStateDeprecated, IpDadStatePreferred, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
};

use super::Device;

const TRIES: usize = 4;

fn address(at: *const SOCKADDR) -> Option<IpAddr> {
    match unsafe { at.as_ref() }?.sa_family {
        AF_INET => {
            let v4 = unsafe { at.cast::<SOCKADDR_IN>().read_unaligned() };
            let bytes = unsafe { v4.sin_addr.S_un.S_addr }.to_ne_bytes();
            Some(Ipv4Addr::from(bytes).into())
        }
        AF_INET6 => {
            let v6 = unsafe { at.cast::<SOCKADDR_IN6>().read_unaligned() };
            Some(Ipv6Addr::from(unsafe { v6.sin6_addr.u.Byte }).into())
        }
        _ => None,
    }
}

fn wide(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    let mut len = 0;
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) })
}

fn read(adapter: &IP_ADAPTER_ADDRESSES_LH) -> Device {
    let mut addresses = Vec::new();
    let mut next = adapter.FirstUnicastAddress;
    while let Some(unicast) = unsafe { next.as_ref() } {
        if [IpDadStatePreferred, IpDadStateDeprecated].contains(&unicast.DadState) {
            addresses.extend(address(unicast.Address.lpSockaddr));
        }
        next = unicast.Next;
    }
    let id = if adapter.AdapterName.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(adapter.AdapterName.cast()) }
            .to_string_lossy()
            .to_ascii_uppercase()
    };
    let index = unsafe { adapter.Anonymous1.Anonymous.IfIndex };
    Device {
        id,
        name: wide(adapter.FriendlyName),
        index: if index == 0 { adapter.Ipv6IfIndex } else { index },
        up: adapter.OperStatus == IfOperStatusUp,
        loopback: adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK,
        addresses,
    }
}

pub(super) fn all() -> Vec<Device> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024_u32;
    for _ in 0..TRIES {
        // Whole numbers of eight bytes, as the structures in it need.
        let mut buffer = vec![0_u64; (size as usize).div_ceil(8)];
        let status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC),
                flags,
                std::ptr::null(),
                buffer.as_mut_ptr().cast(),
                &raw mut size,
            )
        };
        match status {
            ERROR_SUCCESS => {
                let mut out = Vec::new();
                let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
                while let Some(adapter) = unsafe { next.as_ref() } {
                    out.push(read(adapter));
                    next = adapter.Next;
                }
                return out;
            }
            ERROR_BUFFER_OVERFLOW => {}
            _ => break,
        }
    }
    Vec::new()
}
