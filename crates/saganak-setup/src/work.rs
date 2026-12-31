//! What the setup does once Install is pressed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use saganak_ipc::place;
use saganak_msi::Step;

use crate::autostart;

static PACKAGE: &[u8] = include_bytes!(env!("SAGANAK_PACKAGE"));

const PROGRAM: &str = "Saganak.exe";

#[derive(Clone, Debug)]
pub struct Plan {
    pub folder: PathBuf,
    /// There is a version to replace.
    pub update: bool,
    /// This very package is installed already.
    pub same: bool,
    pub shortcut: bool,
    pub autostart: bool,
}

/// Why the app isn't installed.
#[derive(Debug)]
pub enum Failure {
    /// Stopped by the user, and everything was put back.
    Cancelled,
    StayedOpen,
    Installer(String),
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Self::Installer(e.to_string())
    }
}

pub fn log_file() -> PathBuf {
    std::env::temp_dir().join("Saganak-setup.log")
}

pub fn options(plan: &Plan) -> String {
    if plan.same {
        return "REINSTALL=ALL".to_owned();
    }
    // With the backslash Windows Installer keeps, or the same folder would look like another one.
    let mut options = format!("INSTALLDIR=\"{}\\\"", plan.folder.display());
    if !plan.update && !plan.shortcut {
        options.push_str(" DESKTOPSHORTCUT=0");
    }
    options
}

pub fn install(plan: &Plan, stop: &AtomicBool, report: &mut dyn FnMut(Step, u8)) -> Result<(), Failure> {
    report(Step::Preparing, 2);
    let own = std::env::temp_dir().join(format!("Saganak-setup-{}", std::process::id()));
    std::fs::create_dir_all(&own)?;
    let end = install_from(&own, plan, stop, report);
    let _ = std::fs::remove_dir_all(&own);
    end?;
    report(Step::Finishing, 98);
    if plan.autostart && !plan.update {
        let _ = autostart::set_for(&plan.folder.join(PROGRAM), true);
    }
    report(Step::Finishing, 100);
    Ok(())
}

fn install_from(own: &Path, plan: &Plan, stop: &AtomicBool, report: &mut dyn FnMut(Step, u8)) -> Result<(), Failure> {
    let package = own.join("Saganak.msi");
    std::fs::write(&package, PACKAGE)?;
    if let Some(present) = place::installed_in() {
        report(Step::Closing, 5);
        if !saganak_ipc::pipe::quit_running(&place::data_of(&present)) {
            return Err(Failure::StayedOpen);
        }
    }
    let end = saganak_msi::install(&package, &options(plan), plan.update, &log_file(), stop, &mut *report);
    if end.cancelled() {
        Err(Failure::Cancelled)
    } else if end.done() {
        Ok(())
    } else {
        Err(Failure::Installer(end.text))
    }
}

pub fn open(folder: &Path) {
    let _ = Command::new(folder.join(PROGRAM)).current_dir(folder).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_install_can_leave_the_shortcut_out() {
        let plan = Plan {
            folder: PathBuf::from(r"D:\Another place\Saganak"),
            update: false,
            same: false,
            shortcut: false,
            autostart: false,
        };
        let folder = r#"INSTALLDIR="D:\Another place\Saganak\""#;
        assert_eq!(options(&plan), format!("{folder} DESKTOPSHORTCUT=0"));
        assert_eq!(
            options(&Plan {
                shortcut: true,
                ..plan.clone()
            }),
            folder
        );
        assert_eq!(
            options(&Plan {
                update: true,
                ..plan.clone()
            }),
            folder
        );
        assert_eq!(
            options(&Plan {
                update: true,
                same: true,
                ..plan
            }),
            "REINSTALL=ALL"
        );
    }
}
