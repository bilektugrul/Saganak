//! Torrent screens drawn without a screen, beside the rest of the snapshots.

use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::{ComponentHandle, Global, Model, ModelRc, VecModel};

use super::{open_add, open_dark, open_settings, save, settle};
use crate::app::settings_page::cat;
use crate::{AddState, AppWindow, SettingsState, SettingsWindow, ShareAskState, TorrentAddState, TorrentFileRow};

#[test]
fn renders_the_torrent_settings() {
    let _main = open_dark();
    let (window, w) = open_settings(saganak_domain::settings::ThemeMode::Dark, super::fill_settings);
    w.global::<SettingsState>().set_platform("Windows".into());
    render_settings(&w, &window);
}

#[test]
fn renders_the_torrent_form_and_question() {
    let (window, app) = open_dark();
    render_add();
    render_share_ask(&app, &window);
}

#[cfg(feature = "torrent")]
#[test]
fn renders_the_torrent_list() {
    let (window, app) = open_dark();
    render_list(&app, &window);
}

#[cfg(feature = "torrent")]
#[test]
fn renders_the_torrent_details() {
    let (window, app) = open_dark();
    render_detail(&app, &window);
}

#[cfg(feature = "torrent")]
fn render_detail(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use saganak_domain::download::Status;

    use crate::app::facts;
    use crate::{DetailState, LogRow, TorrentDetailState};

    let f = formats();
    let d = torrent(4, "Open Movie Pack", Status::Downloading, 8 << 30, 5 << 30);
    app.set_rows(ModelRc::new(VecModel::from(vec![crate::app::ui_row(
        &d, None, false, true, &f,
    )])));
    app.set_selected_id(4);
    let detail = DetailState::get(app);
    let place = r"C:\Users\User\Downloads\Sağanak";
    crate::app::details::fill(&detail, &d, None, &f, place);
    let (moving, flow) = figures();
    let cells = facts::of_torrent(&saganak_i18n::texts(), &d, Some(&moving), Some(flow), place, &f);
    crate::app::details::show_cells(&detail, cells);
    let t = TorrentDetailState::get(app);
    t.set_torrent(true);
    let log = |id, time: &str, message: &str| LogRow {
        id,
        time: time.into(),
        level: 1,
        category: 7,
        message: message.into(),
        ..LogRow::default()
    };
    detail.set_log_rows(ModelRc::new(VecModel::from(vec![
        log(4, "14:02:11", "Files checked · 5.0 GB of 8.0 GB already there"),
        log(3, "14:01:58", "Checking the torrent's files"),
        log(2, "14:01:57", "Torrent details received from peers in 12 s"),
        log(1, "14:01:45", "Torrent added · 7 files · 8.0 GB"),
    ])));
    crate::app::show_piece_bar(app, Some(&piece_map()));
    save(window, "detail-torrent-general.png", 1180, 760);
    app.set_details_height(560.0);
    save(window, "detail-torrent-general-tall.png", 1180, 760);
    check_order(
        app,
        &["fact_active", "fact_left", "fact_connections", "fact_downloaded"],
    );
    save(window, "detail-torrent-general-two.png", 900, 760);
    check_order(app, &["fact_active", "fact_left", "fact_downloaded", "fact_uploaded"]);
    app.set_details_height(236.0);
    t.set_tab(7);
    save(window, "detail-torrent-log.png", 1180, 760);
    detail.set_log_rows(ModelRc::default());
    render_files_tab(app, window);
    render_figure_tabs(app, window);
    t.set_tab(0);
    t.set_torrent(false);
    app.set_selected_id(-1);
}

#[cfg(feature = "torrent")]
fn piece_map() -> saganak_torrent::details::PieceMap {
    saganak_torrent::details::PieceMap {
        have: (0..150u8)
            .map(|i| if i < 90 { 0xff } else { i & 0x55 })
            .collect::<Vec<_>>()
            .into(),
        total: 1200,
        arriving: [721, 890, 1100].into(),
    }
}

/// The table is read row by row, also where its third column has moved below the others.
#[cfg(feature = "torrent")]
fn check_order(app: &AppWindow, first: &[&str]) {
    use slint::private_unstable_api::re_exports::{AccessibleRole, AccessibleStringProperty as Of};

    use super::spoken::{all, text};

    let texts = saganak_i18n::texts();
    let fields = all(app.window(), AccessibleRole::TextInput);
    let labels: Vec<String> = fields.iter().map(|f| text(f, Of::Label)).collect();
    let expected: Vec<String> = first.iter().map(|key| texts.get(key, &[])).collect();
    let at = labels.iter().position(|l| *l == expected[0]).unwrap();
    assert_eq!(labels[at..at + expected.len()], expected);
}

#[cfg(feature = "torrent")]
fn figures() -> (crate::app::facts::Moving, crate::app::facts::Flow) {
    use crate::app::facts::{Flow, Moving, Peers};
    let moving = Moving {
        peers: Some(Peers {
            connections: 41,
            seeds: 19,
            others: 19,
        }),
        peer_limit: 100,
        swarm_seeds: Some(212),
        swarm_leechers: Some(58),
        uploaded: 1 << 30,
        ratio: "0.20".into(),
        popularity: Some("0.41".into()),
        next_announce_ms: Some(27 * 60_000),
        session_down: 3 << 30,
        session_up: 400 << 20,
        wasted: 12 << 20,
        have: Some(750),
        created_by: Some("mktorrent 1.1".into()),
        ..Moving::default()
    };
    let flow = Flow {
        down: Some(12 << 20),
        up: 310 << 10,
        left: Some(256),
    };
    (moving, flow)
}

#[cfg(feature = "torrent")]
fn render_files_tab(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;

    let t = crate::TorrentDetailState::get(app);
    let with = |r: TorrentFileRow, progress: f32| TorrentFileRow { progress, ..r };
    let amounts = |r: TorrentFileRow, downloaded: &str, remaining: &str| TorrentFileRow {
        downloaded: downloaded.into(),
        remaining: remaining.into(),
        ..r
    };
    t.set_tab(1);
    t.set_files_known(true);
    t.set_file_summary(
        super::pick(
            "7 dosyadan 6 tanesi seçili · 18,1 GB",
            "6 of 7 files selected · 18.1 GB",
        )
        .into(),
    );
    t.set_file_rows(ModelRc::new(VecModel::from(vec![
        amounts(
            with(row(0, 0, "Open Movie Pack", "18.4 GB", true, 2, -1), 0.62),
            "11.4 GB",
            "6.9 GB",
        ),
        amounts(with(row(1, 1, "Extras", "1.2 GB", true, 2, 1), 0.4), "480 MB", "420 MB"),
        amounts(
            with(row(2, 2, "Behind the scenes.mkv", "900 MB", false, 1, 1), 0.53),
            "480 MB",
            "420 MB",
        ),
        with(row(3, 2, "Trailer.mp4", "300 MB", false, 0, 0), 0.0),
        TorrentFileRow {
            selected: true,
            focused: true,
            ..amounts(
                with(row(4, 1, "Big Buck Bunny 2160p.mkv", "9.1 GB", false, 1, 3), 1.0),
                "9.1 GB",
                "0 B",
            )
        },
        amounts(
            with(row(5, 1, "Sintel 2160p.mkv", "8.1 GB", false, 1, 1), 0.21),
            "1.8 GB",
            "6.3 GB",
        ),
    ])));
    save(window, "detail-torrent-files.png", 1180, 760);
    app.set_details_right(true);
    save(window, "detail-torrent-files-side.png", 1180, 760);
    app.set_details_right(false);
    save(window, "detail-torrent-files-wide.png", 1900, 1100);

    let keys = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(i32, bool)>::new()));
    let log = std::rc::Rc::clone(&keys);
    t.on_file_key(move |k, ctrl, _| log.borrow_mut().push((k, ctrl)));
    let clicked = std::rc::Rc::new(std::cell::Cell::new(-1));
    let at = std::rc::Rc::clone(&clicked);
    t.on_file_clicked(move |n, _, _| at.set(n));
    let (x, y) = (900.0, first_file_row(app, window));
    super::click(window, x, y + 56.0, 1);
    assert_eq!(clicked.get(), 2, "the third row");
    super::press(window, Key::DownArrow);
    super::chord(window, &[], " ");
    super::chord(window, &[Key::Control], "a");
    assert_eq!(*keys.borrow(), [(1, false), (6, false), (10, true)]);
    keys.borrow_mut().clear();
    for key in [
        Key::UpArrow,
        Key::PageUp,
        Key::PageDown,
        Key::Home,
        Key::End,
        Key::LeftArrow,
        Key::RightArrow,
        Key::Return,
        Key::F2,
    ] {
        super::press(window, key);
    }
    assert_eq!(
        *keys.borrow(),
        [0, 2, 3, 4, 5, 7, 8, 9, 11].map(|k| (k, false)),
        "the keys of the tree"
    );
    super::right_click(window, x, y + 28.0);
    save(window, "detail-torrent-files-menu.png", 1900, 1100);
    super::press(window, Key::Escape);

    let asked = std::rc::Rc::new(std::cell::Cell::new(-1));
    let seen = std::rc::Rc::clone(&asked);
    t.on_file_sort_by(move |column| seen.set(column));
    super::click(window, x, y - 28.0, 1);
    assert_eq!(asked.get(), 0, "the title over the names");
    t.set_file_sort(1);
    t.set_file_descending(true);
    save(window, "detail-torrent-files-sorted.png", 1180, 760);
    t.set_file_sort(0);
    t.set_file_descending(false);
    window.set_size(slint::PhysicalSize::new(1900, 1100));
    super::settle(window, 50);
    check_file_widths(app, window, y - 28.0);
}

/// The line before the sizes is dragged; it widens its column to the left, as the names take what is left.
#[cfg(feature = "torrent")]
fn check_file_widths(app: &AppWindow, window: &MinimalSoftwareWindow, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};

    let st = crate::ColumnWidths::get(app);
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = std::rc::Rc::clone(&log);
    st.on_resized(move |table, columns, column, width| {
        let before = usize::try_from(column).ok().and_then(|c| columns.row_data(c));
        let wider = width - before.map_or(0.0, |c| c.width);
        seen.borrow_mut().push(format!("{table} {column} {wider:.0}"));
    });
    let seen = std::rc::Rc::clone(&log);
    st.on_done(move || seen.borrow_mut().push("keep".into()));
    let seen = std::rc::Rc::clone(&log);
    st.on_reset(move |table, column| seen.borrow_mut().push(format!("{table} {column} reset")));
    let drag = |from: f32| {
        let at = |x: f32| slint::LogicalPosition::new(x, y);
        window.dispatch_event(WindowEvent::PointerMoved { position: at(from) });
        window.dispatch_event(WindowEvent::PointerPressed {
            position: at(from),
            button: PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerMoved {
            position: at(from - 30.0),
        });
        window.dispatch_event(WindowEvent::PointerReleased {
            position: at(from - 30.0),
            button: PointerEventButton::Left,
        });
        super::settle(window, 600);
    };
    // The names end somewhere in the middle; the first line after them is the one before the sizes.
    let line = (0..80u16).map(|i| 1100.0 + f32::from(i) * 6.0).find(|x| {
        drag(*x);
        !log.borrow().is_empty()
    });
    let line = line.expect("a line in the titles");
    assert_eq!(*log.borrow(), ["files 1 30", "keep"]);
    log.borrow_mut().clear();
    super::click(window, line, y, 2);
    super::click(window, line, y, 2);
    assert!(log.borrow().contains(&"files 1 reset".to_owned()), "{:?}", log.borrow());
    super::settle(window, 600);
    st.set_files(ModelRc::new(VecModel::from(vec![0.0, 160.0, 90.0, 0.0, 0.0, 140.0])));
    save(window, "detail-torrent-files-widths.png", 1900, 1100);
    st.set_files(ModelRc::default());
}

/// Clicks up the table at `x` until a title answers, and tells how far down that is.
#[cfg(feature = "torrent")]
fn title_line(window: &MinimalSoftwareWindow, x: f32, asked: &std::cell::Cell<i32>) -> f32 {
    let mut y = 730.0;
    while asked.get() < 0 && y > 410.0 {
        y -= 10.0;
        super::click(window, x, y, 2);
    }
    y
}

#[cfg(feature = "torrent")]
fn title_at(window: &MinimalSoftwareWindow, x: f32, asked: &std::cell::Cell<i32>) -> i32 {
    title_line(window, x, asked);
    asked.replace(-1)
}

#[cfg(feature = "torrent")]
fn render_trackers(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use crate::{SourceState, TorrentTabsState, TrackerItem};

    let t = crate::TorrentDetailState::get(app);
    let st = TorrentTabsState::get(app);
    let tracker = |url: &str, state: &str, tone, message: &str| TrackerItem {
        url: url.into(),
        tier: "Katman 1".into(),
        state: state.into(),
        tone,
        message: message.into(),
        seeds: if tone == 1 { "214" } else { "" }.into(),
        leechers: if tone == 1 { "38" } else { "" }.into(),
        ..TrackerItem::default()
    };
    st.set_trackers_known(true);
    st.set_trackers(ModelRc::new(VecModel::from(vec![
        tracker(
            "https://tracker.example.org/01…23/announce",
            "Çalışıyor · 4d önce",
            1,
            "",
        ),
        tracker(
            "http://old.example.net/announce",
            "Başarısız · 2d önce",
            2,
            "torrent not registered",
        ),
        tracker("udp://192.168.1.4:6969", "Kullanılmıyor: yerel adres", 3, ""),
    ])));
    let source = |name: &str, state: &str| SourceState {
        name: name.into(),
        state: state.into(),
    };
    st.set_other_sources(ModelRc::new(VecModel::from(vec![
        source("DHT", "Açık"),
        source("Eş değişimi (PeX)", "Açık"),
        source("Yerel eş keşfi", "Kapalı"),
    ])));
    t.set_tab(2);
    save(window, "detail-torrent-trackers.png", 1180, 760);
    let asked = std::rc::Rc::new(std::cell::Cell::new(-1));
    let seen = std::rc::Rc::clone(&asked);
    st.on_sort_trackers(move |column| seen.set(column));
    assert_eq!(title_at(window, 1127.0, &asked), 3, "the trackers' leechers");
}

/// The focused table tells which of its rows is chosen, and the row says what it shows.
#[cfg(feature = "torrent")]
fn check_spoken_peers(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::private_unstable_api::re_exports::{AccessibleRole, AccessibleStringProperty as Of};

    use super::spoken::{all, text};

    let st = crate::TorrentTabsState::get(app);
    st.set_peer_row(1);
    settle(window, 50);
    let tables = all(app.window(), AccessibleRole::List);
    assert!(tables.iter().any(|t| text(t, Of::DelegateFocus) == "1"));
    let rows = all(app.window(), AccessibleRole::ListItem);
    let row = |addr: &str| rows.iter().find(|r| text(r, Of::Label) == addr).unwrap();
    let second = row("[2001:db8:85a3::8a2e:370:7334]:51413");
    assert_eq!(
        (text(second, Of::ItemIndex), text(second, Of::ItemSelected)),
        ("1".into(), "true".into())
    );
    assert!(text(second, Of::Description).contains("TCP, "));
    let first = text(row("203.0.113.5:6881"), Of::Description);
    assert!(
        first.starts_with("Türkiye, ") && first.contains("qBittorrent 5.1.0") && first.contains("2.4 MB/s"),
        "{first}"
    );
    st.set_peer_row(-1);
}

/// A right click on a title offers the columns; without their names the countries are told by the flags.
#[cfg(feature = "torrent")]
fn check_peer_columns(app: &AppWindow, window: &MinimalSoftwareWindow, titles: f32) {
    use slint::platform::Key;

    let st = crate::TorrentTabsState::get(app);
    let picked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = std::rc::Rc::clone(&picked);
    let weak = app.as_weak();
    let s = super::desktop(saganak_domain::settings::ThemeMode::Dark);
    st.on_peer_columns_asked(move |titles, asked| {
        log.borrow_mut().push(format!("asked {asked}"));
        crate::app::peer_columns::fill_menu(&weak.unwrap(), &s, &titles, asked);
    });
    let log = std::rc::Rc::clone(&picked);
    st.on_peer_column_picked(move |id| log.borrow_mut().push(id.into()));
    super::right_click(window, 500.0, titles);
    save(window, "menu-peer-columns.png", 1180, 760);
    super::press(window, Key::DownArrow);
    super::press(window, Key::Return);
    assert_eq!(*picked.borrow(), ["asked 1", "earlier:1"]);

    let places = st.get_peer_places();
    st.set_peer_places(ModelRc::from([1, -1, 2, 3, 4, 5, 6, 7, 8, 0]));
    st.set_peer_country_names(false);
    settle(window, 50);
    super::hover(window, 232.0, titles + 28.0);
    save(window, "detail-torrent-peers-flags.png", 1180, 760);
    st.set_peer_places(places);
    st.set_peer_country_names(true);
}

#[cfg(feature = "torrent")]
fn render_figure_tabs(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use saganak_net::countries::Country;

    use crate::{PeerItem, TorrentTabsState};

    render_trackers(app, window);
    let t = crate::TorrentDetailState::get(app);
    let st = TorrentTabsState::get(app);

    let peer = |addr: &str, client: &str, incoming, (code, country): (&str, &str)| PeerItem {
        addr: addr.into(),
        client: client.into(),
        kind: "TCP".into(),
        encrypted: incoming,
        incoming,
        selected: incoming,
        pieces: "184".into(),
        down: "2.4 MB/s".into(),
        up: "0 B/s".into(),
        downloaded: "184 MB".into(),
        uploaded: "12.0 MB".into(),
        country: country.into(),
        flag: Country::from_code(code).map_or(0, |c| c.index().into()),
    };
    st.set_peers_line("38 eş bağlı".into());
    st.set_peers(ModelRc::new(VecModel::from(vec![
        peer("203.0.113.5:6881", "qBittorrent 5.1.0", false, ("TR", "Türkiye")),
        peer(
            "[2001:db8:85a3::8a2e:370:7334]:51413",
            "Transmission 4.0.6",
            true,
            ("US", "Amerika Birleşik Devletleri"),
        ),
        peer("198.51.100.23:49160", "", false, ("", "")),
    ])));
    t.set_tab(3);
    st.set_peers_sort(5);
    st.set_peers_descending(true);
    save(window, "detail-torrent-peers.png", 1180, 760);
    let asked = std::rc::Rc::new(std::cell::Cell::new(-1));
    let seen = std::rc::Rc::clone(&asked);
    st.on_sort_peers(move |column| seen.set(column));
    assert_eq!(title_at(window, 1127.0, &asked), 8, "what the peers were sent");
    assert_eq!(title_at(window, 266.0, &asked), 9, "the countries come first");
    let places = st.get_peer_places();
    st.set_peer_places(ModelRc::from([0, 1, 2, 3, 4, 5, 6, 7, 8, -1]));
    st.set_peer_first(0);
    settle(window, 50);
    assert_eq!(title_at(window, 266.0, &asked), 0, "without them the addresses do");
    st.set_peer_places(places);
    st.set_peer_first(9);
    settle(window, 50);
    let titles = title_line(window, 500.0, &asked);
    asked.set(-1);
    check_peer_columns(app, window, titles);
    check_spoken_peers(app, window);

    st.set_pieces_line("1200 parçadan 840 tanesi · her biri 1.0 MB".into());
    t.set_tab(4);
    for (name, width, height) in [
        ("detail-torrent-pieces-wide.png", 1900, 1100),
        ("detail-torrent-pieces.png", 1180, 760),
    ] {
        window.set_size(slint::PhysicalSize::new(width, height));
        super::render(window, width, height);
        crate::app::show_piece_map(app, &piece_map());
        let (wide, room) = (st.get_pieces_width(), st.get_pieces_room_width());
        assert!(room > 0.0 && wide > room - 14.0 && wide <= room, "{wide} of {room} px");
        save(window, name, width, height);
    }

    st.set_uploaded("3.00 GB".into());
    st.set_ratio("0.37".into());
    st.set_seeding_time("2sa 14dk".into());
    st.set_time_left("9sa 5dk".into());
    st.set_choice(2);
    st.set_limit_ratio("1.50".into());
    t.set_tab(5);
    save(window, "detail-torrent-sharing.png", 1180, 760);

    st.set_down_path("M 0 1.05 L 1 0.6 L 2 0.4 L 3 0.05 L 4 0.2".into());
    st.set_up_path("M 0 1.05 L 1 0.95 L 2 0.9 L 3 0.92 L 4 0.8".into());
    st.set_speed_points(5);
    st.set_down_now("5.1 MB/s".into());
    st.set_up_now("1.2 MB/s".into());
    st.set_speed_top("En yüksek 6.0 MB/s".into());
    t.set_tab(6);
    save(window, "detail-torrent-speed.png", 1180, 760);
    render_dialogs(app, window);
    render_menu(app, window);
    check_sharing_menu(app, window);
}

/// A shared torrent's file is there already, so its menu opens it.
#[cfg(feature = "torrent")]
fn check_sharing_menu(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let d = torrent(
        4,
        "Open Movie Pack",
        saganak_domain::download::Status::Seeding,
        8 << 30,
        8 << 30,
    );
    let row = crate::app::ui_row(&d, None, false, false, &formats());
    app.set_rows(ModelRc::new(VecModel::from(vec![row])));
    settle(window, 50);
    let picked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = std::rc::Rc::clone(&picked);
    app.on_row_menu(move |_, action| log.borrow_mut().push(action.into()));
    let y = super::row_at(0);
    for entry in [0.0, 1.0] {
        super::right_click(window, 300.0, y);
        super::click(window, 340.0, y + 4.0 + 28.0 * entry + 14.0, 1);
    }
    assert_eq!(*picked.borrow(), ["open", "folder"]);
    app.on_row_menu(|_, _| {});
}

#[cfg(feature = "torrent")]
fn render_dialogs(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use crate::{TorrentDialogState, TorrentTabsState};

    let st = TorrentTabsState::get(app);
    let dialog = TorrentDialogState::get(app);
    dialog.set_text("https://tracker.example.org/0123456789abcdef0123/announce".into());
    dialog.set_kind(1);
    save(window, "torrent-dialog-trackers.png", 1180, 800);
    dialog.set_detail("203.0.113.5:6881".into());
    dialog.set_kind(5);
    save(window, "torrent-dialog-ban.png", 1180, 800);
    super::press(window, slint::platform::Key::Escape);
    assert_eq!(dialog.get_kind(), 0, "Esc closes it");
    dialog.set_detail("Open Movie Pack\nSintel".into());
    dialog.set_kind(6);
    save(window, "torrent-dialog-recheck.png", 1180, 800);
    dialog.set_text(r"D:\Films".into());
    dialog.set_kind(8);
    save(window, "torrent-dialog-move.png", 1180, 800);
    dialog.set_text("Sintel".into());
    dialog.set_message("There is already something named Sintel".into());
    dialog.set_kind(7);
    save(window, "torrent-dialog-rename.png", 1180, 800);
    dialog.set_message("".into());
    dialog.set_kind(0);
    st.set_dialog_title("Open Movie Pack".into());
    st.set_dialog(true);
    save(window, "torrent-dialog-limits.png", 1180, 1000);
    save(window, "torrent-dialog-limits-low.png", 1180, 560);
    super::press(window, slint::platform::Key::Escape);
    assert!(!st.get_dialog(), "Esc closes the limits");
    app.set_delete_spared("Open Movie Pack/Sintel 2160p.mkv".into());
    app.invoke_open_delete(1, 1);
    save(window, "torrent-dialog-delete.png", 1180, 800);
    app.set_delete_count(0);
    app.set_delete_spared("".into());
}

#[cfg(feature = "torrent")]
fn render_menu(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use saganak_service::{Device, DeviceKind};

    let picked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = std::rc::Rc::clone(&picked);
    app.on_row_menu(move |_, action| log.borrow_mut().push(action.into()));
    window.set_size(slint::PhysicalSize::new(1180, 800));
    settle(window, 50);
    let y = super::row_at(0);
    super::right_click(window, 300.0, y);
    save(window, "menu-torrent.png", 1180, 800);
    // The fourth entry opens the torrent's own menu beside it.
    let entry = |n: f32| y + 4.0 + 28.0 * n + 14.0;
    super::click(window, 340.0, entry(3.0), 1);
    settle(window, 50);
    save(window, "menu-torrent-more.png", 1180, 800);
    super::click(window, 600.0, entry(3.0), 1);
    settle(window, 50);
    assert_eq!(*picked.borrow(), ["t-force"]);

    let devices = crate::DevicesState::get(app);
    let device = |id: &str, name: &str, kind| Device {
        id: id.into(),
        name: name.into(),
        kind,
        address: None,
        seen_at: 0,
        renamed: false,
        files: None,
    };
    let targets = crate::app::devices::targets(
        &[
            device("a", "Pixel 9", DeviceKind::Phone),
            device("b", "Salon", DeviceKind::Windows),
        ],
        "send:",
    );
    devices.set_targets(ModelRc::new(VecModel::from(targets)));
    super::right_click(window, 300.0, y);
    super::hover(window, 340.0, entry(4.0));
    save(window, "menu-send.png", 1180, 800);
    // Crossing another entry on the way keeps the submenu open.
    window.dispatch_event(slint::platform::WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(500.0, entry(5.0)),
    });
    settle(window, 50);
    super::click(window, 600.0, entry(5.0), 1);
    settle(window, 50);
    assert_eq!(*picked.borrow(), ["t-force", "send:b"]);
    super::right_click(window, 300.0, y);
    super::hover(window, 340.0, entry(4.0));
    super::hover(window, 340.0, entry(1.0));
    super::click(window, 600.0, entry(4.0), 1);
    settle(window, 50);
    assert_eq!(
        picked.borrow().len(),
        2,
        "the submenu closed when the mouse rested elsewhere"
    );
    // Too little room on the right.
    super::right_click(window, 614.0, y);
    super::hover(window, 640.0, entry(4.0));
    save(window, "menu-send-left.png", 1180, 800);
    super::click(window, 500.0, entry(4.0), 1);
    settle(window, 50);
    assert_eq!(*picked.borrow(), ["t-force", "send:b", "send:a"]);
    devices.set_targets(slint::ModelRc::default());
    app.on_row_menu(|_, _| {});
}

/// The middle of the first file row, found by clicking down the pane.
#[cfg(feature = "torrent")]
fn first_file_row(app: &AppWindow, window: &MinimalSoftwareWindow) -> f32 {
    let t = crate::TorrentDetailState::get(app);
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let mark = std::rc::Rc::clone(&hit);
    t.on_file_menu(move |n| mark.set(n == 0));
    let found = (30..110u16).map(|i| f32::from(i) * 10.0).find(|y| {
        super::right_click(window, 900.0, *y);
        super::press(window, slint::platform::Key::Escape);
        hit.get()
    });
    found.expect("the file list is on screen") + 5.0
}

#[cfg(feature = "torrent")]
fn formats() -> crate::list::Formats<'static> {
    crate::list::Formats {
        decimal: '.',
        bits: false,
        units: saganak_domain::format::DurationUnits {
            day: "d",
            hour: "h",
            minute: "m",
            second: "s",
        },
    }
}

fn render_share_ask(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let st = app.global::<ShareAskState>();
    let names = [
        "ubuntu-26.04-desktop-amd64.iso",
        "debian-13.2.0-amd64-DVD-1.iso",
        "Big Buck Bunny",
    ];
    st.set_names(ModelRc::new(VecModel::from(names.map(Into::into).to_vec())));
    st.set_count(4);
    st.set_more(1);
    st.set_ratio("1,00".into());
    st.set_time("1g".into());
    let answers = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = std::rc::Rc::clone(&answers);
    st.on_answer(move |i| log.borrow_mut().push(i));
    st.set_open(true);
    settle(window, 50);
    super::press(window, slint::platform::Key::Return);
    assert!(answers.borrow().is_empty(), "an Enter as it opens is no answer");
    settle(window, 1000);
    save(window, "torrent-share-ask.png", 900, 700);
    super::press(window, slint::platform::Key::DownArrow);
    super::press(window, slint::platform::Key::Return);
    assert_eq!(*answers.borrow(), [1]);
    st.set_open(false);
    app.set_firewall_ask(true);
    save(window, "torrent-firewall-ask.png", 900, 600);
    app.set_firewall_ask(false);
    app.set_links_ask(true);
    save(window, "torrent-links-ask.png", 900, 600);
    app.set_links_ask(false);
}

#[cfg(feature = "torrent")]
fn torrent(
    id: i64,
    name: &str,
    status: saganak_domain::download::Status,
    total: u64,
    done: u64,
) -> saganak_domain::download::Download {
    use saganak_domain::torrent::{InfoHash, TorrentSpec};

    let mut d = super::item(id, name, status, total, done);
    d.torrent = Some(TorrentSpec {
        hash: Some(InfoHash::v1([u8::try_from(id).unwrap_or(0); 20])),
        name: name.into(),
        pieces: 1200,
        piece_length: 1 << 20,
        files: 7,
        ..TorrentSpec::default()
    });
    d
}

#[cfg(feature = "torrent")]
fn live(down: u64, up: u64, peers: u32) -> saganak_service::torrent::TorrentLive {
    saganak_service::torrent::TorrentLive {
        down,
        up,
        uploaded: 3 << 30,
        ratio_percent: 142,
        peers,
        seeds: peers / 2,
        buckets: Some(
            (0..64u8)
                .map(|i| {
                    if i < 40 {
                        255
                    } else if i < 48 {
                        120
                    } else {
                        0
                    }
                })
                .collect::<Vec<_>>()
                .into(),
        ),
        stalled: false,
        waiting: None,
        checking: None,
        pause_after_check: false,
        seed_eta: None,
    }
}

#[cfg(feature = "torrent")]
fn render_list(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use std::sync::Arc;

    use saganak_domain::download::Status;
    use saganak_domain::torrent::WaitReason;
    use saganak_service::torrent::TorrentLive;

    let f = formats();
    let rows = [
        (
            torrent(1, "Getting the file list", Status::Metadata, 0, 0),
            live(0, 0, 12),
        ),
        (
            torrent(2, "Checking files", Status::Checking, 8 << 30, 0),
            TorrentLive {
                checking: Some(437),
                ..live(0, 0, 0)
            },
        ),
        (
            torrent(3, "Waiting to check", Status::Checking, 8 << 30, 0),
            live(0, 0, 0),
        ),
        (
            torrent(4, "Downloading", Status::Downloading, 8 << 30, 5 << 30),
            live(6 << 20, 300 << 10, 38),
        ),
        (
            torrent(5, "Stalled", Status::Downloading, 8 << 30, 2 << 30),
            TorrentLive {
                stalled: true,
                ..live(0, 0, 3)
            },
        ),
        (
            torrent(6, "Waiting for the proxy", Status::WaitingNetwork, 8 << 30, 1 << 30),
            TorrentLive {
                waiting: Some(WaitReason::ProxyMissing),
                ..live(0, 0, 0)
            },
        ),
        (
            torrent(7, "Sharing", Status::Seeding, 8 << 30, 8 << 30),
            live(0, 120 << 10, 9),
        ),
        (
            torrent(8, "Completed", Status::Completed, 8 << 30, 8 << 30),
            live(0, 0, 0),
        ),
    ];
    let ui: Vec<crate::DownloadRow> = rows
        .iter()
        .map(|(d, l)| {
            let mut row = crate::app::ui_row(d, None, false, false, &f);
            crate::torrent_row::fill(&mut row, d, Some(&Arc::new(l.clone())), &f);
            row
        })
        .collect();
    app.set_rows(ModelRc::new(VecModel::from(ui)));
    save(window, "list-torrent-states.png", 1180, 1000);
    render_list_extras(app, window);
}

#[cfg(feature = "torrent")]
fn render_list_extras(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use std::sync::Arc;

    use saganak_domain::download::Status;
    use saganak_domain::settings::{ListColumn, ListDensity, Settings, ThemeMode};
    use saganak_domain::torrent::{LimitHit, SeedStop};

    use crate::SideFilter;
    use crate::list::columns::{self, Facts};

    let f = formats();
    let stops = [
        None,
        Some(SeedStop::Limit(LimitHit::Ratio)),
        Some(SeedStop::Metered),
        Some(SeedStop::Waiting),
        Some(SeedStop::FilesChanged),
    ];
    let wanted = [
        ListColumn::Size,
        ListColumn::Speed,
        ListColumn::TimeLeft,
        ListColumn::Upload,
        ListColumn::Peers,
        ListColumn::RatioLimit,
        ListColumn::Tracker,
        ListColumn::LastSeenComplete,
    ];
    let shown: Vec<_> = columns::chosen(&wanted).collect();
    let hosts = vec!["tracker.opentrackr.org".to_owned()];
    let rows: Vec<crate::DownloadRow> = (1..)
        .zip(stops)
        .map(|(id, stop)| {
            let status = if stop.is_none() {
                Status::Seeding
            } else {
                Status::Completed
            };
            let mut d = torrent(id, "Open Movie Pack", status, 8 << 30, 8 << 30);
            d.torrent.as_mut().unwrap().seed_stop = stop;
            let live = live(0, 120 << 10, 9);
            let mut row = crate::app::ui_row(&d, None, false, false, &f);
            crate::torrent_row::fill(&mut row, &d, Some(&Arc::new(live.clone())), &f);
            row.share_stop = crate::torrent_row::stop_index(&d);
            row.ratio_limit = "1.00".into();
            let facts = Facts {
                live: Some(&live),
                hosts: Some(&hosts),
                ..Facts::default()
            };
            let texts: Vec<slint::SharedString> = shown
                .iter()
                .map(|c| columns::text(c.0, &d, &facts, &f).into())
                .collect();
            row.extras = ModelRc::new(VecModel::from(texts));
            row
        })
        .collect();
    app.set_rows(ModelRc::new(VecModel::from(rows)));
    let side = |list: &[(&str, &str, i32)]| {
        let rows: Vec<SideFilter> = list
            .iter()
            .map(|(key, text, count)| SideFilter {
                key: (*key).into(),
                text: (*text).into(),
                count: *count,
            })
            .collect();
        ModelRc::new(VecModel::from(rows))
    };
    app.set_torrent_filters(side(&[("all", "Bütün torrentler", 5), ("sharing", "Paylaşılıyor", 1)]));
    app.set_tracker_filters(side(&[("host:t", "tracker.opentrackr.org", 5)]));
    app.set_torrent_filter("sharing".into());
    app.set_status_count("5 indirme".into());
    app.set_status_sharing("1 paylaşılıyor".into());
    app.set_status_up("120 KB/s".into());
    app.set_engine_line("Port 51413 · gelen bağlantı yok · DHT 212 · 80,0 GB boş".into());
    app.set_external_ip("Dış IP: 203.0.113.107".into());
    app.set_external_ips("Dış IP: 203.0.113.107, 2001:db8:85a3:1234:8a2e:9abc:370f:7334".into());
    save(window, "sidebar-torrent-filters.png", 2400, 900);
    save(window, "sidebar-torrent-filters-low.png", 2400, 560);
    let normal = super::desktop(ThemeMode::Dark);
    super::dress(
        app,
        &Settings {
            density: ListDensity::Compact,
            list_columns: wanted.to_vec(),
            ..normal.clone()
        },
    );
    app.set_engine_line("51413 portu kullanımda; torrentler başlayamıyor".into());
    app.set_engine_warns(true);
    save(window, "list-torrent-columns.png", 2400, 900);
    app.set_quit_sharing(3);
    save(window, "torrent-dialog-quit.png", 1180, 800);
    app.set_quit_sharing(0);
    super::dress(app, &normal);
    app.set_torrent_filters(ModelRc::default());
    app.set_tracker_filters(ModelRc::default());
    app.set_torrent_filter("".into());
    app.set_engine_line("".into());
    app.set_engine_warns(false);
    save_addresses(app, window);
}

/// Both addresses in a window with room for them, and the first one beside the engine's line.
#[cfg(feature = "torrent")]
fn save_addresses(app: &AppWindow, window: &MinimalSoftwareWindow) {
    save(window, "status-bar-addresses.png", 1180, 600);
    app.set_engine_line("Port 51413 · DHT 212 · 80,0 GB boş".into());
    save(window, "status-bar-address.png", 1180, 600);
    app.set_engine_line("".into());
    app.set_external_ip("".into());
    app.set_external_ips("".into());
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
        progress: -1.0,
        ..TorrentFileRow::default()
    }
}

fn render_add() {
    let (window, add) = open_add(saganak_domain::settings::ThemeMode::Dark);
    let window = &window;
    let a = AddState::get(&add);
    let t = TorrentAddState::get(&add);
    a.set_text("magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a&dn=Open+Movie+Pack".into());
    a.set_link_count(1);
    a.set_torrent_mode(true);
    a.set_location(r"C:\Users\User\Downloads\Sağanak".into());
    t.set_phase(1);
    t.set_lookup_line("34 s · 3 trackers · 212 DHT nodes · 0 peers seen".into());
    t.set_lookup_hint("No peer has reached Sağanak yet; opening the port on the router may help.".into());
    save(window, "torrent-add-lookup.png", 960, 620);
    t.set_lookup_hint("".into());
    t.set_phase(2);
    t.set_name("Open Movie Pack".into());
    t.set_facts("18.4 GB · 7 files · c12fe1c06bba".into());
    t.set_info_size("18.4 GB".into());
    t.set_info_free("212 GB".into());
    t.set_info_files("7".into());
    t.set_info_hash("c12fe1c06bba254a9dc9f519b335aa7c1367a88a".into());
    t.set_info_date("16 Ara 2026".into());
    t.set_info_comment("Blender open movies in 4K".into());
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
    save(window, "torrent-add-tree.png", 960, 620);
    let keys = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = std::rc::Rc::clone(&keys);
    t.on_file_key(move |key, _, _| log.borrow_mut().push(key));
    super::tab_until(window, slint::platform::Key::DownArrow, || !keys.borrow().is_empty());
    super::press(window, slint::platform::Key::Space);
    assert_eq!(*keys.borrow(), [1, 6], "the arrows and Space reach the files");
    t.set_long_paths(true);
    t.set_can_shorten(true);
    t.set_apart(true);
    t.set_apart_dir(r"D:\Unfinished".into());
    save(window, "torrent-add-longpath.png", 960, 620);
    t.set_long_paths(false);
    a.set_queue_place("1 / 4".into());
    a.set_waiting_torrents(3);
    save(window, "torrent-add-queue.png", 960, 620);
    t.set_error("Not enough free space: 18.1 GB needed, 2.0 GB free".into());
    t.set_no_room(true);
    save(window, "torrent-add-errors.png", 960, 620);
    t.set_no_room(false);
    t.set_error("This torrent is already in the list".into());
    t.set_duplicate(1);
    save(window, "torrent-add-duplicate.png", 960, 620);
    t.set_error("".into());
    t.set_duplicate(0);
    save(window, "torrent-add-small.png", 520, 420);
}

fn render_settings(w: &SettingsWindow, window: &MinimalSoftwareWindow) {
    let st = SettingsState::get(w);
    let s = saganak_domain::settings::Settings {
        torrent_incomplete_dir: Some(r"D:\Unfinished".into()),
        ..Default::default()
    };
    crate::app::torrent_settings::fill(&st, &s, ',');
    st.set_torrent_dir(r"C:\Users\User\Downloads\Sağanak".into());
    st.set_torrent_engine("Listening on port 51413 · opened on the router".into());
    st.set_torrent_system_proxy(true);
    st.set_category(cat::TORRENTS);
    save(window, "settings-torrents.png", 1000, 2600);
    st.set_category(cat::BITTORRENT);
    st.set_torrent_banned([slint::SharedString::from("203.0.113.5")].as_slice().into());
    save(window, "settings-bittorrent.png", 1000, 3600);
    let plain = st.get_torrent_network();
    st.set_torrent_network(crate::TorrentNetwork {
        anonymous: true,
        announce_ip: "1.2.3".into(),
        announce_ip_wrong: true,
        public_trackers: true,
        public_url: "https://lists.example/trackers.txt".into(),
        extra_trackers: "udp://tracker.example:1337/announce\nhttps://other.example/announce".into(),
        filter_path: r"C:\Users\User\Documents\ipfilter.dat".into(),
        filter_url: "https://lists.example/blocklist.gz".into(),
        ..plain.clone()
    });
    st.set_torrent_lists(crate::TorrentLists {
        filter_set: true,
        filter_line: "214000 address ranges, read on 26.12.2026 · 12 connections blocked".into(),
        filter_error: "The list couldn't be read: HTTP 404. The one read before is still used.".into(),
        filter_busy: false,
        trackers_set: true,
        trackers_line: "20 trackers, read on 27.12.2026".into(),
        trackers_error: slint::SharedString::new(),
        trackers_busy: true,
    });
    save(window, "settings-bittorrent-lists.png", 1000, 2200);
    st.set_torrent_lists(crate::TorrentLists::default());
    st.set_torrent_network(plain.clone());
    st.set_torrent_encryption(1);
    st.set_torrent_sequential(true);
    save(window, "settings-bittorrent-encryption.png", 1000, 1300);
    st.set_category(cat::CONNECTION);
    st.set_firewall_rule(1);
    let adapters = ["Any adapter", "Ethernet", "WireGuard"].map(slint::SharedString::from);
    st.set_torrent_adapters(adapters.as_slice().into());
    st.set_torrent_network(crate::TorrentNetwork {
        adapter: 2,
        knows_public: true,
        ..plain
    });
    save(window, "settings-connection-torrent.png", 1000, 1500);
    check_dht_search(w);
}

fn check_dht_search(w: &SettingsWindow) {
    let entries: Vec<crate::SearchEntry> = w.global::<crate::SettingsIndex>().get_entries().iter().collect();
    let pages: Vec<slint::SharedString> = (0..cat::COUNT).map(|i| format!("Page {i}").into()).collect();
    let (found, _) = crate::app::settings_search::search("dht", &entries, &pages);
    assert!(
        found
            .first()
            .is_some_and(|e| e.category == cat::BITTORRENT && e.anchor == "bittorrent-dht"),
        "dht: {found:?}"
    );
}
