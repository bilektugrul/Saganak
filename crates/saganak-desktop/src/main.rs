#![windows_subsystem = "windows"]

mod add;
mod adding;
mod app;
mod calendar;
mod clipboard;
mod detail;
mod list;
mod notifier;
mod platform;
#[cfg(test)]
mod snapshot;
mod stats_view;
mod stream_view;
mod theme;
mod win;

use std::sync::Arc;

use saganak_domain::download::StorageKind;
use saganak_domain::network::{NetType, NetworkState};
use saganak_ipc::Message;
use saganak_service::{DownloadService, PathStorage, ServiceConfig};
use saganak_store::Database;
use slint::ComponentHandle;

mod ui {
    #![allow(clippy::all, clippy::pedantic, clippy::unwrap_used)]
    slint::include_modules!();
}

use ui::*;

/// The interface language as a primary tag ("tr", "en"): the saved choice, else the system's.
pub fn language(settings: &saganak_domain::settings::Settings) -> String {
    let tag = settings
        .language
        .clone()
        .filter(|l| !l.is_empty())
        .or_else(sys_locale::get_locale)
        .unwrap_or_else(|| "en".to_owned());
    tag.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase()
}

static CAPABILITIES: std::sync::OnceLock<saganak_ipc::Capabilities> = std::sync::OnceLock::new();

/// What this machine's ffmpeg can make, for the extension's menu.
async fn capabilities() -> saganak_ipc::Capabilities {
    use saganak_domain::output::Container;
    let Some(ffmpeg) = saganak_media::find(std::env::var_os("SAGANAK_FFMPEG").as_deref().map(std::path::Path::new))
    else {
        return saganak_ipc::Capabilities::default();
    };
    let encoders = saganak_media::Encoders::of(&ffmpeg).await;
    let all = [
        Container::Mp4,
        Container::Mkv,
        Container::Webm,
        Container::Mp3,
        Container::M4a,
        Container::Opus,
        Container::Flac,
    ];
    saganak_ipc::Capabilities {
        ffmpeg: true,
        containers: all
            .into_iter()
            .filter(|c| encoders.can_make(*c, false))
            .map(|c| c.as_str().to_owned())
            .collect(),
        precise_cut: encoders.can_make(Container::Mp4, true),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let background = args.iter().any(|a| a == win::autostart::BACKGROUND_FLAG);
    let data = saganak_ipc::data_dir();
    std::fs::create_dir_all(&data)?;
    let links = add::links(&args.join("\n"));
    let launch = if links.is_empty() {
        Message::Show
    } else {
        Message::Add(saganak_ipc::AddMessage::of_urls(links))
    };

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let _guard = rt.enter();
    let pipe = saganak_ipc::pipe::name(&data);
    let Some(server) = saganak_ipc::pipe::claim(&pipe)? else {
        rt.block_on(saganak_ipc::pipe::send(&pipe, &launch))?;
        return Ok(());
    };
    if saganak_ipc::default_data_dir() && !win::firefox::registered(&data) {
        let _ = win::firefox::register(&data);
    }

    let db = Arc::new(Database::open(data.join("saganak.db"))?);
    let _ = db.import_legacy_stats(&data.join("stats.db"));
    let settings = db.values().settings()?;
    let download_dir = match (&settings.storage_kind, &settings.storage_dir) {
        (StorageKind::Path, Some(dir)) => std::path::PathBuf::from(dir),
        _ => platform::default_download_dir(settings.hide_default_folder),
    };

    let (network, network_rx) = tokio::sync::watch::channel(NetworkState {
        connected: true,
        unmetered: true,
        kind: Some(NetType::Wired),
    });
    let _network_watch = win::network::watch(network);
    let lang = language(&settings);
    let service = DownloadService::start(ServiceConfig {
        db: Arc::clone(&db),
        storage: Arc::new(PathStorage::new(download_dir).with_remover(win::trash::remove)),
        notifier: Arc::new(notifier::TrayNotifier::new(Arc::clone(&db))),
        platform: Arc::new(platform::DesktopPlatform::new(data.clone())),
        network: network_rx,
        language: lang.clone(),
    })?;

    let _ = slint::select_bundled_translation(&lang);
    let window = AppWindow::new()?;
    let default_dir = platform::default_download_dir(settings.hide_default_folder);
    let presenter = app::Presenter::install(&window, service.clone(), rt.handle().clone(), &lang, default_dir);
    window.window().on_close_requested(|| {
        app::later(|p| p.hide_window());
        slint::CloseRequestResponse::HideWindow
    });
    rt.spawn(async {
        let _ = CAPABILITIES.set(capabilities().await);
    });
    rt.spawn(saganak_ipc::pipe::serve(server, pipe, |message| {
        let reply = match &message {
            Message::Add(add) if add.request().is_none() => saganak_ipc::Reply::error("items"),
            Message::Ping => saganak_ipc::Reply {
                capabilities: CAPABILITIES.get().cloned(),
                ..saganak_ipc::Reply::ok()
            },
            _ => saganak_ipc::Reply::ok(),
        };
        app::later(move |p| p.handle_message(message));
        reply
    }));
    if !background {
        presenter.show_window();
    }
    if matches!(launch, Message::Add(_)) {
        presenter.handle_message(launch);
    }
    slint::run_event_loop_until_quit()?;
    win::tray::remove();
    rt.block_on(service.shutdown());
    Ok(())
}
