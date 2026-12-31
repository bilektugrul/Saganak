//! Installs and removes Sağanak's MSI package without a window of Windows Installer, telling what it is doing.

mod steps;
#[cfg(windows)]
mod windows;

pub use steps::{Job, Steps};
#[cfg(windows)]
pub use windows::{Installed, Outcome, Pace, install, installed, remove};

/// What is being done, as the window says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Preparing,
    CheckingSpace,
    Closing,
    CopyingApp,
    CopyingHelper,
    Shortcuts,
    Registering,
    RemovingOld,
    Moving,
    Finishing,
    Browsers,
    Unregistering,
    RemovingShortcuts,
    RemovingApp,
    RemovingHelper,
    Firewall,
    Data,
}
