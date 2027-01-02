use std::path::{Path, PathBuf};

use saganak_domain::import::App;

/// An app that was found, and where its data is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub app: App,
    pub place: Place,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    QBittorrent {
        /// The settings file.
        ini: PathBuf,
        /// The folder with the categories and other small files.
        state: PathBuf,
        /// The folder with the torrents.
        data: PathBuf,
        /// What relative folders start from, for a portable copy.
        base: Option<PathBuf>,
    },
    Folder(PathBuf),
    File(PathBuf),
}

impl Place {
    /// The place as it is shown to the user.
    pub fn shown(&self) -> String {
        let path = match self {
            Self::QBittorrent { base: Some(base), .. } => base,
            Self::QBittorrent { data, .. } => data,
            Self::Folder(path) | Self::File(path) => path,
        };
        path.to_string_lossy().into_owned()
    }
}

/// Where apps keep their data on this computer.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    pub config: PathBuf,
    pub data: PathBuf,
    pub home: PathBuf,
    /// Folders programs are installed in.
    pub programs: Vec<PathBuf>,
}

/// The apps whose data is in its usual place.
pub fn find(roots: &Roots) -> Vec<Found> {
    let _ = roots;
    Vec::new()
}

/// What the folder or file the user picked is; `None` when it belongs to no app known here.
pub fn recognise(path: &Path) -> Option<Found> {
    let _ = path;
    None
}
