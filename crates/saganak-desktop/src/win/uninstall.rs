//! Removes the app: Windows starts it from the app's entry under Installed apps. It goes on from a copy, as the program
//! can't be deleted while it runs. The installer calls it too, to take back what the app wrote outside its folder.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use saganak_ipc::place;
use saganak_msi::Step;
use saganak_store::Database;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{autostart, data, explorer, firefox, firewall, registry};
use crate::uninstall_window::{Failure, Part, show};

/// Opens the window that removes the app.
const ASK: &str = "--uninstall";
/// The same from the copy, with the folder the app is in.
const ASK_FROM_COPY: &str = "--uninstall-from";
/// Takes back the links and entries that name this copy.
const FORGET: &str = "--forget-links";
/// Run after an install into another folder, with the old one.
const MOVED: &str = "--moved";

/// The app's entry under Installed apps, written by the installer.
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Saganak";
const PROGRAM: &str = "Saganak.exe";
const DATABASE_FILES: [&str; 3] = ["saganak.db", "saganak.db-wal", "saganak.db-shm"];
/// In `cache`, but they belong to downloads that aren't finished.
const UNFINISHED: [&str; 3] = ["torrent", "hls", "output"];

/// Does what the installer or Windows asks for; false when `args` ask for nothing of the kind.
pub fn answer(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some(ASK) => {
            let _ = go_on_from_copy();
        }
        Some(ASK_FROM_COPY) => {
            if let Some(dir) = args.get(1) {
                run(Path::new(dir));
            }
        }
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

fn go_on_from_copy() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let copy = std::env::temp_dir().join(format!("Saganak-uninstall-{}", std::process::id()));
    std::fs::create_dir_all(&copy)?;
    let program = copy.join(PROGRAM);
    std::fs::copy(&exe, &program)?;
    for name in place::RUNTIME {
        let library = exe.with_file_name(name);
        if library.exists() {
            std::fs::copy(library, copy.join(name))?;
        }
    }
    Command::new(program)
        .arg(ASK_FROM_COPY)
        .arg(exe.parent().unwrap_or(&copy))
        // The folder a program works in can't be deleted either.
        .current_dir(std::env::temp_dir())
        .spawn()?;
    Ok(())
}

fn run(dir: &Path) {
    let exe = dir.join(PROGRAM);
    let folder = place::data_of(dir);
    let rule = firewall::rule_present(&exe);
    let log = std::env::temp_dir().join("Saganak-uninstall.log");
    let (data, msi_log) = (folder.clone(), log.clone());
    let work = move |parts: &[Part], stop: &AtomicBool, report: &mut dyn FnMut(Step, u8)| {
        remove(&exe, &data, rule, &msi_log, parts, stop, report)
    };
    let _ = show(&folder, rule, &log, Arc::new(work));
    leave_copy();
}

fn remove(
    exe: &Path,
    folder: &Path,
    rule: bool,
    log: &Path,
    parts: &[Part],
    stop: &AtomicBool,
    report: &mut dyn FnMut(Step, u8),
) -> Result<(), Failure> {
    report(Step::Closing, 5);
    if !saganak_ipc::pipe::quit_running(folder) {
        return Err(Failure::StayedOpen);
    }
    if let Some(app) = saganak_msi::installed() {
        let end = saganak_msi::remove(&app.product, log, stop, &mut *report);
        if end.cancelled() {
            return Err(Failure::Cancelled);
        }
        if !end.done() {
            return Err(Failure::Installer(end.text));
        }
    }
    registry::delete_tree(ENTRY);
    if rule {
        report(Step::Firewall, 90);
        let _ = firewall::run_elevated(&firewall::remove_script(exe));
    }
    // Stopping came too late for the app, but not for the data.
    if !parts.is_empty() && !stop.load(Ordering::Relaxed) {
        report(Step::Data, 95);
        clear_all(folder, parts);
    }
    if !folder.join(place::DATABASE).exists() {
        data::forget();
    }
    if let Some(dir) = exe.parent() {
        let _ = std::fs::remove_dir(dir);
    }
    report(Step::Finishing, 100);
    Ok(())
}

/// Deletes the copy this runs from once it has ended.
fn leave_copy() {
    let Some(copy) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
    else {
        return;
    };
    let ours = copy
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("Saganak-uninstall-"));
    if ours && copy.join(PROGRAM).is_file() {
        let _ = Command::new("cmd.exe")
            .raw_arg(format!(
                "/d /c \"ping -n 3 127.0.0.1 >nul & rd /s /q \"{}\"\"",
                copy.display()
            ))
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

fn clear_all(folder: &Path, parts: &[Part]) {
    clear(folder, parts);
    if parts.contains(&Part::Settings) {
        let extension = place::extension_dir(folder);
        let _ = std::fs::remove_dir_all(&extension);
        if let Some(parent) = extension.parent() {
            let _ = std::fs::remove_dir(parent);
        }
        data::forget_extension();
    }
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
