#![windows_subsystem = "windows"]

mod add;
mod adding;
mod app;
mod calendar;
mod clipboard;
mod detail;
mod list;
mod platform;
#[cfg(test)]
mod snapshot;
mod stats_view;
mod stream_view;
mod theme;

use std::sync::Arc;

use saganak_domain::download::StorageKind;
use saganak_domain::network::{NetType, NetworkState};
use saganak_service::{DownloadService, NoNotifier, PathStorage, ServiceConfig};
use saganak_store::Database;
use slint::ComponentHandle;

mod ui {
    #![allow(clippy::all, clippy::pedantic, clippy::unwrap_used)]
    slint::include_modules!();
}

use ui::*;

/// The interface language: the saved choice, else the system's.
fn language(settings: &saganak_domain::settings::Settings) -> String {
    settings
        .language
        .clone()
        .filter(|l| !l.is_empty())
        .or_else(sys_locale::get_locale)
        .unwrap_or_else(|| "en".to_owned())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data = platform::data_dir();
    std::fs::create_dir_all(&data)?;
    let db = Arc::new(Database::open(data.join("saganak.db"))?);
    let _ = db.import_legacy_stats(&data.join("stats.db"));
    let settings = db.values().settings()?;
    let download_dir = match (&settings.storage_kind, &settings.storage_dir) {
        (StorageKind::Path, Some(dir)) => std::path::PathBuf::from(dir),
        _ => platform::default_download_dir(settings.hide_default_folder),
    };

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let _guard = rt.enter();
    let (_network, network_rx) = tokio::sync::watch::channel(NetworkState {
        connected: true,
        unmetered: true,
        kind: Some(NetType::Wired),
    });
    let lang = language(&settings);
    let service = DownloadService::start(ServiceConfig {
        db: Arc::clone(&db),
        storage: Arc::new(PathStorage::new(download_dir)),
        notifier: Arc::new(NoNotifier),
        platform: Arc::new(platform::DesktopPlatform::new(data)),
        network: network_rx,
        language: lang.clone(),
    })?;

    let primary = lang.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    let _ = slint::select_bundled_translation(&primary);
    let window = AppWindow::new()?;
    let default_dir = platform::default_download_dir(settings.hide_default_folder);
    let _presenter = app::Presenter::install(&window, service.clone(), rt.handle().clone(), &primary, default_dir);
    window.run()?;
    rt.block_on(service.shutdown());
    Ok(())
}
