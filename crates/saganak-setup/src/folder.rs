//! The folder the app goes into.

use std::path::{Path, PathBuf};

const NAME: &str = "Saganak";

/// Where a new install goes unless another folder is chosen.
pub fn usual() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(|| PathBuf::from(r"C:\"), PathBuf::from)
        .join(NAME)
}

/// The app gets a folder of its own inside the one that was picked.
pub fn inside(picked: &Path) -> PathBuf {
    let own = picked
        .file_name()
        .is_some_and(|name| ["saganak", "sağanak"].contains(&name.to_string_lossy().to_lowercase().as_str()));
    if own { picked.to_owned() } else { picked.join(NAME) }
}

/// `text` as a folder to install into, unless it can't be one.
pub fn parse(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    let path = PathBuf::from(text);
    let rest = text.get(2..)?;
    let whole = path.is_absolute() && path.parent().is_some();
    (whole && !rest.contains(['"', '<', '>', '|', '?', '*', ':', '/']) && !rest.contains(".."))
        .then(|| path.components().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_folder_gets_one_for_the_app() {
        assert_eq!(inside(Path::new(r"D:\Programs")), Path::new(r"D:\Programs\Saganak"));
        assert_eq!(inside(Path::new(r"D:\")), Path::new(r"D:\Saganak"));
        assert_eq!(
            inside(Path::new(r"D:\Programs\Sağanak")),
            Path::new(r"D:\Programs\Sağanak")
        );
    }

    #[test]
    fn only_a_whole_path_is_taken() {
        let some = |path: &str| Some(PathBuf::from(path));
        assert_eq!(parse(r" D:\Another place\Saganak\ "), some(r"D:\Another place\Saganak"));
        assert_eq!(parse(r"\\server\share\Saganak"), some(r"\\server\share\Saganak"));
        for text in [
            "",
            "D",
            "Saganak",
            r"D:Saganak",
            r"D:\",
            r"D:\a*b",
            "D:\\a\"b",
            r"D:\a\..\b",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
