//! The router and the lists torrents use, for the settings screens.

use saganak_service::torrent::PortMapping;

use crate::Core;

/// A list the settings name, and how reading it last went.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentList {
    /// Address ranges or trackers.
    pub count: u64,
    /// Lines that couldn't be read.
    pub bad: u64,
    /// When the list in use was read, in epoch milliseconds.
    pub read_at: Option<i64>,
    pub error: Option<String>,
    pub reading: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTorrentNetwork {
    /// `OFF`, `TRYING`, `OPEN`, `FAILED` or `PUBLIC_NETWORK`.
    pub port_mapping: String,
    /// `None` without a block list.
    pub filter: Option<FfiTorrentList>,
    /// A picked file is part of the block list.
    pub filter_file: bool,
    /// Connections the block list refused since the engine started.
    pub blocked: u64,
    pub trackers: Option<FfiTorrentList>,
}

const fn mapping_name(mapping: PortMapping) -> &'static str {
    match mapping {
        PortMapping::Off => "OFF",
        PortMapping::Trying => "TRYING",
        PortMapping::Open => "OPEN",
        PortMapping::Failed => "FAILED",
        PortMapping::PublicNetwork => "PUBLIC_NETWORK",
    }
}

#[uniffi::export]
impl Core {
    pub fn torrent_network(&self) -> FfiTorrentNetwork {
        FfiTorrentNetwork {
            port_mapping: mapping_name(self.service.port_mapping()).to_owned(),
            filter: self.service.ip_filter_status().map(|f| FfiTorrentList {
                count: f.ranges,
                bad: f.bad_lines,
                read_at: f.read_at,
                error: f.error,
                reading: f.reading,
            }),
            filter_file: self.service.settings().torrent_ip_filter_path.is_some(),
            blocked: self.service.torrent_status().map_or(0, |s| s.blocked),
            trackers: self.service.public_trackers_status().map(|t| FfiTorrentList {
                count: t.count,
                bad: 0,
                read_at: t.read_at,
                error: t.error,
                reading: t.reading,
            }),
        }
    }

    /// Reads the block list again; blocks until it is read.
    pub fn refresh_ip_filter(&self) {
        self.rt.block_on(self.service.refresh_ip_filter());
    }

    /// Downloads the public trackers again; blocks until they are.
    pub fn refresh_public_trackers(&self) {
        self.rt.block_on(self.service.refresh_public_trackers());
    }

    /// Uses a picked block list; false when it couldn't be kept.
    pub fn import_ip_filter(&self, bytes: Vec<u8>) -> bool {
        self.rt.block_on(self.service.import_ip_filter(&bytes)).is_ok()
    }

    pub fn remove_ip_filter_file(&self) {
        let _in_runtime = self.rt.enter();
        self.service.update_settings(|s| s.torrent_ip_filter_path = None);
    }
}

/// Whether trackers can be told this IP address or host name.
#[uniffi::export]
pub fn announce_address_allowed(text: String) -> bool {
    saganak_domain::torrent::trackers::announce_address(&text).is_some()
}

/// The positions of the files a search fits.
#[uniffi::export]
pub fn match_torrent_files(paths: Vec<String>, sizes: Vec<u64>, search: String) -> Vec<u32> {
    let query = saganak_domain::torrent::filter::Query::parse(&search);
    (0u32..)
        .zip(paths.iter().zip(sizes))
        .filter(|(_, (path, size))| {
            query.matches(&saganak_domain::torrent::RelPath::from_parts(&[path.as_str()]), *size)
        })
        .map(|(i, _)| i)
        .collect()
}

#[uniffi::export]
pub fn torrent_search_with_type(search: String, kind: String) -> String {
    saganak_domain::torrent::filter::with_type(&search, &kind)
}
