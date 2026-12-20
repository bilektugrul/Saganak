//! Whether the system asks apps for less motion.

use std::process::Command;

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// True when "Reduce motion" is on in macOS's accessibility settings.
#[cfg(target_os = "macos")]
pub fn reduced() -> bool {
    output("defaults", &["read", "com.apple.universalaccess", "reduceMotion"]).is_some_and(|v| v == "1")
}

/// True when the GNOME desktop has animations turned off.
#[cfg(not(target_os = "macos"))]
pub fn reduced() -> bool {
    output(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "enable-animations"],
    )
    .is_some_and(|v| v == "false")
}
