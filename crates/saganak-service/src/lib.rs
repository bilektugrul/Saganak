//! The download service: queue, retries, network rules, scheduling, streams, the log and statistics. Interfaces
//! (desktop, Android) drive it and listen to its events.

#[cfg(feature = "torrent")]
use saganak_torrent as _;

mod backup;
mod checksum;
mod devices;
mod events;
pub mod helpers;
mod hosts;
pub mod import;
mod job;
pub mod list_picker;
mod list_read;
mod live;
mod logger;
mod network_rules;
mod output;
mod page;
mod pages;
mod ports;
mod queue_order;
mod receiver;
mod release_notes;
pub mod remote;
mod repo;
pub mod requests;
mod run;
mod service;
mod stats;
mod stream;
#[cfg(feature = "torrent")]
pub mod torrent;
mod update;
pub mod video_offer;
mod ytdlp_updates;
mod zip;

pub use backup::BackupError;
pub use checksum::compute as compute_checksum;
pub use devices::{
    Device, DeviceKind, Found, PairError, PairView, RefusedFiles, SendingStats, ShareFile, offer_ended_text,
    sendable_item, sendable_torrent,
};
pub use events::{
    ConnectionStats, LiveStats, MergeProgress, MergeStage, ServiceEvent, SourceStats, ThreadState, ThreadStats,
    TrackParts,
};
pub use helpers::{HelperError, HelperRelease};
pub use hosts::ServerRecord;
pub use list_read::{LIST_STEP, ListRead, ListUpdate};
pub use logger::{Logger, mask, mask_url};
pub use network_rules::{Hold, column_key, kind_of};
pub use page::PageLink;
pub use pages::{clear_old_cookies, page_source};
pub use ports::{
    HelperKind, NoNotifier, Notifier, PathStorage, Platform, Prepared, Router, ScriptRunner, Storage, TorrentProblem,
};
pub use queue_order::Move;
pub use release_notes::{NoteBlock, NoteKind, NoteRun, VersionNotes, read_notes};
pub use requests::{AcceptHow, AcceptQueue, Accepted, Offer, OfferedFile, RefusedRequest, RequestPayload};
pub use run::StreamTrackView;
pub use service::{DownloadService, RefreshResult, ServiceConfig, StartError};
pub use stats::StatsRecorder;
pub use update::{
    ExtensionRelease, Installed, LATEST_BUILD_PAGE, Release, UpdateAnswer, UpdateBuild, UpdateNote, UpdateSources,
    is_newer,
};
pub use ytdlp_updates::{ChannelChange, HelperStatus, HelperVersion};
