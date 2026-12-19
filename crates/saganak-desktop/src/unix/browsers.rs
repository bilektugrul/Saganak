//! The browsers installed here: application bundles on macOS; programs on `PATH` and desktop entries on Linux.

use std::path::{Path, PathBuf};

use saganak_ipc::browsers::BROWSERS;

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from)
}

/// (display name, program) of each browser found.
#[cfg(target_os = "macos")]
pub fn entries() -> Vec<(String, String)> {
    let roots = [PathBuf::from("/Applications"), home().join("Applications")];
    BROWSERS
        .iter()
        .flat_map(|b| b.mac_apps.iter().map(move |a| (b, *a)))
        .filter_map(|(b, app)| {
            roots
                .iter()
                .map(|r| r.join(app))
                .find(|p| p.is_dir())
                .map(|p| (b.name.to_owned(), p.to_string_lossy().into_owned()))
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
pub fn entries() -> Vec<(String, String)> {
    let path: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let mut out: Vec<(String, String)> = BROWSERS
        .iter()
        .filter_map(|b| {
            b.programs
                .iter()
                .flat_map(|p| path.iter().map(move |d| d.join(p)))
                .find(|p| p.is_file())
                .map(|p| (b.name.to_owned(), p.to_string_lossy().into_owned()))
        })
        .collect();
    let dirs = [
        PathBuf::from("/usr/share/applications"),
        home().join(".local/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        home().join(".local/share/flatpak/exports/share/applications"),
        PathBuf::from("/var/lib/snapd/desktop/applications"),
    ];
    for dir in &dirs {
        let Ok(files) = std::fs::read_dir(dir) else { continue };
        for f in files.flatten() {
            if let Some(entry) = desktop_entry(&f.path()) {
                out.push(entry);
            }
        }
    }
    out
}

/// A desktop entry's `Name=` and `Exec=`, for web browsers only.
#[cfg(not(target_os = "macos"))]
fn desktop_entry(file: &Path) -> Option<(String, String)> {
    if file.extension().and_then(|e| e.to_str()) != Some("desktop") {
        return None;
    }
    let text = std::fs::read_to_string(file).ok()?;
    let main = text.split("\n[").next().unwrap_or(&text);
    let field = |key: &str| {
        main.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
            .map(str::to_owned)
    };
    let categories = field("Categories=").unwrap_or_default();
    if !categories.contains("WebBrowser") {
        return None;
    }
    Some((field("Name=")?, field("Exec=").unwrap_or_default()))
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
fn desktop_entry(_file: &Path) -> Option<(String, String)> {
    None
}
