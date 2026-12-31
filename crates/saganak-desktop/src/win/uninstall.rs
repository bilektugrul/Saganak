//! What the installer runs before it removes the app: asks which of its data to delete and takes back what the app
//! wrote outside its folder.

use std::path::Path;
use std::time::{Duration, Instant};

use saganak_ipc::{Message, place};
use saganak_store::Database;

use super::{autostart, data, explorer, firefox, firewall};
use crate::uninstall_window::{Part, ask};

/// Asks and deletes; not run when the installer has no window.
pub const ASK: &str = "--uninstall";
/// Takes back the links and entries that name this copy.
pub const FORGET: &str = "--forget-links";
/// Run after an install into another folder, with the old one.
pub const MOVED: &str = "--moved";

const DATABASE_FILES: [&str; 3] = ["saganak.db", "saganak.db-wal", "saganak.db-shm"];
/// In `cache`, but they belong to downloads that aren't finished.
const UNFINISHED: [&str; 3] = ["torrent", "hls", "output"];

/// Does what the installer asks for; false when `args` ask for nothing of the kind.
pub fn answer(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some(ASK) => run(),
        Some(FORGET) => forget(),
        Some(MOVED) => {
            if let Some(old) = args.get(1) {
                data::follow(Path::new(old));
            }
        }
        _ => return false,
    }
    true
}

fn forget() {
    explorer::forget();
    firefox::forget();
    if std::env::current_exe().is_ok_and(|exe| autostart::starts(&exe)) {
        let _ = autostart::set(false);
    }
    #[cfg(feature = "torrent")]
    let _ = super::associations::set(false);
}

fn run() {
    let folder = saganak_ipc::data_dir();
    let rule = std::env::current_exe().ok().filter(|exe| firewall::rule_present(exe));
    let parts = ask(&folder, rule.is_some());
    let gone = quit_running(&folder);
    if let Some(exe) = rule {
        let _ = firewall::run_elevated(&firewall::remove_script(&exe));
    }
    if !gone {
        return;
    }
    clear(&folder, &parts);
    if parts.contains(&Part::Settings) {
        let extension = place::extension_dir(&folder);
        let _ = std::fs::remove_dir_all(&extension);
        if let Some(parent) = extension.parent() {
            let _ = std::fs::remove_dir(parent);
        }
        data::forget_extension();
    }
    if !folder.join(place::DATABASE).exists() {
        data::forget();
    }
}

/// Has the running copy quit and waits until it is gone; false when it stays.
fn quit_running(folder: &Path) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return false;
    };
    let pipe = saganak_ipc::pipe::name(folder);
    let _ = rt.block_on(saganak_ipc::pipe::send(&pipe, &Message::Quit));
    let _guard = rt.enter();
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        if matches!(saganak_ipc::pipe::claim(&pipe), Ok(Some(_))) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// What a file or folder of the data folder belongs to; `None` for the database and for what isn't Sağanak's.
fn part_of(name: &str) -> Option<Part> {
    Some(match name {
        "settings.properties"
        | "devices.json"
        | "translations"
        | "extension"
        | "extension-seen.json"
        | "extension-seen.lock"
        | "tray-hint-shown"
        | "native-host.json"
        | "native-host-chromium.json"
        | "native-host.bat"
        | "native-host.args"
        | "app.args"
        | "ipc.json"
        | "instance.lock" => Part::Settings,
        "torrent" => Part::History,
        "crash.log" | "native-host.log" | "exports" => Part::Logs,
        _ if name.starts_with("downloads.db") || name.starts_with("stats.db") => Part::History,
        _ if name.starts_with("logs.db") => Part::Logs,
        _ => return None,
    })
}

fn remove_entries(folder: &Path, chosen: impl Fn(&str) -> bool) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        if chosen(&entry.file_name().to_string_lossy()) {
            let _ = place::remove(&entry.path());
        }
    }
}

/// Deletes the chosen parts from the data folder, and the folder when nothing is left in it.
fn clear(folder: &Path, parts: &[Part]) {
    let has = |part| parts.contains(&part);
    remove_entries(folder, |name| part_of(name).is_some_and(has));
    let cache = folder.join("cache");
    remove_entries(&cache, |name| {
        has(if UNFINISHED.contains(&name) {
            Part::History
        } else {
            Part::Helpers
        })
    });
    let _ = std::fs::remove_dir(&cache);
    let [settings, history, logs] = [Part::Settings, Part::History, Part::Logs].map(has);
    if settings && history && logs {
        remove_entries(folder, |name| DATABASE_FILES.contains(&name));
    } else if (settings || history || logs)
        && folder.join(place::DATABASE).is_file()
        && let Ok(db) = Database::open(folder.join(place::DATABASE))
    {
        let _ = db.forget(settings, history, logs);
    }
    let _ = std::fs::remove_dir(folder);
}

#[cfg(test)]
mod tests {
    use saganak_tempdir::tempdir;

    use super::*;

    fn fill(folder: &Path) {
        for file in [
            "devices.json",
            "stats.db",
            "crash.log",
            "cache/helpers/yt-dlp/yt-dlp.exe",
            "cache/torrent/parts/a",
        ] {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let db = Database::open(folder.join("saganak.db")).unwrap();
        db.values().set("desktop.window", "1").unwrap();
        db.values().set("host_rate.a.com", "1").unwrap();
    }

    fn left(folder: &Path, files: &[&str]) -> Vec<bool> {
        files.iter().map(|file| folder.join(file).exists()).collect()
    }

    #[test]
    fn everything_chosen_leaves_nothing() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("UserData");
        fill(&folder);
        clear(&folder, &Part::ALL);
        assert!(!folder.exists());
    }

    #[test]
    fn a_file_of_someone_else_stays() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("UserData");
        fill(&folder);
        std::fs::write(folder.join("film.mkv"), "").unwrap();
        clear(&folder, &Part::ALL);
        let names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["film.mkv"]);
    }

    #[test]
    fn only_the_chosen_part_goes() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("UserData");
        let files = [
            "saganak.db",
            "devices.json",
            "stats.db",
            "crash.log",
            "cache/helpers",
            "cache/torrent/parts/a",
        ];
        fill(&folder);
        clear(&folder, &[]);
        assert_eq!(left(&folder, &files), [true; 6]);
        clear(&folder, &[Part::Helpers]);
        assert_eq!(left(&folder, &files), [true, true, true, true, false, true]);
        clear(&folder, &[Part::Settings]);
        assert_eq!(left(&folder, &files), [true, false, true, true, false, true]);
        let db = Database::open(folder.join("saganak.db")).unwrap();
        assert_eq!(db.values().get("desktop.window").unwrap(), None);
        assert!(db.values().get("host_rate.a.com").unwrap().is_some());
        drop(db);
        clear(&folder, &[Part::History]);
        assert_eq!(left(&folder, &files), [true, false, false, true, false, false]);
    }
}
