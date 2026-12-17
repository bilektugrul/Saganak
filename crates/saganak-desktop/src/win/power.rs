use std::os::windows::process::CommandExt;

use saganak_domain::queues::WhenDone;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Puts the computer to sleep, hibernates it or shuts it down. Quitting is the app's own business.
pub fn carry_out(action: WhenDone) {
    match action {
        WhenDone::Sleep | WhenDone::Hibernate => unsafe {
            windows_sys::Win32::System::Power::SetSuspendState(action == WhenDone::Hibernate, false, false);
        },
        WhenDone::Shutdown => {
            let _ = std::process::Command::new("shutdown")
                .args(["/s", "/t", "0"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
        WhenDone::Nothing | WhenDone::Quit => {}
    }
}
