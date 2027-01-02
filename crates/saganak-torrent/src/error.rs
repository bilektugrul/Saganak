#[derive(Debug, thiserror::Error)]
pub enum TorrentError {
    #[error("damaged torrent: {0}")]
    Damaged(String),
    #[error("unsafe file name: {path}")]
    UnsafeName { path: String },
    #[error("BitTorrent v2-only torrents aren't supported yet")]
    V2Only,
    #[error("engine: {0}")]
    Engine(String),
    #[error("storage: {0}")]
    Storage(#[from] std::io::Error),
    #[error("not in the engine")]
    NotLoaded,
    #[error("cancelled")]
    Cancelled,
    #[error("no file is selected")]
    NothingSelected,
}

impl From<saganak_domain::bencode::Damaged> for TorrentError {
    fn from(e: saganak_domain::bencode::Damaged) -> Self {
        Self::Damaged(e.0)
    }
}

#[cfg(feature = "libtorrent")]
impl From<saganak_lt::Exception> for TorrentError {
    fn from(e: saganak_lt::Exception) -> Self {
        Self::Engine(e.to_string())
    }
}

impl From<anyhow::Error> for TorrentError {
    fn from(e: anyhow::Error) -> Self {
        Self::Engine(format!("{e:#}"))
    }
}
