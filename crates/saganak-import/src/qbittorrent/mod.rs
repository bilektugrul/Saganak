//! qBittorrent: its torrents from the resume files or the database, its settings and its categories.

mod ini;
mod resume;
mod settings;
mod sqlite;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use saganak_domain::import::{App, Unsupported};
use saganak_domain::torrent::ShareLimits;
use serde_json::Value as Json;

use self::ini::Ini;
use crate::input;
use crate::{Bundle, QueueItem, ReadError};

pub const TORRENTS: &str = "BT_backup";
pub const DATABASE: &str = "torrents.db";

/// Where one profile of it is.
pub struct Profile<'a> {
    pub ini: &'a Path,
    pub state: &'a Path,
    pub data: &'a Path,
    pub base: Option<&'a Path>,
}

/// What the torrents' entries are read against.
pub struct Around<'a> {
    base: Option<&'a Path>,
    /// Where torrents go when nothing else is said.
    folder: Option<String>,
    categories: BTreeMap<String, String>,
    nested: bool,
    share: ShareLimits,
}

pub fn read(from: &Profile<'_>, scratch: &Path, stop: &dyn Fn() -> bool) -> Result<Bundle, ReadError> {
    let mut out = Bundle::new(App::QBittorrent);
    let ini = Ini::parse(&settings_text(from.ini));
    let categories = categories(from.state);
    let around = Around {
        base: from.base,
        folder: ini
            .text("BitTorrent/Session/DefaultSavePath")
            .map(|p| local(from.base, &p)),
        nested: ini.flag("BitTorrent/Session/SubcategoriesEnabled").unwrap_or(false),
        categories,
        share: settings::share(&ini),
    };
    let in_database = ini.text("BitTorrent/Session/ResumeDataStorageType").as_deref() == Some("SQLite");
    let files = from.data.join(TORRENTS);
    let database = from.data.join(DATABASE);
    if in_database && database.is_file() || !files.is_dir() && database.is_file() {
        sqlite::read(&database, scratch, &around, &mut out, stop)?;
    } else if files.is_dir() {
        resume::read(&files, &around, &mut out, stop)?;
    }
    settings::read(&ini, from, &mut out);
    queues(&around, &mut out);
    out.leave_out(
        Unsupported::CategoryFolders,
        around.categories.values().filter(|p| !p.is_empty()).count(),
    );
    Ok(out)
}

/// A settings file it was writing when it crashed is the newer one.
fn settings_text(ini: &Path) -> String {
    let newer = ini.file_stem().map(|stem| {
        let mut name = stem.to_owned();
        name.push("_new.");
        name.push(ini.extension().unwrap_or_default());
        ini.with_file_name(name)
    });
    newer
        .and_then(|p| input::text(&p))
        .filter(|t| !t.trim().is_empty())
        .or_else(|| input::text(ini))
        .unwrap_or_default()
}

/// Each category's own folder, empty when it has none.
fn categories(state: &Path) -> BTreeMap<String, String> {
    let Some(Json::Object(all)) = input::json(&state.join("categories.json")) else {
        return BTreeMap::new();
    };
    all.into_iter()
        .map(|(name, of)| {
            let folder = of.get("save_path").and_then(Json::as_str).unwrap_or_default();
            (name, folder.to_owned())
        })
        .collect()
}

/// A queue for each category that is in use.
fn queues(around: &Around<'_>, out: &mut Bundle) {
    let mut names: BTreeSet<String> = out.torrents.iter().filter_map(|t| t.queue.clone()).collect();
    names.extend(around.categories.keys().cloned());
    out.queues = names
        .into_iter()
        .map(|name| QueueItem {
            name,
            max: None,
            from_category: true,
        })
        .collect();
}

/// The path as this system writes it; a relative one starts from a portable copy's folder.
fn local(base: Option<&Path>, path: &str) -> String {
    let path = if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    };
    match base.filter(|_| Path::new(&path).is_relative()) {
        Some(base) => base.join(&path).to_string_lossy().into_owned(),
        None => path,
    }
}

impl Around<'_> {
    fn local(&self, path: &str) -> String {
        local(self.base, path)
    }

    /// Where a category's torrents go.
    fn category_folder(&self, category: &str) -> Option<String> {
        if category.is_empty() {
            return self.folder.clone();
        }
        let under = |root: &str, name: &str| PathBuf::from(root).join(name).to_string_lossy().into_owned();
        let own = self.categories.get(category).map_or("", String::as_str);
        if !own.is_empty() {
            let relative = Path::new(own).is_relative();
            return match self.folder.as_deref().filter(|_| relative) {
                Some(root) => Some(local(Some(Path::new(root)), own)),
                None => Some(self.local(own)),
            };
        }
        if self.nested
            && let Some((parent, name)) = category.rsplit_once('/')
        {
            return self.category_folder(parent).map(|root| under(&root, name));
        }
        self.folder
            .as_deref()
            .map(|root| local(Some(Path::new(root)), category))
    }
}
