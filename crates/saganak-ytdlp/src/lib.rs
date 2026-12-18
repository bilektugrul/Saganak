//! Reading video pages with yt-dlp: what a page holds, its formats, subtitles and chapters.

mod error;
mod extractor;
mod model;

pub use error::{ExtractError, classify};
pub use extractor::{Extractor, ProbeOptions, probe_args};
pub use model::{
    Chapter, Format, FormatKind, LiveStatus, Page, Playlist, PlaylistEntry, Protocol, SubtitleFile, SubtitleTrack,
    VideoInfo, parse,
};
