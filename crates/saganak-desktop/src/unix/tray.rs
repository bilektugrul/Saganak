//! Notifications; there is no tray icon on Linux and macOS yet, so closing the window quits the app.

use crate::tray_menu::Item;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(dead_code, reason = "no tray icon sends events on Linux and macOS yet")]
pub enum TrayEvent {
    Show,
    Command(u16),
}

pub fn install(
    _tooltip: &str,
    _build: impl Fn() -> Vec<Item> + 'static,
    _handler: impl Fn(TrayEvent) + 'static,
) -> bool {
    false
}

/// Whether the app keeps running in the tray after its window is closed.
pub fn installed() -> bool {
    false
}

pub fn set_tooltip(_text: &str) {}

/// Shows a system notification; can be called from any thread.
#[cfg(target_os = "macos")]
pub fn notify(title: &str, text: &str) {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let script = format!("display notification {} with title {}", quote(text), quote(title));
    let _ = std::process::Command::new("osascript").args(["-e", &script]).spawn();
}

/// Shows a system notification; can be called from any thread.
#[cfg(not(target_os = "macos"))]
pub fn notify(title: &str, text: &str) {
    let _ = std::process::Command::new("notify-send")
        .args(["--app-name=Sağanak", "--icon=saganak", title, text])
        .spawn();
}

pub fn remove() {}
