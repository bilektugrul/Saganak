use std::sync::Arc;
use std::time::Instant;

use saganak_domain::download::{Download, DownloadId};
use saganak_domain::segments::SegmentState;

/// What the service announces; the interface keeps its list in step with these.
#[derive(Clone, Debug)]
pub enum ServiceEvent {
    Changed(Arc<Download>),
    Removed(Vec<DownloadId>),
    /// Files a delete left behind, usually for lack of storage access.
    DeleteFailed(Vec<String>),
    /// The Deleted list changed; read it again with `deleted()`.
    DeletedChanged,
    /// Every download finished; the platform carries out what the user asked for then.
    AllDone(saganak_domain::queues::WhenDone),
    /// Every finished torrent waiting for the user to say whether it is shared.
    ShareAsk(Vec<DownloadId>),
    /// A torrent's file the user wanted opened is finished.
    OpenFile(std::path::PathBuf),
    /// The incoming requests changed; read them again with `requests()`.
    RequestsChanged,
    /// The paired devices or a pairing under way changed; read them again with `devices()` and `pair_view()`.
    DevicesChanged,
    /// Many downloads came in from another app; read the list again.
    Imported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeStage {
    Joining,
    Subtitles,
    Muxing,
    Finalizing,
    Saving,
}

/// Progress of turning a finished stream into its file. `done` and `total` are bytes, except while muxing, when they
/// are milliseconds of media written; `factor` is how many times faster than real time ffmpeg works.
#[derive(Clone, Debug, PartialEq)]
pub struct MergeProgress {
    pub stage: MergeStage,
    pub stages: Vec<MergeStage>,
    pub done: u64,
    pub total: u64,
    pub speed: u64,
    pub eta: Option<u64>,
    pub elapsed_ms: u64,
    pub output_bytes: u64,
    pub factor: f64,
    pub audio_tracks: usize,
    pub subtitles: usize,
}

impl MergeProgress {
    /// The current stage's number from 1.
    pub fn step(&self) -> usize {
        self.stages.iter().position(|s| *s == self.stage).map_or(0, |i| i + 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadState {
    Receiving,
    Connecting,
    Refused,
    Idle,
    Done,
}

/// One connection's part, progress and speed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadStats {
    pub segment: SegmentState,
    pub speed: u64,
    pub state: ThreadState,
    pub error: Option<String>,
    pub retry_at: Option<Instant>,
    pub worker: Option<usize>,
    /// Where it comes from: an index into [`LiveStats::sources`].
    pub source: Option<usize>,
}

/// One address a file is downloaded from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceStats {
    pub url: String,
    pub host: String,
    /// Connections receiving from it now.
    pub connections: usize,
    /// What it delivered since the download last started.
    pub downloaded: u64,
    pub speed: u64,
    /// The connections its server allows, once it refused more.
    pub limit: Option<usize>,
    /// Given up, or left alone for a while after failures.
    pub unused: bool,
    /// Taken out by the user.
    pub removed: bool,
    pub error: Option<String>,
}

/// One connection of a stream download, in its fixed place: the segment it fetches while busy and how far that got.
#[derive(Clone, Debug, PartialEq)]
pub struct ConnectionStats {
    /// Receiving, connecting (no data for a while) or idle (waiting for a segment).
    pub state: ThreadState,
    /// The track it works for, from 0, and the segment from 0 of `segments`.
    pub track: usize,
    pub segment: usize,
    pub segments: usize,
    pub received: u64,
    pub expected: Option<u64>,
    pub speed: u64,
    /// Segments it has downloaded so far.
    pub parts: u32,
}

/// How far a stream's track got, in segments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrackParts {
    pub done: usize,
    pub segments: usize,
}

/// A running download's figures, refreshed twice a second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveStats {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed: u64,
    pub eta: Option<u64>,
    pub connections: usize,
    pub segments: Vec<SegmentState>,
    /// Recent speeds, oldest first.
    pub history: Vec<u64>,
    pub threads: Vec<ThreadStats>,
    /// The connections the server allows when it refuses more; 0 otherwise.
    pub server_limit: usize,
    pub range_throttled: bool,
    pub merge: Option<MergeProgress>,
    /// For a live recording: the media time recorded so far.
    pub recording_ms: Option<u64>,
    /// Time spent downloading over every session.
    pub active_ms: u64,
    /// A stream's connections, one per place in its pool.
    pub stream_connections: Vec<ConnectionStats>,
    pub track_parts: Vec<TrackParts>,
    /// The addresses the file comes from, the link first.
    pub sources: Vec<SourceStats>,
}
