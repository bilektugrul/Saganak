#![windows_subsystem = "windows"]

#[cfg(feature = "torrent")]
use saganak_torrent as _;

mod add;
mod adding;
mod app;
mod browsers;
mod calendar;
mod capabilities;
mod cli;
mod clipboard;
mod detail;
mod extension_install;
mod list;
mod notifier;
#[cfg(windows)]
#[path = "win/mod.rs"]
mod os;
#[cfg(unix)]
#[path = "unix/mod.rs"]
mod os;
mod platform;
mod selection;
#[cfg(test)]
mod snapshot;
mod stats_view;
mod stream_view;
mod theme;
#[cfg(feature = "torrent")]
mod torrent_row;
mod tray_menu;
mod type_ahead;
mod version;
mod video_answer;
mod window_state;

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

fn ping_reply(service: &DownloadService) -> saganak_ipc::Reply {
    let accent = theme::accent(service.settings().accent) & 0x00ff_ffff;
    saganak_ipc::Reply {
        capabilities: capabilities::for_settings(&service.settings()),
        accent: Some(format!("#{accent:06x}")),
        ..saganak_ipc::Reply::ok()
    }
}

/// The installer runs this before it removes the app, so Windows doesn't keep pointing to it.
#[cfg(feature = "torrent")]
const FORGET_LINKS: &str = "--forget-links";

/// The links, torrent files and magnets the app was started with; a file's path is made whole, as the running copy may
/// have another working folder.
fn opened(text: &str) -> Vec<String> {
    #[cfg(feature = "torrent")]
    {
        use adding::torrent::{Detected, source_of};
        let (torrents, rest): (Vec<&str>, Vec<&str>) = text
            .lines()
            .partition(|l| matches!(source_of(l), Some(Detected::Magnet(_) | Detected::Path(_))));
        let mut out: Vec<String> = torrents
            .into_iter()
            .map(|l| match source_of(l) {
                Some(Detected::Path(p)) => std::path::absolute(&p).unwrap_or(p).to_string_lossy().into_owned(),
                _ => l.trim().to_owned(),
            })
            .collect();
        out.extend(add::links(&rest.join("\n")));
        out
    }
    #[cfg(not(feature = "torrent"))]
    add::links(text)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let background = args.iter().any(|a| a == os::autostart::BACKGROUND_FLAG);
    #[cfg(feature = "torrent")]
    if args.iter().any(|a| a == FORGET_LINKS) {
        os::associations::set(false)?;
        return Ok(());
    }
    let data = saganak_ipc::data_dir();
    std::fs::create_dir_all(&data)?;
    log_panics(&data);
    let links = match cli::parse(&args) {
        None => opened(&args.join("\n")),
        Some(cli::Cli::Add(text)) => opened(&text),
        Some(command) => {
            run_command(command, &data);
            return Ok(());
        }
    };
    let launch = if links.is_empty() {
        Message::Show
    } else {
        Message::Open { links }
    };

    apply_scale(&data);
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let _guard = rt.enter();
    let pipe = saganak_ipc::pipe::name(&data);
    let Some(server) = saganak_ipc::pipe::claim(&pipe)? else {
        let reply = rt.block_on(saganak_ipc::pipe::send(&pipe, &launch))?;
        // An older copy still running doesn't know the message.
        if let (Some("message"), Message::Open { links }) = (reply.error.as_deref(), launch) {
            let add = Message::Add(saganak_ipc::AddMessage::of_urls(links));
            rt.block_on(saganak_ipc::pipe::send(&pipe, &add))?;
        }
        return Ok(());
    };
    if saganak_ipc::default_data_dir() && !os::firefox::registered(&data) {
        let _ = os::firefox::register(&data);
    }

    run(&data, launch, background, &rt, server, pipe)
}

/// Opens the window and stays until the app is quit.
fn run(
    data: &std::path::Path,
    launch: Message,
    background: bool,
    rt: &tokio::runtime::Runtime,
    server: saganak_ipc::pipe::Server,
    pipe: String,
) -> Result<(), Box<dyn std::error::Error>> {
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
    let _network_watch = os::network::watch(network);
    let lang = language(&settings);
    let service = DownloadService::start(ServiceConfig {
        db: Arc::clone(&db),
        storage: Arc::new(PathStorage::new(download_dir).with_remover(os::trash::delete)),
        notifier: Arc::new(notifier::TrayNotifier::new(Arc::clone(&db))),
        platform: Arc::new(platform::DesktopPlatform::new(data.to_path_buf())),
        network: network_rx,
        language: lang.clone(),
    })?;

    if std::env::var_os("SLINT_BACKEND").is_none() {
        let _ = slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("skia".into())
            .select();
    }
    let _ = slint::select_bundled_translation(&lang);
    let window = AppWindow::new()?;
    let default_dir = platform::default_download_dir(settings.hide_default_folder);
    let presenter = app::Presenter::install(&window, service.clone(), rt.handle().clone(), &lang, default_dir);
    let placement = window_state::Placement::install(window.window(), Arc::clone(&db));
    hide_on_close(&window, placement.clone());
    window_state::install_layout(&window, Arc::clone(&db));
    window_state::install_mouse_back(&window);
    rt.spawn(async {
        capabilities::detect().await;
    });
    let pipe_service = service.clone();
    let pipe_rt = rt.handle().clone();
    let turkish = lang.starts_with("tr");
    rt.spawn(saganak_ipc::pipe::serve(server, pipe, move |message| {
        if let Some(reply) = saganak_service::remote::answer(&pipe_service, &message, &pipe_rt) {
            return reply;
        }
        if let Some(reply) = video_answer::answer(&pipe_service, &pipe_rt, &message, turkish) {
            return reply;
        }
        let reply = match &message {
            Message::Add(add) if add.request().is_none() => saganak_ipc::Reply::error("items"),
            Message::Ping => ping_reply(&pipe_service),
            _ => saganak_ipc::Reply::ok(),
        };
        app::later(move |p| p.handle_message(message));
        reply
    }));
    if !background {
        presenter.show_window();
        placement.maximize(window.window());
    }
    if matches!(launch, Message::Open { .. }) {
        presenter.handle_message(launch);
    }
    slint::run_event_loop_until_quit()?;
    placement.remember(window.window());
    presenter.finish_deletes_before_exit();
    os::power::stay_awake(false);
    os::tray::remove();
    rt.block_on(service.shutdown());
    Ok(())
}

/// Closing the window hides it to the tray (or quits without one), keeping its place for the next run.
fn hide_on_close(window: &AppWindow, placement: window_state::Placement) {
    let weak = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(w) = weak.upgrade() {
            placement.remember(w.window());
        }
        if !os::tray::installed() {
            let _ = slint::quit_event_loop();
        } else if !app::close_to_tray() {
            app::later(|p| p.quit_from_close());
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        app::later(|p| p.hide_window());
        slint::CloseRequestResponse::HideWindow
    });
}

/// Sets the interface size before any window or thread exists; Slint reads it when it creates the window.
/// Writes a panic's message, place and stack to `crash.log` in the data folder before the default handler runs.
fn log_panics(data: &std::path::Path) {
    let path = data.join("crash.log");
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = format!(
            "Sağanak {} at {}\n{info}\n{}\n\n",
            version::label(),
            jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S"),
            std::backtrace::Backtrace::force_capture()
        );
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = std::io::Write::write_all(&mut file, text.as_bytes());
        }
        default(info);
    }));
}

fn apply_scale(data: &std::path::Path) {
    let scale = Database::open(data.join("saganak.db"))
        .ok()
        .and_then(|db| db.values().settings().ok())
        .map_or(100, |s| s.ui_scale);
    if os::dpi::SCALE_AT_START
        && scale != 100
        && (50..=300).contains(&scale)
        && std::env::var_os("SLINT_SCALE_FACTOR").is_none()
    {
        // SAFETY: called at the start of `main`, before the runtime or any other thread is started.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(
                "SLINT_SCALE_FACTOR",
                format!("{}", os::dpi::system_scale() * f64::from(scale) / 100.0),
            );
        }
    }
}

/// Runs a command-line command against the running app and prints the answer.
fn run_command(command: cli::Cli, data: &std::path::Path) {
    let console = os::console::attach();
    let say = |text: &str| {
        if console {
            println!("\n{text}");
        }
    };
    let message = match command {
        cli::Cli::Ask(message) => message,
        cli::Cli::Wrong(error) => return say(&format!("{error}\n\n{}", cli::USAGE)),
        cli::Cli::Help | cli::Cli::Add(_) => return say(cli::USAGE),
    };
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return;
    };
    let pipe = saganak_ipc::pipe::name(data);
    match rt.block_on(saganak_ipc::pipe::send(&pipe, &message)) {
        Err(_) => say("Sağanak is not running."),
        Ok(reply) if !reply.ok => say(&format!("Failed: {}", reply.error.unwrap_or_default())),
        Ok(reply) => match reply.downloads {
            Some(downloads) => say(&cli::table(&downloads)),
            None => say("Done."),
        },
    }
}

#[cfg(all(test, feature = "torrent"))]
mod tests {
    #[test]
    fn torrents_and_links_on_the_command_line() {
        let got = super::opened("--background\nmagnet:?xt=urn:btih:abc\nmovie.torrent\nhttps://x.org/a.zip");
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], "magnet:?xt=urn:btih:abc");
        assert!(std::path::Path::new(&got[1]).is_absolute() && got[1].ends_with("movie.torrent"));
        assert_eq!(got[2], "https://x.org/a.zip");
    }
}
