//! Finding, checking and installing the helper programs videos need (yt-dlp, Node.js).

pub mod asset;
pub mod channel;
pub mod install;
pub mod locate;
pub mod process;
pub mod program;
pub mod unpack;
pub mod verify;

pub use asset::Helper;
pub use channel::Channel;
pub use locate::{Found, Source};
pub use program::{Program, Runner};

/// yt-dlp's release signing key, from its repository's `public.key`.
pub const YTDLP_KEY: &str = include_str!("../keys/yt-dlp.asc");

/// The active Node.js releasers' keys, from the `nodejs/release-keys` repository.
pub const NODE_KEYS: &[&str] = &[
    include_str!("../keys/node/108F52B48DB57BB0CC439B2997B01419BD92F80A.asc"),
    include_str!("../keys/node/5BE8A3F6C8A5C01D106C0AD820B1A390B168D356.asc"),
    include_str!("../keys/node/655F3B5C1FB3FA8D1A0CA6BDE4A7D232B936D2FD.asc"),
    include_str!("../keys/node/890C08DB8579162FEE0DF9DB8BEAB4DFCF555EF4.asc"),
    include_str!("../keys/node/A363A499291CBBC940DD62E41F10027AF002F8B0.asc"),
    include_str!("../keys/node/C82FA3AE1CBEDC6BE46B9360C43CEC45C17AB93C.asc"),
    include_str!("../keys/node/DD792F5973C6DE52C432CBDAC77ABFA00DDBF2B7.asc"),
    include_str!("../keys/node/F97B429D4DB00B9643F6A4C645D265CD0412B8B5.asc"),
];
