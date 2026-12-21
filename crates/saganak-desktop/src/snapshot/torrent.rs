//! Torrent screens drawn without a screen, beside the rest of the snapshots.

use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::{ComponentHandle, Global, Model, ModelRc, VecModel};

use super::{save, settle};
use crate::app::settings_page::cat;
use crate::{AddState, AppWindow, SettingsState, TorrentAddState, TorrentFileRow};

pub(super) fn render_all(app: &AppWindow, window: &MinimalSoftwareWindow) {
    render_settings(app, window);
    render_add(app, window);
}

fn row(node: i32, depth: i32, name: &str, size: &str, folder: bool, check: i32, priority: i32) -> TorrentFileRow {
    TorrentFileRow {
        node,
        depth,
        name: name.into(),
        size: size.into(),
        folder,
        expanded: true,
        check,
        priority,
    }
}

fn render_add(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let a = AddState::get(app);
    let t = TorrentAddState::get(app);
    app.set_section(0);
    a.set_text("magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a&dn=Open+Movie+Pack".into());
    a.set_link_count(1);
    a.set_torrent_mode(true);
    a.set_location(r"C:\Users\User\Downloads\Sağanak".into());
    app.set_adding(true);
    t.set_phase(1);
    t.set_lookup_line("34 s · 3 trackers · 212 DHT nodes · 0 peers seen".into());
    t.set_lookup_hint("No peer has reached Sağanak yet; opening the port on the router may help.".into());
    save(window, "torrent-add-lookup.png", 1180, 760);
    t.set_lookup_hint("".into());
    t.set_phase(2);
    t.set_name("Open Movie Pack".into());
    t.set_facts("18.4 GB · 7 files · c12fe1c06bba".into());
    t.set_rows(ModelRc::new(VecModel::from(vec![
        row(0, 0, "Extras", "1.2 GB", true, 2, -1),
        row(1, 1, "Behind the scenes.mkv", "900 MB", false, 1, 1),
        row(2, 1, "Trailer.mp4", "300 MB", false, 0, 0),
        row(3, 0, "Subtitles", "2 MB", true, 1, 2),
        row(4, 1, "en.srt", "1 MB", false, 1, 2),
        row(5, 0, "Big Buck Bunny 2160p.mkv", "9.1 GB", false, 1, 3),
        row(6, 0, "Sintel 2160p.mkv", "8.1 GB", false, 1, 1),
    ])));
    t.set_selection("6 of 7 files selected · 18.1 GB · 212 GB free".into());
    t.set_root_name("Open Movie Pack".into());
    t.set_goes_to(r"C:\Users\User\Downloads\Sağanak\Open Movie Pack".into());
    t.set_recent(ModelRc::new(VecModel::from(vec![slint::SharedString::from(
        r"D:\Movies",
    )])));
    save(window, "torrent-add-tree.png", 1180, 900);
    t.set_warning("Some paths are longer than Windows allows and may fail to save; shorter names help.".into());
    save(window, "torrent-add-longpath.png", 1180, 900);
    t.set_warning("".into());
    t.set_error("Not enough free space: 18.1 GB needed, 2.0 GB free".into());
    t.set_no_room(true);
    save(window, "torrent-add-errors.png", 1180, 900);
    t.set_no_room(false);
    t.set_error("This torrent is already in the list".into());
    t.set_duplicate(1);
    save(window, "torrent-add-duplicate.png", 1180, 900);
    t.set_error("".into());
    t.set_duplicate(0);
    save(window, "torrent-add-small.png", 760, 520);
    a.set_torrent_mode(false);
    app.set_adding(false);
    settle(window, 50);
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
