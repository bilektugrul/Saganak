//! The server on the local network that takes links from the browser extension and other devices.

use crate::{Core, CoreError, failed};

#[uniffi::export]
impl Core {
    pub fn receiver_port(&self) -> Option<u16> {
        self.service.receiver_port()
    }

    /// The pairing code; made on first use.
    pub fn receiver_code(&self) -> String {
        let _guard = self.rt.enter();
        self.service.receiver_code()
    }

    /// Takes over the pairing code kept outside the core before 0.8.0, and when the extension was last seen. Returns
    /// the code in use from now on.
    pub fn adopt_receiver_code(&self, code: String, seen_at: i64) -> String {
        let _guard = self.rt.enter();
        self.service.adopt_receiver_code(&code, seen_at)
    }

    /// When Firefox for Android last reached the receiver, epoch milliseconds; 0 when never.
    pub fn extension_seen_at(&self) -> i64 {
        self.service.extension_seen_at()
    }
}

/// These run to their end on the core's own runtime, also when Kotlin stops waiting for them.
#[uniffi::export(async_runtime = "tokio")]
impl Core {
    /// Listens for links if the settings say so; returns the port.
    pub async fn start_receiver(&self, name: String, version: String) -> Result<Option<u16>, CoreError> {
        let service = self.service.clone();
        self.rt
            .spawn(async move { service.start_receiver(&name, &version).await })
            .await
            .map_err(failed)?
            .map_err(failed)
    }

    pub async fn stop_receiver(&self) {
        let service = self.service.clone();
        let _ = self.rt.spawn(async move { service.stop_receiver().await }).await;
    }

    /// A new pairing code; the old one stops working at once.
    pub async fn renew_receiver_code(&self) -> Result<String, CoreError> {
        let service = self.service.clone();
        self.rt
            .spawn(async move { service.renew_receiver_code().await })
            .await
            .map_err(failed)
    }
}
