//! Torrent values as Kotlin sees them; enums cross as their stored names.

use saganak_domain::torrent::{PieceOrder, SeedStop, TorrentMeta, TorrentSpec};

/// A torrent download's fixed facts, carried on its `FfiDownload`.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct FfiTorrentSummary {
    pub hash: Option<String>,
    pub name: String,
    pub private: bool,
    pub pieces: u32,
    pub piece_length: u32,
    pub files: u32,
    pub root_name: Option<String>,
    pub layout: String,
    pub magnet: Option<String>,
    /// Why it waits, as in `WaitReason`: `Network`, `DiskAlmostFull`…
    pub wait: Option<String>,
    /// It would be shared if the network rule allowed that here.
    pub share_waits: bool,
    pub comment: Option<String>,
    /// It took over files that were there already.
    pub use_existing: bool,
    /// Its pieces are fetched from the start on.
    pub in_order: bool,
}

impl From<&TorrentSpec> for FfiTorrentSummary {
    fn from(t: &TorrentSpec) -> Self {
        Self {
            hash: t.hash.as_ref().map(saganak_domain::torrent::InfoHash::key),
            name: t.name.clone(),
            private: t.private,
            pieces: t.pieces,
            piece_length: t.piece_length,
            files: t.files,
            root_name: t.root_name.clone(),
            layout: t.layout.as_str().to_owned(),
            magnet: t
                .hash
                .as_ref()
                .map(|h| saganak_domain::torrent::magnet::bare(h, Some(&t.name))),
            wait: t.wait.map(|w| format!("{w:?}")),
            share_waits: t.seed_stop == Some(SeedStop::Metered),
            comment: t.comment.clone(),
            use_existing: t.use_existing,
            in_order: t.order != PieceOrder::Default,
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentFile {
    pub path: String,
    pub size: u64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentMeta {
    pub hash: String,
    pub name: String,
    pub total: u64,
    pub piece_length: u32,
    pub pieces: u32,
    pub private: bool,
    /// The real files in torrent order; alignment fillers are left out, `index` keeps the torrent's numbering.
    pub files: Vec<FfiTorrentFile>,
    pub indices: Vec<u32>,
    pub comment: Option<String>,
    pub created_by: Option<String>,
    /// 0 when unknown.
    pub creation_date: i64,
}

impl From<&TorrentMeta> for FfiTorrentMeta {
    fn from(m: &TorrentMeta) -> Self {
        let (indices, files) = m
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.padding)
            .map(|(i, f)| {
                (
                    u32::try_from(i).unwrap_or(u32::MAX),
                    FfiTorrentFile {
                        path: f.path.as_str().to_owned(),
                        size: f.size,
                    },
                )
            })
            .unzip();
        Self {
            hash: m.hash.key(),
            name: m.name.clone(),
            total: m.total,
            piece_length: m.piece_length,
            pieces: m.pieces,
            private: m.private,
            files,
            indices,
            comment: m.comment.clone(),
            created_by: m.created_by.clone(),
            creation_date: m.creation_date.unwrap_or(0),
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentPreview {
    pub meta: FfiTorrentMeta,
    pub magnet: String,
    /// The download already holding this torrent; 0 when none.
    pub existing_id: i64,
    pub existing_deleted: bool,
    pub long_paths: bool,
    /// One per file in `meta`: whether the settings leave its name out.
    pub excluded: Vec<bool>,
    /// The torrent file itself, handed back to `add_torrent`.
    pub bytes: Vec<u8>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiLookup {
    pub elapsed_ms: u64,
    pub trackers: u32,
    pub dht_nodes: u32,
    pub peers_seen: u32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiRename {
    pub index: u32,
    pub path: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiAddTorrent {
    /// The torrent file; when absent, `magnet` is added and its files are chosen later.
    pub file: Option<Vec<u8>>,
    pub magnet: Option<String>,
    /// One `FilePriority` name per torrent file; empty selects every file.
    pub priorities: Vec<String>,
    pub renamed: Vec<FfiRename>,
    pub root_name: Option<String>,
    pub layout: String,
    pub storage_kind: String,
    pub dir_ref: Option<String>,
    /// The folder it stays in until it is finished.
    pub incomplete_dir: Option<String>,
    pub queue: Option<String>,
    pub start: bool,
    pub use_existing: bool,
    pub create_folder: bool,
    /// 0 when not scheduled.
    pub scheduled_at: i64,
    pub origin: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentLive {
    pub id: i64,
    pub down: u64,
    pub up: u64,
    pub uploaded: u64,
    pub ratio_percent: u32,
    pub peers: u32,
    pub seeds: u32,
    /// 64 buckets, each 0 to 255 full; empty before the file list is known.
    pub buckets: Vec<u8>,
    pub stalled: bool,
    pub waiting: Option<String>,
    /// Checking progress in thousandths; -1 when not checking.
    pub checking: i32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiEngineStatus {
    pub running: bool,
    /// 0 while not listening.
    pub port: u32,
    pub port_mapped: bool,
    pub incoming_seen: bool,
    pub dht_nodes: u32,
    pub start_error: Option<String>,
}

/// Why adding a torrent failed: `kind` names the case, the other fields carry its details.
#[derive(uniffi::Error, thiserror::Error, Debug)]
pub enum FfiTorrentAddError {
    #[error("{detail}")]
    Failed {
        kind: String,
        detail: String,
        /// The download involved, for `DUPLICATE` and `DUPLICATE_DELETED`; 0 otherwise.
        id: i64,
        /// Files found for `EXISTING_FILES`; bytes needed for `NO_SPACE`.
        count: u64,
        /// Free bytes for `NO_SPACE`.
        free: u64,
    },
}

#[cfg(feature = "torrent")]
mod engine {
    use saganak_service::torrent::{Existing, TorrentAddError, TorrentLive, TorrentPreview};
    use saganak_torrent::lookup::LookupProgress;
    use saganak_torrent::status::EngineStatus;

    use super::{FfiEngineStatus, FfiLookup, FfiTorrentAddError, FfiTorrentLive, FfiTorrentPreview};

    impl From<TorrentAddError> for FfiTorrentAddError {
        fn from(e: TorrentAddError) -> Self {
            let detail = e.to_string();
            let (kind, id, count, free) = match &e {
                TorrentAddError::Disabled => ("DISABLED", 0, 0, 0),
                TorrentAddError::TooLarge => ("TOO_LARGE", 0, 0, 0),
                TorrentAddError::Damaged(_) => ("DAMAGED", 0, 0, 0),
                TorrentAddError::V2Only => ("V2_ONLY", 0, 0, 0),
                TorrentAddError::UnsafeName(_) => ("UNSAFE_NAME", 0, 0, 0),
                TorrentAddError::Duplicate(Existing::Listed(id)) => ("DUPLICATE", id.0, 0, 0),
                TorrentAddError::Duplicate(Existing::Deleted(id)) => ("DUPLICATE_DELETED", id.0, 0, 0),
                TorrentAddError::DestinationClaimed(_) => ("DESTINATION_CLAIMED", 0, 0, 0),
                TorrentAddError::FolderMissing(_) => ("FOLDER_MISSING", 0, 0, 0),
                TorrentAddError::NotWritable(_) => ("NOT_WRITABLE", 0, 0, 0),
                TorrentAddError::NoSpace { needed, free } => ("NO_SPACE", 0, *needed, *free),
                TorrentAddError::ExistingFiles { total, .. } => {
                    ("EXISTING_FILES", 0, u64::try_from(*total).unwrap_or(u64::MAX), 0)
                }
                TorrentAddError::Fetch(_) => ("FETCH", 0, 0, 0),
                TorrentAddError::Lookup(_) => ("LOOKUP", 0, 0, 0),
            };
            Self::Failed {
                kind: kind.to_owned(),
                detail,
                id,
                count,
                free,
            }
        }
    }

    impl From<&LookupProgress> for FfiLookup {
        fn from(p: &LookupProgress) -> Self {
            Self {
                elapsed_ms: p.elapsed_ms,
                trackers: p.trackers,
                dht_nodes: p.dht_nodes,
                peers_seen: p.peers_seen,
            }
        }
    }

    impl FfiTorrentLive {
        pub fn new(id: i64, l: &TorrentLive) -> Self {
            Self {
                id,
                down: l.down,
                up: l.up,
                uploaded: l.uploaded,
                ratio_percent: l.ratio_percent,
                peers: l.peers,
                seeds: l.seeds,
                buckets: l.buckets.as_deref().map_or_default(<[u8]>::to_vec),
                stalled: l.stalled,
                waiting: l.waiting.map(|w| format!("{w:?}")),
                checking: l.checking.map_or(-1, i32::from),
            }
        }
    }

    impl From<&EngineStatus> for FfiEngineStatus {
        fn from(s: &EngineStatus) -> Self {
            Self {
                running: s.running,
                port: s.listen.map_or(0, |a| u32::from(a.port())),
                port_mapped: s.port_mapped == Some(true),
                incoming_seen: s.incoming_seen,
                dht_nodes: u32::try_from(s.dht_nodes).unwrap_or(u32::MAX),
                start_error: s.start_error.as_ref().map(|e| format!("{e:?}")),
            }
        }
    }

    pub fn preview(p: &TorrentPreview, bytes: Vec<u8>) -> FfiTorrentPreview {
        FfiTorrentPreview {
            meta: (&*p.meta).into(),
            magnet: p.magnet.clone(),
            existing_id: match p.existing {
                Some(Existing::Listed(id) | Existing::Deleted(id)) => id.0,
                None => 0,
            },
            existing_deleted: matches!(p.existing, Some(Existing::Deleted(_))),
            long_paths: p
                .warnings
                .iter()
                .any(|w| matches!(w, saganak_domain::torrent::names::NameWarning::LongPath { .. })),
            excluded: p
                .priorities
                .iter()
                .zip(&p.meta.files)
                .filter(|(_, f)| !f.padding)
                .map(|(p, _)| *p == saganak_domain::torrent::FilePriority::Skip)
                .collect(),
            bytes,
        }
    }
}

#[cfg(feature = "torrent")]
pub use engine::preview;
