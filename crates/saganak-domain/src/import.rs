//! Apps whose downloads can be imported, and what an imported download still borrows from its app.

use serde::{Deserialize, Serialize};

text_enum! {
    /// An app whose downloads can be imported.
    #[derive(Default)]
    pub enum App {
        QBittorrent = "QBITTORRENT",
        Mdm = "MDM",
        Idm = "IDM",
        Flud = "FLUD",
        Transmission = "TRANSMISSION",
        UTorrent = "UTORRENT",
        /// Torrent files or a list the user picked, from no particular app.
        #[default]
        Files = "FILES",
    }
}

impl App {
    /// The app's name; empty for plain files.
    pub const fn label(self) -> &'static str {
        match self {
            Self::QBittorrent => "qBittorrent",
            Self::Mdm => "Mister Download Manager",
            Self::Idm => "Internet Download Manager",
            Self::Flud => "Flud",
            Self::Transmission => "Transmission",
            Self::UTorrent => "uTorrent",
            Self::Files => "",
        }
    }

    /// Its programs, in lower case without an extension; none where a running one can't be seen.
    pub const fn programs(self) -> &'static [&'static str] {
        match self {
            Self::QBittorrent => &["qbittorrent", "qbittorrent-nox"],
            Self::Mdm => &["misterdownloadmanager"],
            Self::Idm => &["idman"],
            Self::Transmission => &[
                "transmission",
                "transmission-qt",
                "transmission-gtk",
                "transmission-daemon",
            ],
            Self::UTorrent => &["utorrent", "bittorrent"],
            Self::Flud | Self::Files => &[],
        }
    }
}

/// What an imported download still borrows from the app it came from; gone once Sağanak has taken its files over.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adopt {
    pub app: App,
    /// Torrent files to rename on the first start: path now, path then, both relative to the folder.
    pub renames: Vec<(String, String)>,
    pub part: Option<BorrowedPart>,
    /// The user said to use the files although they don't look like this torrent's.
    pub accepted: bool,
}

/// The other app's partial file and how far it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BorrowedPart {
    pub from: String,
    /// Sağanak's own partial file, noted before the other one takes its place.
    pub to: Option<String>,
    pub segments: String,
}
