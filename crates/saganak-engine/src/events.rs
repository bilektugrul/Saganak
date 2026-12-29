use std::time::Duration;

/// Things worth a log line while a file downloads. `segment` is a part's first byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    ConnectionOpened {
        segment: u64,
        code: u16,
    },
    SegmentSplit {
        segment: u64,
        new_segment: u64,
        new_end: u64,
    },
    ConnectionRefused {
        segment: u64,
        message: String,
        open: usize,
        retry_in: Duration,
    },
    /// A server lets this many connections download at once.
    ServerLimit {
        host: String,
        limit: usize,
    },
    /// A server whose limit was learned long ago served more connections than that; `lifted` when it served all that
    /// were asked for.
    LimitRaised {
        host: String,
        limit: usize,
        lifted: bool,
    },
    /// The server slows ranged requests down: one plain request got `plain_rate` bytes/s, each ranged one `ranged_rate`.
    RangeThrottled {
        plain_rate: u64,
        ranged_rate: u64,
    },
    /// The server sent a page instead of a slice, so slices shrank to this many bytes.
    ChunkShrunk(u64),
    SegmentRetry {
        segment: u64,
        message: String,
        attempt: u32,
        max_attempts: u32,
    },
    /// A part had slowed down to `rate` bytes/s, so its rest comes over a new connection.
    SlowPartMoved {
        rate: u64,
    },
    RestartingFromZero,
    /// The server limits requests: now one every `interval` over `connections` connections, waiting `retry_in`.
    RequestLimit {
        interval: Duration,
        connections: u16,
        retry_in: Duration,
        message: String,
    },
    /// A mirror limited requests for `retry_in`; `free` mirrors carry on meanwhile.
    MirrorLimited {
        host: String,
        retry_in: Duration,
        free: Vec<String>,
        message: String,
    },
    MirrorRecovered {
        host: String,
    },
    /// Stream segments that couldn't be downloaded were left out: how many, and how many seconds of video.
    SegmentsSkipped {
        count: usize,
        seconds: u64,
    },
    /// A mirror (or the link itself) kept failing or served something else, so other addresses carry on.
    SourceDropped {
        host: String,
        reason: String,
        /// It gets another chance after this long; `None` when it serves something else.
        rest: Option<Duration>,
    },
    /// The link stopped working and a fresh one for the same file took its place.
    LinkRefreshed {
        host: String,
    },
    CheckpointFailed(String),
}
