//! Merging tracks with ffmpeg, and moving an MP4's index to the front.

mod faststart;
mod ffmpeg;
mod language;

pub use faststart::{Faststart, rewrite, rewrite_with_limit};
pub use ffmpeg::{Input, MuxError, Progress, ProgressParser, arguments, find, mux};
pub use language::iso639_2;
