#![windows_subsystem = "windows"]

#[cfg(feature = "torrent")]
use saganak_torrent as _;

mod add;
mod add_window;
mod adding;
mod app;
mod browsers;
mod calendar;
mod capabilities;
mod cli;
mod clipboard;
mod detail;
mod extension_install;
mod incoming;
mod list;
mod locale;
mod menu_keys;
mod network_text;
mod notifier;
mod order;
#[cfg(windows)]
#[path = "win/mod.rs"]
mod os;
#[cfg(unix)]
#[path = "unix/mod.rs"]
mod os;
mod paint;
mod platform;
mod running;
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
#[cfg(windows)]
mod uninstall_window;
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

/// Skia comes ready-made only for 64-bit processors.
const RENDERER: &str = if cfg!(target_pointer_width = "64") {
    "skia"
} else {
    "software"
};

/// The interface language's tag: the saved choice, else the best of the system's languages.
pub fn language(settings: &saganak_domain::settings::Settings) -> String {
    settings
        .language
        .clone()
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| system_language().code.to_owned())
}

pub fn system_language() -> &'static saganak_i18n::Language {
    saganak_i18n::tiers::for_system(sys_locale::get_locales())
}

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
    #[cfg(windows)]
    if os::uninstall::answer(&args) {
        return Ok(());
    }
    let data = saganak_ipc::data_dir();
    std::fs::create_dir_all(&data)?;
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
    #[cfg(windows)]
    free_hidden_windows();
    #[cfg(windows)]
    let launch = if args.iter().any(|a| a == os::explorer::SHARE) {
        let Some(files) = os::explorer::chosen() else {
            return Ok(());
        };
        Message::Share { files }
    } else {
        launch
    };
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let _guard = rt.enter();
    let pipe = saganak_ipc::pipe::name(&data);
    let Some(server) = saganak_ipc::pipe::claim(&pipe)? else {
        let reply = rt.block_on(saganak_ipc::pipe::send(&pipe, &launch))?;
        // An older copy still running doesn't know the message.
        let unknown = reply.error.as_deref() == Some("message");
        #[cfg(windows)]
        if unknown && matches!(launch, Message::Share { .. }) {
            ask_to_restart(&data);
        }
        if let (true, Message::Open { links }) = (unknown, launch) {
            let add = Message::Add(saganak_ipc::AddMessage::of_urls(links));
            rt.block_on(saganak_ipc::pipe::send(&pipe, &add))?;
        }
        return Ok(());
    };
    #[allow(unused_mut)]
    let mut servers = vec![(server, pipe)];
    #[cfg(windows)]
    if let Some(home) = saganak_ipc::place::home().filter(|home| *home != data) {
        // Both are answered: the browser's helper may be waiting at the old one.
        let pipe = saganak_ipc::pipe::name(&home);
        let Some(server) = saganak_ipc::pipe::claim(&pipe)? else {
            rt.block_on(saganak_ipc::pipe::send(&pipe, &launch))?;
            return Ok(());
        };
        servers.push((server, pipe));
    }
    #[cfg(windows)]
    let data = os::data::settle(data);
    log_panics(&data);
    if saganak_ipc::default_data_dir() && !os::firefox::registered(&data) {
        let _ = os::firefox::register(&data);
    }

    run(&data, launch, background, &rt, servers)
}

/// Opens the window and stays until the app is quit.
fn run(
    data: &std::path::Path,
    launch: Message,
    background: bool,
    rt: &tokio::runtime::Runtime,
    servers: Vec<(saganak_ipc::pipe::Server, String)>,
) -> Result<(), Box<dyn std::error::Error>> {
    let db = Arc::new(Database::open(data.join("saganak.db"))?);
    let _ = db.import_legacy_stats(&data.join("stats.db"));
    let _ = window_state::normal_density_once(&db);
    let settings = db.values().settings()?;
    let download_dir = match (&settings.storage_kind, &settings.storage_dir) {
        (StorageKind::Path, Some(dir)) => std::path::PathBuf::from(dir),
        _ => platform::default_download_dir(settings.hide_default_folder),
    };

    let (network, network_rx) = tokio::sync::watch::channel(NetworkState {
        connected: true,
        unmetered: true,
        kind: Some(NetType::Wired),
        public: false,
    });
    let _network_watch = os::network::watch(network);
    let unread = app::load_translations();
    if std::env::var_os("SAGANAK_PSEUDO").is_some() {
        saganak_i18n::own::show_missing(saganak_i18n::own::Missing::Pseudo);
    }
    let lang = language(&settings);
    saganak_i18n::set_language(&lang);
    let service = DownloadService::start(ServiceConfig {
        db: Arc::clone(&db),
        storage: Arc::new(PathStorage::new(download_dir).with_remover(os::trash::delete)),
        notifier: Arc::new(notifier::TrayNotifier::new(Arc::clone(&db))),
        platform: Arc::new(platform::DesktopPlatform::new(data.to_path_buf())),
        network: network_rx,
    })?;
    app::log_unread(service.logger(), unread);

    select_renderer();
    let window = AppWindow::new()?;
    locale::select(&lang);
    let default_dir = platform::default_download_dir(settings.hide_default_folder);
    app::desktop::use_mini_placement(window_state::Placement::load(Arc::clone(&db), window_state::MINI));
    window_state::install_widths(Arc::clone(&db));
    window_state::install_peer_columns(Arc::clone(&db));
    let presenter = app::Presenter::install(&window, service.clone(), rt.handle().clone(), default_dir);
    let placement = window_state::Placement::load(Arc::clone(&db), window_state::MAIN);
    placement.restore(window.window());
    hide_on_close(&window, placement.clone());
    app::window_places::use_placement(placement.clone());
    window_state::install_layout(&window, Arc::clone(&db));
    window_state::install_table(&window, &presenter, Arc::clone(&db));
    window_state::install_add_sizes(Arc::clone(&db));
    app::own_window::use_database(Arc::clone(&db));
    window_state::watch_main(&window);
    rt.spawn(async {
        capabilities::detect().await;
    });
    #[cfg(windows)]
    rt.spawn_blocking(os::explorer::follow_language);
    #[cfg(windows)]
    std::thread::spawn(os::shortcuts::mend);
    for (server, pipe) in servers {
        let pipe_service = service.clone();
        let pipe_rt = rt.handle().clone();
        rt.spawn(saganak_ipc::pipe::serve(server, pipe, move |message| {
            incoming::answer(&pipe_service, &pipe_rt, message)
        }));
    }
    if background || matches!(launch, Message::Share { .. }) {
        os::tray::look_for_host(10, || app::later(|p| p.show_without_tray()));
    } else {
        presenter.show_window();
    }
    if matches!(launch, Message::Open { .. } | Message::Share { .. }) {
        presenter.handle_message(launch);
    }
    slint::run_event_loop_until_quit()?;
    placement.remember(window.window());
    app::own_window::remember_all();
    presenter.finish_deletes_before_exit();
    os::power::stay_awake(false);
    os::tray::remove();
    rt.block_on(service.shutdown());
    Ok(())
}

fn select_renderer() {
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let _ = slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name(RENDERER.into())
            .select();
    }
}

/// Closing the window hides it to the tray (or quits without one), keeping its place for the next run.
fn hide_on_close(window: &AppWindow, placement: window_state::Placement) {
    let weak = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(w) = weak.upgrade() {
            placement.remember(w.window());
        }
        // Hidden here, a window that is destroyed would take the add window it owns with it.
        if app::close_to_tray() {
            app::later(|p| p.hide_window());
        } else {
            app::later(|p| p.quit_from_close());
        }
        slint::CloseRequestResponse::KeepWindowShown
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

/// Lets a hidden window go with the memory it is drawn with; Slint makes a new one when it is shown again.
#[cfg(windows)]
fn free_hidden_windows() {
    // SAFETY: called at the start of `main`, before the runtime or any other thread is started.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("SLINT_DESTROY_WINDOW_ON_HIDE", "1");
    }
}

/// Says why files picked in Explorer can't be sent now.
#[cfg(windows)]
fn ask_to_restart(data: &std::path::Path) {
    let settings = Database::open(data.join("saganak.db"))
        .ok()
        .and_then(|db| db.values().settings().ok())
        .unwrap_or_default();
    saganak_i18n::set_language(&language(&settings));
    rfd::MessageDialog::new()
        .set_title("Sağanak")
        .set_description(saganak_i18n::texts().get("send_restart", &[]))
        .show();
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
