//! Merging and converting tracks with ffmpeg, and moving an MP4's index to the front.

mod convert;
mod faststart;
mod ffmpeg;
mod language;

pub use convert::{Conversion, Encoders, Source, convert};
pub use faststart::{Faststart, rewrite, rewrite_with_limit};
pub use ffmpeg::{
    Input, MuxError, Progress, ProgressParser, arguments, arguments_with_chapters, chapters_file, find, mux,
};
pub use language::iso639_2;
