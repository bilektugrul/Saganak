//! Reading video pages with yt-dlp: what a page holds, its formats, subtitles and chapters.

pub mod choose;
mod error;
mod extractor;
mod model;
pub mod stream;

pub use error::{ExtractError, classify};
pub use extractor::{Extractor, ProbeOptions, probe_args};
pub use model::{
    Chapter, Format, FormatKind, Fragment, LiveStatus, Page, Playlist, PlaylistEntry, Protocol, SubtitleFile,
    SubtitleTrack, VideoInfo, parse,
};
