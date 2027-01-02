use std::borrow::Cow;
use std::path::{Path, PathBuf};

use saganak_domain::import::App;

use crate::qbittorrent::{DATABASE, TORRENTS};
use crate::{files, mdm};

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
    let mut all = qbittorrents(roots);
    all.extend(roots.programs.iter().filter_map(|p| portable(&p.join("profile"))));
    all.dedup();
    let data = if cfg!(windows) { &roots.config } else { &roots.data };
    let folders = mdm::FOLDERS.iter().map(|name| data.join(name));
    all.extend(folders.filter(|f| mdm::holds_list(f)).take(1).map(mister));
    all
}

fn mister(folder: PathBuf) -> Found {
    Found {
        app: App::Mdm,
        place: Place::Folder(folder),
    }
}

/// What the folder or file the user picked is; `None` when it belongs to no app known here.
pub fn recognise(path: &Path, roots: &Roots) -> Option<Found> {
    if path.is_file() {
        let json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
        return files::is_known(path).then(|| Found {
            app: if json { App::Mdm } else { App::Files },
            place: Place::File(path.to_owned()),
        });
    }
    let folders = [path.to_owned(), path.join("data")];
    if let Some(folder) = folders.into_iter().find(|f| mdm::holds_list(f)) {
        return Some(mister(folder));
    }
    let known = |data: &Path| {
        let place = |f: &Found| matches!(&f.place, Place::QBittorrent { data: d, .. } if d == data);
        find(roots).into_iter().find(place)
    };
    let holder = match path.file_name() {
        Some(name) if name == TORRENTS => path.parent()?,
        _ => path,
    };
    if has_torrents(holder) {
        let named = holder.file_name().is_some_and(|n| n == "data");
        let above = holder.parent().filter(|_| named).and_then(portable_in);
        return above
            .or_else(|| known(holder))
            .or_else(|| Some(qbittorrent(holder, holder, holder, None)));
    }
    portable_in(path)
        .or_else(|| portable(path))
        .or_else(|| portable(&path.join("profile")))
}

fn has_torrents(data: &Path) -> bool {
    data.join(TORRENTS).is_dir() || data.join(DATABASE).is_file()
}

/// A portable copy's profile inside `folder`.
fn portable(folder: &Path) -> Option<Found> {
    portable_in(&folder.join("qBittorrent"))
}

fn portable_in(base: &Path) -> Option<Found> {
    let (config, data) = (base.join("config"), base.join("data"));
    (config.is_dir() && has_torrents(&data)).then(|| qbittorrent(&config, &config, &data, Some(base)))
}

fn qbittorrent(config: &Path, state: &Path, data: &Path, base: Option<&Path>) -> Found {
    let name = match base {
        Some(_) => Cow::Borrowed("qBittorrent"),
        None => config.file_name().unwrap_or_default().to_string_lossy(),
    };
    let ending = if cfg!(any(windows, target_os = "macos")) {
        "ini"
    } else {
        "conf"
    };
    Found {
        app: App::QBittorrent,
        place: Place::QBittorrent {
            ini: config.join(format!("{name}.{ending}")),
            state: state.to_owned(),
            data: data.to_owned(),
            base: base.map(Path::to_owned),
        },
    }
}

/// The usual profile and the ones with names of their own.
fn qbittorrents(roots: &Roots) -> Vec<Found> {
    let flatpak = roots.home.join(".var/app/org.qbittorrent.qBittorrent");
    let mut places = vec![(roots.config.clone(), roots.data.clone())];
    if cfg!(target_os = "linux") {
        places.push((roots.config.clone(), roots.data.join("data")));
        places.push((flatpak.join("config"), flatpak.join("data")));
    }
    let mut all = Vec::new();
    for (configs, datas) in places {
        let Ok(entries) = std::fs::read_dir(&datas) else {
            continue;
        };
        let mut names: Vec<_> = entries
            .filter_map(|e| Some(e.ok()?.file_name()))
            .filter(|n| {
                let name = n.to_string_lossy();
                name == "qBittorrent" || name.starts_with("qBittorrent_")
            })
            .collect();
        names.sort();
        for name in names {
            let (config, data) = (configs.join(&name), datas.join(&name));
            if !has_torrents(&data) {
                continue;
            }
            let state = if cfg!(target_os = "macos") {
                roots.home.join("Library/Preferences").join(&name)
            } else {
                config.clone()
            };
            all.push(qbittorrent(&config, &state, &data, None));
        }
    }
    all
}
