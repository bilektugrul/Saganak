use super::{InfoHash, RelPath};

/// What a `.torrent` file describes, read when it is added; never stored as such.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorrentMeta {
    pub hash: InfoHash,
    pub name: String,
    pub total: u64,
    pub piece_length: u32,
    pub pieces: u32,
    pub private: bool,
    pub files: Vec<TorrentFile>,
    pub trackers: Vec<Vec<String>>,
    pub web_seeds: Vec<String>,
    pub comment: Option<String>,
    pub created_by: Option<String>,
    pub creation_date: Option<i64>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorrentFile {
    pub path: RelPath,
    pub size: u64,
    /// Where the file starts in the torrent's joined data.
    pub offset: u64,
    /// A filler file that only aligns the next one to a piece; never shown or written.
    pub padding: bool,
    pub attr: Option<String>,
}
