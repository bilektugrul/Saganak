//! Downloads one file over many connections.

mod downloader;
mod events;
mod host;
mod meter;
mod plan;
mod sink;
mod space;
mod throttle;

pub use downloader::{DownloadSpec, DownloaderOptions, Hooks, SegmentInfo, SegmentedDownloader};
pub use events::EngineEvent;
pub use host::{GatePermit, HostLimits, RateGate, now_ms, remember_connection_limit};
pub use meter::{SlowdownDetector, SpeedMeter, eta_seconds};
pub use sink::{FileSink, MemorySink, Sink};
pub use space::{available_space, ensure_space};
pub use throttle::Throttle;
