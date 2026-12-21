//! Torrent screens drawn without a screen, beside the rest of the snapshots.

use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::{ComponentHandle, Global, Model};

use super::{save, settle};
use crate::app::settings_page::cat;
use crate::{AppWindow, SettingsState};

pub(super) fn render_all(app: &AppWindow, window: &MinimalSoftwareWindow) {
    render_settings(app, window);
}

fn render_settings(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let st = SettingsState::get(app);
    let s = saganak_domain::settings::Settings::default();
    crate::app::torrent_settings::fill(&st, &s);
    st.set_torrent_dir(r"C:\Users\User\Downloads\Sağanak".into());
    st.set_torrent_engine("Listening on port 51413 · opened on the router".into());
    st.set_torrent_system_proxy(true);
    app.set_section(3);
    st.set_category(cat::TORRENTS);
    save(window, "settings-torrents.png", 1180, 760);
    st.set_category(cat::BITTORRENT);
    save(window, "settings-bittorrent.png", 1180, 1100);
    st.set_torrent_protocol(1);
    save(window, "settings-bittorrent-utp.png", 1180, 1100);
    st.set_category(cat::CONNECTION);
    save(window, "settings-connection-torrent.png", 1180, 1100);
    check_dht_search(app, window);
    app.set_section(0);
    settle(window, 50);
}

fn check_dht_search(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let st = SettingsState::get(app);
    let entries: Vec<crate::SearchEntry> = app.global::<crate::SettingsIndex>().get_entries().iter().collect();
    let pages: Vec<slint::SharedString> = (0..cat::COUNT).map(|i| format!("Page {i}").into()).collect();
    let (found, _) = crate::app::settings_search::search("dht", &entries, &pages);
    assert!(
        found
            .first()
            .is_some_and(|e| e.category == cat::BITTORRENT && e.anchor == "bittorrent-dht"),
        "dht: {found:?}"
    );
    st.set_category(cat::GENERAL);
    settle(window, 50);
}
