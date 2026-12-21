//! Torrent screens drawn without a screen, beside the rest of the snapshots.

use slint::platform::software_renderer::MinimalSoftwareWindow;

use crate::AppWindow;

pub(super) fn render_all(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let _ = (app, window);
}
