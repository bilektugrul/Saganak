//! Sağanak's own copies: `<helpers>/<helper>/<version>/<program>`, with `current` naming the one in use and the
//! one before it kept, so a running copy is never overwritten and an update can be taken back.

use std::path::{Path, PathBuf};

use crate::asset::Helper;
use crate::channel::Channel;

const CURRENT: &str = "current";
const PREVIOUS: &str = "previous";
const CHANNEL: &str = "channel";

fn root(helpers: &Path, helper: Helper) -> PathBuf {
    helpers.join(helper.id())
}

fn read_marker(dir: &Path, marker: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(marker)).ok()?;
    let version = text.trim();
    safe_version(version).then(|| version.to_owned())
}

fn program_in(dir: &Path, helper: Helper, version: &str) -> PathBuf {
    dir.join(version).join(helper.program())
}

/// The version of the own copy in use.
pub fn current_version(helpers: &Path, helper: Helper) -> Option<String> {
    read_marker(&root(helpers, helper), CURRENT)
}

/// The own copy in use, if it is there.
pub fn current(helpers: &Path, helper: Helper) -> Option<PathBuf> {
    let dir = root(helpers, helper);
    let path = program_in(&dir, helper, &read_marker(&dir, CURRENT)?);
    path.is_file().then_some(path)
}

/// The own copy used before the last update, if it is still there.
pub fn previous(helpers: &Path, helper: Helper) -> Option<(String, PathBuf)> {
    let dir = root(helpers, helper);
    let version = read_marker(&dir, PREVIOUS)?;
    let path = program_in(&dir, helper, &version);
    path.is_file().then_some((version, path))
}

fn safe_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 40
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && version != "."
        && version != ".."
}

/// Moves the checked `program` file in as `version` and makes it the one in use; the one in use until now stays
/// as the previous one, and older ones are removed. Returns the installed program.
pub fn install(helpers: &Path, helper: Helper, version: &str, program: &Path) -> std::io::Result<PathBuf> {
    install_from(helpers, helper, None, version, program)
}

/// The channel the own copy in use came from; `None` for one installed before channels were noted.
pub fn current_channel(helpers: &Path, helper: Helper) -> Option<Channel> {
    let dir = root(helpers, helper);
    let version = read_marker(&dir, CURRENT)?;
    let text = std::fs::read_to_string(dir.join(version).join(CHANNEL)).ok()?;
    Channel::from_id(text.trim())
}

/// Removes Sağanak's own copies of `helper`.
pub fn uninstall(helpers: &Path, helper: Helper) -> std::io::Result<()> {
    match std::fs::remove_dir_all(root(helpers, helper)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The bytes the own copies take on disk.
pub fn disk_usage(helpers: &Path) -> u64 {
    fn walk(dir: &Path) -> u64 {
        std::fs::read_dir(dir).map_or(0, |entries| {
            entries
                .flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => walk(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        })
    }
    walk(helpers)
}

/// Like [`install`], noting the channel the version came from.
pub fn install_from(
    helpers: &Path,
    helper: Helper,
    channel: Option<Channel>,
    version: &str,
    program: &Path,
) -> std::io::Result<PathBuf> {
    if !safe_version(version) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad version"));
    }
    let dir = root(helpers, helper);
    let target = program_in(&dir, helper, version);
    std::fs::create_dir_all(target.parent().unwrap_or(&dir))?;
    if std::fs::rename(program, &target).is_err() {
        std::fs::copy(program, &target)?;
        let _ = std::fs::remove_file(program);
    }
    make_executable(&target)?;
    if let (Some(channel), Some(folder)) = (channel, target.parent()) {
        std::fs::write(folder.join(CHANNEL), channel.id())?;
    }
    let before = read_marker(&dir, CURRENT).filter(|v| v != version);
    write_marker(&dir, CURRENT, version)?;
    match &before {
        Some(old) => write_marker(&dir, PREVIOUS, old)?,
        None => {
            let _ = std::fs::remove_file(dir.join(PREVIOUS));
        }
    }
    prune(&dir, &[Some(version), before.as_deref()]);
    Ok(target)
}

/// Makes the previous copy the one in use again (the one in use becomes the previous).
pub fn roll_back(helpers: &Path, helper: Helper) -> std::io::Result<Option<String>> {
    let dir = root(helpers, helper);
    let Some((old, _)) = previous(helpers, helper) else {
        return Ok(None);
    };
    let now = read_marker(&dir, CURRENT);
    write_marker(&dir, CURRENT, &old)?;
    match now {
        Some(v) => write_marker(&dir, PREVIOUS, &v)?,
        None => {
            let _ = std::fs::remove_file(dir.join(PREVIOUS));
        }
    }
    Ok(Some(old))
}

fn write_marker(dir: &Path, marker: &str, version: &str) -> std::io::Result<()> {
    let tmp = dir.join(format!("{marker}.tmp"));
    std::fs::write(&tmp, version)?;
    std::fs::rename(tmp, dir.join(marker))
}

/// Removes versions other than `keep`; a version still running (Windows won't delete it) stays until next time.
fn prune(dir: &Path, keep: &[Option<&str>]) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() && !keep.contains(&Some(name.as_str())) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged(dir: &Path, text: &str) -> PathBuf {
        let p = dir.join(format!("staged-{text}"));
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn keeps_the_copy_in_use_and_the_one_before() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let helpers = dir.path().join("helpers");
        install(&helpers, Helper::YtDlp, "2026.11.01", &staged(dir.path(), "a")).unwrap();
        install(&helpers, Helper::YtDlp, "2026.12.01", &staged(dir.path(), "b")).unwrap();
        install(&helpers, Helper::YtDlp, "2026.12.12", &staged(dir.path(), "c")).unwrap();
        assert_eq!(current_version(&helpers, Helper::YtDlp).as_deref(), Some("2026.12.12"));
        assert_eq!(previous(&helpers, Helper::YtDlp).unwrap().0, "2026.12.01");
        assert!(!helpers.join("yt-dlp/2026.11.01").exists());
        assert_eq!(
            std::fs::read_to_string(current(&helpers, Helper::YtDlp).unwrap()).unwrap(),
            "c"
        );

        assert_eq!(
            roll_back(&helpers, Helper::YtDlp).unwrap().as_deref(),
            Some("2026.12.01")
        );
        assert_eq!(
            std::fs::read_to_string(current(&helpers, Helper::YtDlp).unwrap()).unwrap(),
            "b"
        );
        assert_eq!(previous(&helpers, Helper::YtDlp).unwrap().0, "2026.12.12");
    }

    #[test]
    fn notes_the_channel_and_removes_everything() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let helpers = dir.path().join("helpers");
        install(&helpers, Helper::YtDlp, "2026.12.12", &staged(dir.path(), "a")).unwrap();
        assert_eq!(current_channel(&helpers, Helper::YtDlp), None);
        install_from(
            &helpers,
            Helper::YtDlp,
            Some(Channel::Nightly),
            "2026.12.17.232812",
            &staged(dir.path(), "b"),
        )
        .unwrap();
        assert_eq!(current_channel(&helpers, Helper::YtDlp), Some(Channel::Nightly));
        assert!(disk_usage(&helpers) >= 2);
        uninstall(&helpers, Helper::YtDlp).unwrap();
        assert!(current(&helpers, Helper::YtDlp).is_none());
        uninstall(&helpers, Helper::YtDlp).unwrap();
    }

    #[test]
    fn refuses_a_version_that_would_leave_the_folder() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let file = staged(dir.path(), "x");
        assert!(install(dir.path(), Helper::Node, "../evil", &file).is_err());
        assert!(install(dir.path(), Helper::Node, "..", &file).is_err());
    }
}
