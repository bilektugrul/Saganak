//! Download requests from the browser extension, the local network and other devices, waiting for the person's answer.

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
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    pub kind: SenderKind,
    /// What tells senders apart: `ext:firefox`, `lan:192.168.1.5`.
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
