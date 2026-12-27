//! System proxy settings: the `HTTP_PROXY` and `HTTPS_PROXY` variables are read by the HTTP client itself.

use std::net::IpAddr;

pub fn lookup(_pac: Option<&str>) -> Option<saganak_net::ProxyLookup> {
    None
}

/// A connected adapter and an address of it.
#[derive(Clone, Debug)]
pub struct Adapter {
    pub name: String,
    pub address: IpAddr,
}

/// Binding all downloads to one adapter's address is offered on Windows only.
pub fn adapters() -> Vec<Adapter> {
    Vec::new()
}

/// The adapters torrents can be held to.
pub fn adapter_names() -> Vec<String> {
    saganak_net::iface::devices()
}
