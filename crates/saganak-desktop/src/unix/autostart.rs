//! Starting at sign-in: a desktop entry in `~/.config/autostart` on Linux, a launch agent on macOS.

use std::io;
use std::path::PathBuf;

pub const BACKGROUND_FLAG: &str = "--background";

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from)
}

#[cfg(target_os = "macos")]
fn file() -> PathBuf {
    home().join("Library/LaunchAgents/dev.saganak.plist")
}

#[cfg(not(target_os = "macos"))]
fn file() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map_or_else(|| home().join(".config"), PathBuf::from)
        .join("autostart/saganak.desktop")
}

#[cfg(target_os = "macos")]
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(target_os = "macos")]
fn contents() -> String {
    let app = escape(&super::app_path().to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>dev.saganak</string>
    <key>ProgramArguments</key><array><string>{app}</string><string>{BACKGROUND_FLAG}</string></array>
    <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
    )
}

#[cfg(not(target_os = "macos"))]
fn contents() -> String {
    let app = super::app_path().to_string_lossy().replace('"', "\\\"");
    format!(
        "[Desktop Entry]\nType=Application\nName=Sağanak\nExec=\"{app}\" {BACKGROUND_FLAG}\nIcon=saganak\nX-GNOME-Autostart-enabled=true\n"
    )
}

pub fn enabled() -> bool {
    file().is_file()
}

pub fn set(on: bool) -> io::Result<()> {
    let file = file();
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, contents())
}
