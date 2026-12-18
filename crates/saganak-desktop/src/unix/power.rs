//! Putting the computer to sleep or shutting it down when all downloads finish.

use std::process::Command;

use saganak_domain::queues::WhenDone;

#[cfg(target_os = "macos")]
fn command(action: WhenDone) -> Option<Command> {
    let mut c = match action {
        WhenDone::Sleep | WhenDone::Hibernate => {
            let mut c = Command::new("pmset");
            c.arg("sleepnow");
            c
        }
        WhenDone::Shutdown => {
            let mut c = Command::new("osascript");
            c.args(["-e", "tell application \"System Events\" to shut down"]);
            c
        }
        WhenDone::Nothing | WhenDone::Quit => return None,
    };
    c.stdin(std::process::Stdio::null());
    Some(c)
}

#[cfg(not(target_os = "macos"))]
fn command(action: WhenDone) -> Option<Command> {
    let verb = match action {
        WhenDone::Sleep => "suspend",
        WhenDone::Hibernate => "hibernate",
        WhenDone::Shutdown => "poweroff",
        WhenDone::Nothing | WhenDone::Quit => return None,
    };
    let mut c = Command::new("systemctl");
    c.arg(verb);
    Some(c)
}

/// Puts the computer to sleep, hibernates it or shuts it down. Quitting is the app's own business.
pub fn carry_out(action: WhenDone) {
    if let Some(mut c) = command(action) {
        let _ = c.spawn();
    }
}
