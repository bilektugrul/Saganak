//! HLS and DASH streams: playlists, track choice, and downloading segments.

mod crypto;
pub mod dash;
mod downloader;
pub mod hls;
mod live;
mod loader;
mod model;
mod pool;
mod subtitles;

pub use downloader::{
    Diagnosis, GateFor, SegmentStatus, StreamDownloader, StreamHooks, StreamOptions, StreamSegmentInfo,
    StreamSourceInfo,
};
pub use live::{LiveEnd, LiveProgress, LiveRecorder};
pub use loader::{fetch_text, load_dash, load_media, load_stream};
pub use model::{
    ByteRange, Init, Key, Media, Segment, Stream, StreamChoice, StreamProgress, Subtitle, Track, VideoOption,
};
pub use pool::{ConnectionPool, PoolSlot, Slot};
pub use subtitles::{fetch_subtitle, join_webvtt};
