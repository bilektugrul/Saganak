use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::FilePriority;

/// When a file was first written, so a file the user put there themselves is never taken as ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReceipt {
    pub index: u32,
    /// 0 where the folder doesn't tell when files were created.
    pub created_ms: i64,
}

text_enum! {
    /// How far a file is: still downloading, finished, or finished but not yet renamed from its working name.
    #[derive(Default)]
    pub enum FileDone {
        #[default]
        NotDone = "NOT_DONE",
        Done = "DONE",
        NamePending = "NAME_PENDING",
    }
}

/// Per-file state, kept apart from the torrent's own record since it grows with the file count.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TorrentFiles {
    #[serde(deserialize_with = "crate::lenient::list_or_default")]
    pub priorities: Vec<FilePriority>,
    pub renamed: BTreeMap<u32, String>,
    #[serde(deserialize_with = "crate::lenient::list_or_default")]
    pub done: Vec<FileDone>,
}

/// Sharing totals; times are sums of monotonic ticks, so clock changes and sleep don't count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeedCounters {
    pub uploaded: u64,
    pub seeding_ms: u64,
    pub idle_ms: u64,
    /// When a peer with every piece was last connected; Unix milliseconds, 0 for never.
    pub complete_at: i64,
}
