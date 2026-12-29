//! Whether the system asks apps for less motion.

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

static REDUCED: AtomicBool = AtomicBool::new(false);
static ASKING: AtomicBool = AtomicBool::new(false);

/// What the system said last.
pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// Asks the system again in the background, as it takes a program of its own; `changed` runs on that thread.
pub fn renew(changed: impl FnOnce() + Send + 'static) {
    if ASKING.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let now = ask();
        let before = REDUCED.swap(now, Ordering::Relaxed);
        ASKING.store(false, Ordering::Relaxed);
        if now != before {
            changed();
        }
    });
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// True when "Reduce motion" is on in macOS's accessibility settings.
#[cfg(target_os = "macos")]
fn ask() -> bool {
    output("defaults", &["read", "com.apple.universalaccess", "reduceMotion"]).is_some_and(|v| v == "1")
}

/// True when the GNOME desktop has animations turned off.
#[cfg(not(target_os = "macos"))]
fn ask() -> bool {
    output(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "enable-animations"],
    )
    .is_some_and(|v| v == "false")
}
