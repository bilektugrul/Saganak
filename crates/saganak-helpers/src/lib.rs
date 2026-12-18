//! Finding, checking and installing the helper programs videos need (yt-dlp, Node.js).

pub mod asset;
pub mod install;
pub mod locate;
pub mod process;
pub mod verify;

pub use asset::Helper;
pub use locate::{Found, Source};

/// yt-dlp's release signing key, from its repository's `public.key`.
pub const YTDLP_KEY: &str = include_str!("../keys/yt-dlp.asc");
