//! The remote control server on the local network, following its setting.

use saganak_ipc::lan;
use slint::ComponentHandle;

use super::{Presenter, later};
use crate::SettingsState;

impl Presenter {
    /// Starts, restarts (for a new code) or stops the server to follow the settings.
    pub(super) fn apply_remote(&self) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            let _ = service.start_receiver(&hostname(), crate::version::name()).await;
            later(|p| p.show_remote_address());
        });
    }

    pub(super) fn remote_new_code(&self) {
        let service = self.service.clone();
        self.rt.spawn(async move { service.renew_receiver_code().await });
    }

    fn show_remote_address(&self) {
        let Some(w) = self.window() else { return };
        let address = match (lan::local_address(), self.service.receiver_port()) {
            (Some(ip), Some(port)) => format!("http://{ip}:{port}"),
            (None, Some(port)) => format!("http://localhost:{port}"),
            _ => String::new(),
        };
        w.global::<SettingsState>().set_remote_address(address.into());
    }
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Sağanak".to_owned())
}
