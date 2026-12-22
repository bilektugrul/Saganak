//! Downloads one file over many connections.

mod downloader;
mod events;
mod host;
mod meter;
mod plan;
mod sink;
mod sources;
mod space;
mod throttle;

pub use downloader::{DownloadSpec, DownloaderOptions, Hooks, SegmentInfo, SegmentedDownloader, SourceInfo};
pub use events::EngineEvent;
pub use host::{GatePermit, HostLimits, RateGate, now_ms, remember_connection_limit};
pub use meter::{SlowdownDetector, SpeedMeter, eta_seconds};
pub use sink::{FileSink, MemorySink, Sink, mark_sparse, read_exact_at, write_all_at};
pub use sources::{
    LinkRefresher, RefreshedLink, SAMPLE_LEN, Sample, Source, check_same_file, fetch_sample, options_for, sample_places,
};
pub use space::{available_space, ensure_space};
pub use throttle::Throttle;
