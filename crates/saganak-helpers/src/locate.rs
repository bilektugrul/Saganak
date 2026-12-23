//! Where a helper is: the one the user chose, Sağanak's own copy, or one on PATH.

use std::path::{Path, PathBuf};

use crate::asset::Helper;
use crate::install;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The program the user chose in the settings.
    Chosen,
    /// Sağanak's own copy, which it keeps up to date.
    Own,
    /// One on PATH, from the system or a package manager.
    System,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub source: Source,
}

/// The program `name` (with `.exe` on Windows when it has no extension) in one of PATH's folders.
pub fn on_path(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) && Path::new(name).extension().is_none() {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file())
}

/// The helper to use: `chosen` when it exists, else the current own copy under `helpers`, else one on PATH.
pub fn find(helper: Helper, chosen: Option<&Path>, helpers: &Path) -> Option<Found> {
    if let Some(path) = chosen.filter(|p| p.is_file()) {
        return Some(Found {
            path: path.to_owned(),
            source: Source::Chosen,
        });
    }
    if let Some(path) = install::current(helpers, helper) {
        return Some(Found {
            path,
            source: Source::Own,
        });
    }
    on_path(helper.id()).map(|path| Found {
        path,
        source: Source::System,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_chosen_program_then_the_own_copy() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let chosen = dir.path().join("mine");
        std::fs::write(&chosen, b"x").unwrap();
        let helpers = dir.path().join("helpers");
        assert_eq!(
            find(Helper::YtDlp, Some(&chosen), &helpers).unwrap().source,
            Source::Chosen
        );
        let staged = dir.path().join("download");
        std::fs::write(&staged, b"y").unwrap();
        install::install(&helpers, Helper::YtDlp, "2026.12.12", &staged).unwrap();
        let found = find(Helper::YtDlp, Some(&dir.path().join("gone")), &helpers).unwrap();
        assert_eq!(found.source, Source::Own);
        assert!(found.path.ends_with(Helper::YtDlp.program()));
    }
}
