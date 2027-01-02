//! Keeps the data of an installed copy in the folder it is installed in.

use std::path::{Path, PathBuf};

use saganak_ipc::place;

use super::registry::{delete_value, value, write};

/// Moves the data into the app's own folder when it is still elsewhere; returns the folder to use. No other copy may
/// be running with it.
pub fn settle(data: PathBuf) -> PathBuf {
    let Some(home) = place::home() else { return data };
    if data != home {
        // Closing the database puts what its log holds back into it.
        drop(saganak_store::Database::open(data.join(place::DATABASE)));
        saganak_service::clear_old_cookies(&data.join("cache"));
        if place::move_data(&data, &home).is_err() {
            return data;
        }
        let extension = data.join(place::EXTENSION);
        if extension.join("chromium").is_dir() {
            let _ = write(&value(place::KEY, place::EXTENSION_DIR, &extension.to_string_lossy()));
        }
        leave_folder(&data);
    }
    let _ = write(&value(place::KEY, place::DATA, &home.to_string_lossy()));
    home
}

/// Removes the folder of an install that was moved away, once nothing is left in it.
fn leave_folder(data: &Path) {
    if data.ends_with(place::FOLDER)
        && let Some(dir) = data.parent()
    {
        let _ = std::fs::remove_dir(dir);
    }
}

/// Nothing is left for a later install to find.
pub fn forget() {
    delete_value(place::KEY, place::DATA);
}

pub fn forget_extension() {
    delete_value(place::KEY, place::EXTENSION_DIR);
}

/// Brings along what still names the program in `old`, the folder it was installed in before.
pub fn follow(old: &Path) {
    let Ok(exe) = std::env::current_exe() else { return };
    let old: PathBuf = old.components().collect::<PathBuf>().join("Saganak.exe");
    if old == exe {
        return;
    }
    super::shortcuts::follow(&old);
    if super::autostart::starts(&old) {
        let _ = super::autostart::set(true);
    }
    #[cfg(feature = "torrent")]
    if super::associations::owns_magnet(&old) {
        let _ = super::associations::set(true);
    }
    if super::firewall::rule_present(&old) {
        let _ = super::firewall::run_elevated(&super::firewall::move_script(&old, &exe));
    }
}
