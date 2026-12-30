//! Download requests from the browser extension, the local network and other devices, waiting for the person's answer.

use std::net::IpAddr;

use crate::download::DownloadId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(pub i64);

text_enum! {
    pub enum RequestState {
        Waiting = "WAITING",
        Accepted = "ACCEPTED",
        Rejected = "REJECTED",
        Expired = "EXPIRED",
    }
}

text_enum! {
    pub enum SenderKind {
        /// The browser extension on this computer.
        Extension = "EXTENSION",
        /// Anyone on the local network with the pairing code.
        Lan = "LAN",
        /// A paired device.
        Device = "DEVICE",
    }
}

text_enum! {
    pub enum RequestKind {
        Links = "LINKS",
        Stream = "STREAM",
        Page = "PAGE",
        Torrent = "TORRENT",
        /// Files a paired device gives over the local network.
        Files = "FILES",
    }
}

text_enum! {
    /// What became of a request sent to a paired device.
    pub enum SentState {
        Queued = "QUEUED",
        /// It waits there for the person's answer.
        Delivered = "DELIVERED",
        Accepted = "ACCEPTED",
        Rejected = "REJECTED",
        Expired = "EXPIRED",
        Failed = "FAILED",
        /// The offered files arrived.
        Done = "DONE",
        /// The person took the offered files back.
        Stopped = "STOPPED",
    }
}

text_enum! {
    /// How far a file offered to a device is.
    pub enum FileState {
        Waiting = "WAITING",
        Running = "RUNNING",
        Paused = "PAUSED",
        /// It couldn't be saved there and may be tried again.
        Failed = "FAILED",
        Done = "DONE",
        Cancelled = "CANCELLED",
        /// It can no longer be read, or is no longer offered.
        Lost = "LOST",
    }
}

impl FileState {
    pub const fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Cancelled | Self::Lost)
    }
}

/// A file offered to a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentFile {
    pub no: u32,
    pub name: String,
    pub size: u64,
    /// Changes with the file, quotes included.
    pub tag: String,
    /// Where it is on this device; never told to anyone.
    pub place: String,
    pub state: FileState,
    pub done: u64,
    pub error: Option<String>,
}

/// What the files of an offer add up to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SentOffer {
    pub files: u32,
    pub size: u64,
    pub done: u64,
    /// Paused at the receiver, with no file under way.
    pub paused: bool,
    /// A file couldn't be saved at the receiver, and none is under way.
    pub failed: bool,
    /// Paused on this device.
    pub on_hold: bool,
}

/// A file a device offered, and the download it became here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedFile {
    pub device_id: String,
    pub uid: String,
    pub no: u32,
    pub download: DownloadId,
    pub state: FileState,
    pub error: Option<String>,
}

/// A request sent to a paired device. Times are epoch milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentRequest {
    pub id: i64,
    /// Its number, the same each time it is sent.
    pub uid: String,
    pub device_id: String,
    pub device_name: String,
    pub created_at: i64,
    pub title: String,
    pub items: u32,
    pub state: SentState,
    pub tries: u32,
    pub next_try: Option<i64>,
    /// Why it failed: `unpaired`, `version`, `timeout` or what the device answered. An offer of files also has `old`,
    /// `changed`, `gone`, `reselect` and `cancelled`, and `blocked` while its device can't reach this one.
    pub error: Option<String>,
    /// The files, when files were offered rather than links.
    pub offer: Option<SentOffer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    pub kind: SenderKind,
    /// What tells senders apart: `ext:firefox`, `lan:192.168.1.5`, `dev:<id>`.
    pub key: String,
    pub name: String,
}

/// A request without what it carries. Times are epoch milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingRequest {
    pub id: RequestId,
    pub sender: Sender,
    /// The sender's own number for it.
    pub uid: Option<String>,
    pub received_at: i64,
    pub answered_at: Option<i64>,
    pub state: RequestState,
    pub kind: RequestKind,
    pub title: String,
    /// Up to three server names.
    pub hosts: String,
    pub items: u32,
    /// It came with sign-in details.
    pub cookies: bool,
    /// Accepting it takes a choice, such as a torrent's files or a video's quality.
    pub choose: bool,
}

impl IncomingRequest {
    /// Whether it leads to this computer or its network.
    pub fn local(&self) -> bool {
        self.hosts.split(", ").any(local_host)
    }
}

/// Whether a server name, as an address writes it, is this computer or on its network. A public name that resolves to
/// a local address isn't noticed.
pub fn local_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    match host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
        Ok(ip) => local_ip(ip),
        Err(_) => {
            !host.contains('.')
                || [".local", ".localhost", ".lan", ".home", ".internal", ".home.arpa"]
                    .iter()
                    .any(|s| host.ends_with(s))
        }
    }
}

/// Whether an address is this computer or on its network.
pub fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(
            || ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local() || ip.is_unicast_link_local(),
            |v4| local_ip(IpAddr::V4(v4)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::local_host;

    #[test]
    fn tells_local_servers_from_public_ones() {
        for host in [
            "localhost",
            "nas",
            "printer.local",
            "router.lan.",
            "127.0.0.1",
            "192.168.1.1",
            "10.0.0.5",
            "169.254.1.1",
            "100.64.0.1",
            "[::1]",
            "[fe80::1]",
            "[fd00::1]",
            "[::ffff:192.168.1.1]",
        ] {
            assert!(local_host(host), "{host}");
        }
        for host in [
            "",
            "example.com",
            "local.example.com",
            "8.8.8.8",
            "100.128.0.1",
            "[2606:4700::1111]",
        ] {
            assert!(!local_host(host), "{host}");
        }
    }
}
