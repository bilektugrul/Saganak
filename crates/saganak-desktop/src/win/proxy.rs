//! Picking a proxy per address the way Windows does (the user's proxy settings, automatic detection, a PAC script),
//! and listing the network adapters downloads can be bound to.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    GetAdaptersAddresses, IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_GATEWAY_ADDRESS_LH,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A,
    WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL, WINHTTP_AUTOPROXY_OPTIONS,
    WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO, WinHttpCloseHandle,
    WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};
use windows_sys::core::PWSTR;

use super::wide;

const KEEP: Duration = Duration::from_secs(300);

/// Where the proxy for an address comes from.
enum Source {
    Fixed { proxy: String, bypass: Vec<String> },
    Script { auto_detect: bool, pac: Option<String> },
}

struct Session(*mut core::ffi::c_void);

unsafe impl Send for Session {}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// A proxy lookup for the service: Windows' own settings when `pac` is `None`, otherwise that PAC script.
pub fn lookup(pac: Option<&str>) -> Option<saganak_net::ProxyLookup> {
    let source = match pac {
        Some(url) => Source::Script {
            auto_detect: false,
            pac: Some(url.to_owned()),
        },
        None => system_source()?,
    };
    let session = match &source {
        Source::Fixed { .. } => None,
        Source::Script { .. } => {
            let handle = unsafe {
                WinHttpOpen(
                    wide("Saganak").as_ptr(),
                    WINHTTP_ACCESS_TYPE_NO_PROXY,
                    null(),
                    null(),
                    0,
                )
            };
            if handle.is_null() {
                return None;
            }
            Some(Mutex::new(Session(handle)))
        }
    };
    let cache: Mutex<HashMap<String, (Instant, Option<String>)>> = Mutex::new(HashMap::new());
    Some(Arc::new(move |url: &str| {
        let key = origin(url);
        if let Some((at, found)) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
            && at.elapsed() < KEEP
        {
            return found.clone();
        }
        let found = match &source {
            Source::Fixed { proxy, bypass } => (!bypassed(host_of(url), bypass)).then(|| pick(proxy, url)).flatten(),
            Source::Script { auto_detect, pac } => session.as_ref().and_then(|s| {
                ask_script(
                    &s.lock().unwrap_or_else(PoisonError::into_inner),
                    url,
                    *auto_detect,
                    pac.as_deref(),
                )
            }),
        };
        cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, (Instant::now(), found.clone()));
        found
    }))
}

/// The user's Windows proxy settings, or `None` when they connect directly.
fn system_source() -> Option<Source> {
    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&raw mut config) } == 0 {
        return None;
    }
    let pac = take(config.lpszAutoConfigUrl);
    let proxy = take(config.lpszProxy);
    let bypass = take(config.lpszProxyBypass);
    if config.fAutoDetect != 0 || pac.is_some() {
        return Some(Source::Script {
            auto_detect: config.fAutoDetect != 0,
            pac,
        });
    }
    proxy.map(|proxy| Source::Fixed {
        proxy,
        bypass: bypass
            .unwrap_or_default()
            .split([';', ' '])
            .filter(|b| !b.is_empty())
            .map(str::to_ascii_lowercase)
            .collect(),
    })
}

fn ask_script(session: &Session, url: &str, auto_detect: bool, pac: Option<&str>) -> Option<String> {
    let pac_wide = pac.map(wide);
    let mut options = WINHTTP_AUTOPROXY_OPTIONS {
        dwFlags: if pac.is_some() { WINHTTP_AUTOPROXY_CONFIG_URL } else { 0 }
            | if auto_detect { WINHTTP_AUTOPROXY_AUTO_DETECT } else { 0 },
        dwAutoDetectFlags: if auto_detect {
            WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A
        } else {
            0
        },
        lpszAutoConfigUrl: pac_wide.as_ref().map_or(null(), Vec::as_ptr),
        lpvReserved: null_mut(),
        dwReserved: 0,
        fAutoLogonIfChallenged: 1,
    };
    let mut info = WINHTTP_PROXY_INFO::default();
    let ok = unsafe { WinHttpGetProxyForUrl(session.0, wide(url).as_ptr(), &raw mut options, &raw mut info) };
    let proxy = take(info.lpszProxy);
    drop(take(info.lpszProxyBypass));
    if ok == 0 {
        return None;
    }
    proxy.and_then(|p| pick(&p, url))
}

/// Reads and frees a string `WinHTTP` allocated.
fn take(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let mut len = 0;
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    unsafe { GlobalFree(text as HGLOBAL) };
    (!value.trim().is_empty()).then_some(value)
}

fn origin(url: &str) -> String {
    let scheme = url.split("://").next().unwrap_or("http");
    format!("{scheme}://{}", host_of(url))
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if let Some(v6) = authority.strip_prefix('[') {
        return v6.split(']').next().unwrap_or(v6);
    }
    authority.split(':').next().unwrap_or(authority)
}

/// The entry for the address's scheme in a list like `http=a:80;https=b:443`, `a:80` or `PROXY a:80; DIRECT`, as a
/// proxy URL; `None` for a direct connection.
fn pick(list: &str, url: &str) -> Option<String> {
    let scheme = url.split("://").next().unwrap_or("http");
    let entries: Vec<&str> = list.split(';').map(str::trim).filter(|e| !e.is_empty()).collect();
    let keyed = |key: &str| {
        entries.iter().find_map(|e| {
            e.split_once('=')
                .filter(|(k, _)| k.trim().eq_ignore_ascii_case(key))
                .map(|(_, p)| p.trim())
        })
    };
    let (chosen, socks) = match keyed(scheme) {
        Some(p) => (p, false),
        None => match entries.iter().find(|e| !e.contains('=')) {
            Some(p) => (*p, false),
            None => (keyed("socks")?, true),
        },
    };
    let (kind, address) = chosen.split_once(' ').map_or(("PROXY", chosen), |(k, a)| (k, a.trim()));
    if kind.eq_ignore_ascii_case("DIRECT") || chosen.eq_ignore_ascii_case("DIRECT") {
        return None;
    }
    if address.contains("://") {
        return Some(address.to_owned());
    }
    let socks = socks || kind.to_ascii_uppercase().starts_with("SOCKS");
    Some(format!("{}://{address}", if socks { "socks5" } else { "http" }))
}

/// Whether Windows' bypass list (`*.local;10.*;<local>`) sends `host` directly.
fn bypassed(host: &str, bypass: &[String]) -> bool {
    let host = host.to_ascii_lowercase();
    bypass.iter().any(|rule| {
        if rule == "<local>" {
            return !host.contains('.');
        }
        wildcard(rule, &host)
    })
}

fn wildcard(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, tail)) => {
            text.starts_with(head) && {
                let rest = &text[head.len()..];
                (0..=rest.len()).any(|i| rest.is_char_boundary(i) && wildcard(tail, &rest[i..]))
            }
        }
    }
}

/// A connected adapter and an address of it.
#[derive(Clone, Debug)]
pub struct Adapter {
    pub name: String,
    pub address: IpAddr,
}

/// The names of the connected adapters.
pub fn adapter_names() -> Vec<String> {
    let mut names: Vec<String> = adapters().into_iter().map(|a| a.name).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// A connected adapter that leads to a router.
pub struct WithRouter {
    /// The adapter's GUID, in braces.
    pub id: String,
    pub router: Ipv4Addr,
    pub metric: u32,
}

/// Connected adapters that have an IPv4 router.
pub fn adapters_with_router() -> Vec<WithRouter> {
    let mut out = Vec::new();
    each_adapter(GAA_FLAG_INCLUDE_GATEWAYS, |a| {
        if let Some(router) = first_v4_router(a.FirstGatewayAddress)
            && !a.AdapterName.is_null()
        {
            let id = unsafe { std::ffi::CStr::from_ptr(a.AdapterName.cast()) };
            out.push(WithRouter {
                id: id.to_string_lossy().into_owned(),
                router,
                metric: a.Ipv4Metric,
            });
        }
    });
    out
}

/// The first IPv4 router of an adapter; Windows lists its IPv6 routers among them, often first.
fn first_v4_router(mut gateway: *const IP_ADAPTER_GATEWAY_ADDRESS_LH) -> Option<Ipv4Addr> {
    while let Some(g) = unsafe { gateway.as_ref() } {
        if let Some(IpAddr::V4(router)) = socket_ip(g.Address.lpSockaddr.cast()) {
            return Some(router);
        }
        gateway = g.Next;
    }
    None
}

/// Connected adapters with their addresses, IPv4 first.
pub fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    each_adapter(0, |a| {
        let name = read_wide(a.FriendlyName);
        let mut unicast = a.FirstUnicastAddress;
        while !unicast.is_null() {
            let u = unsafe { &*unicast };
            if let Some(address) = socket_ip(u.Address.lpSockaddr.cast())
                && !matches!(address, IpAddr::V6(v6) if v6.segments()[0] & 0xffc0 == 0xfe80)
            {
                out.push(Adapter {
                    name: name.clone(),
                    address,
                });
            }
            unicast = u.Next;
        }
    });
    out.sort_by_key(|a| (a.address.is_ipv6(), a.name.clone()));
    out
}

/// Looks at every connected adapter but the loopback one.
fn each_adapter(extra: u32, mut look: impl FnMut(&IP_ADAPTER_ADDRESSES_LH)) {
    let flags = extra | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024_u32;
    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..3 {
        buf = vec![0; (size as usize).div_ceil(8)];
        let status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC),
                flags,
                null(),
                buf.as_mut_ptr().cast(),
                &raw mut size,
            )
        };
        if status == 0 {
            break;
        }
        if status != 111 {
            return;
        }
    }
    let mut adapter = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !adapter.is_null() {
        let a = unsafe { &*adapter };
        if a.OperStatus == IfOperStatusUp && a.IfType != IF_TYPE_SOFTWARE_LOOPBACK {
            look(a);
        }
        adapter = a.Next;
    }
}

#[allow(clippy::cast_ptr_alignment)]
fn socket_ip(addr: *const u16) -> Option<IpAddr> {
    if addr.is_null() {
        return None;
    }
    match unsafe { addr.read_unaligned() } {
        AF_INET => {
            let v4 = unsafe { addr.cast::<SOCKADDR_IN>().read_unaligned() };
            Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(unsafe {
                v4.sin_addr.S_un.S_addr
            }))))
        }
        AF_INET6 => {
            let v6 = unsafe { addr.cast::<SOCKADDR_IN6>().read_unaligned() };
            Some(IpAddr::V6(Ipv6Addr::from(unsafe { v6.sin6_addr.u.Byte })))
        }
        _ => None,
    }
}

fn read_wide(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    let mut len = 0;
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_windows_proxy_lists() {
        assert_eq!(
            pick("10.0.0.1:8080", "https://a.test/x").as_deref(),
            Some("http://10.0.0.1:8080")
        );
        assert_eq!(
            pick("http=p1:80;https=p2:443", "https://a.test/").as_deref(),
            Some("http://p2:443")
        );
        assert_eq!(
            pick("socks=s:1080", "https://a.test/").as_deref(),
            Some("socks5://s:1080")
        );
        assert_eq!(
            pick("PROXY p:3128; DIRECT", "https://a.test/").as_deref(),
            Some("http://p:3128")
        );
        assert_eq!(
            pick("SOCKS5 s:9050", "https://a.test/").as_deref(),
            Some("socks5://s:9050")
        );
        assert_eq!(pick("DIRECT", "https://a.test/"), None);
        assert_eq!(host_of("https://user:pw@Example.com:8443/a?b"), "Example.com");
        assert_eq!(host_of("http://[::1]:80/"), "::1");
    }

    #[test]
    fn finds_the_ipv4_router_behind_an_ipv6_one() {
        let mut v4: SOCKADDR_IN = unsafe { std::mem::zeroed() };
        v4.sin_family = AF_INET;
        v4.sin_addr.S_un.S_addr = u32::from(Ipv4Addr::new(192, 168, 0, 1)).to_be();
        let mut v6: SOCKADDR_IN6 = unsafe { std::mem::zeroed() };
        v6.sin6_family = AF_INET6;
        let mut second: IP_ADAPTER_GATEWAY_ADDRESS_LH = unsafe { std::mem::zeroed() };
        second.Address.lpSockaddr = (&raw mut v4).cast();
        let mut first: IP_ADAPTER_GATEWAY_ADDRESS_LH = unsafe { std::mem::zeroed() };
        first.Address.lpSockaddr = (&raw mut v6).cast();
        assert_eq!(first_v4_router(&raw const first), None);
        first.Next = &raw mut second;
        assert_eq!(first_v4_router(&raw const first), Some(Ipv4Addr::new(192, 168, 0, 1)));
        assert_eq!(first_v4_router(null()), None);
    }

    #[test]
    fn follows_the_bypass_list() {
        let rules: Vec<String> = ["*.corp.test", "10.*", "<local>"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert!(bypassed("files.corp.test", &rules));
        assert!(bypassed("10.1.2.3", &rules));
        assert!(bypassed("intranet", &rules));
        assert!(!bypassed("example.com", &rules));
    }

    #[test]
    fn lists_adapters_without_failing() {
        let all = adapters();
        assert!(all.iter().all(|a| !a.address.is_loopback()));
    }
}
