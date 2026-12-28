//! The paired devices in the settings and the dialog that adds one, drawn without a screen.

use std::cell::RefCell;
use std::rc::Rc;

use saganak_domain::requests::{SentRequest, SentState};
use saganak_service::{Device, DeviceKind, PairError, PairView};
use slint::platform::Key;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{click, pick, press, save, settle};
use crate::app::devices::{sent_row, show_pairing, targets};
use crate::app::requests::RowTexts;
use crate::app::settings_page::cat;
use crate::calendar::Names;
use crate::{AppWindow, DeviceRow, DeviceStage, DeviceSystem, DevicesState, FoundRow, RequestsState};

fn found(address: &str, name: &str, system: DeviceSystem) -> FoundRow {
    FoundRow {
        address: address.into(),
        name: name.into(),
        system,
    }
}

fn number(confirmed: bool) -> PairView {
    PairView::Number {
        name: "Pixel 9".into(),
        number: "482 913".into(),
        confirmed,
    }
}

/// The add window asks where to send, also with a single paired device.
fn check_send_menu(app: &AppWindow, window: &MinimalSoftwareWindow, phone: Device) {
    let add = app.global::<crate::AddState>();
    app.global::<DevicesState>()
        .set_targets(ModelRc::new(VecModel::from(targets(&[phone]))));
    let sent = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&sent);
    add.on_send(move |id| log.borrow_mut().push(id.into()));
    add.set_probe_state(0);
    add.set_video_link(false);
    add.set_link_count(1);
    app.global::<crate::AddState>().set_adding(true);
    settle(window, 400);
    click(window, 762.0, 533.0, 1);
    save(window, "add-send-menu.png", 1180, 760);
    assert!(sent.borrow().is_empty(), "sent without asking");
    click(window, 740.0, 495.0, 1);
    assert_eq!(*sent.borrow(), ["send:a"]);
    app.global::<crate::AddState>().set_adding(false);
    add.set_link_count(0);
    settle(window, 400);
}

fn render_sending(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let device = |id: &str, name: &str, kind| Device {
        id: id.into(),
        name: name.into(),
        kind,
        address: None,
        seen_at: 0,
        renamed: false,
    };
    check_send_menu(app, window, device("a", "Pixel 9", DeviceKind::Phone));
    let targets = targets(&[
        device("a", "Pixel 9", DeviceKind::Phone),
        device("b", pick("Dizüstü", "Laptop"), DeviceKind::Windows),
        device("c", pick("Sunucu", "Server"), DeviceKind::Linux),
        device("d", "MacBook", DeviceKind::Mac),
    ]);
    app.global::<DevicesState>()
        .set_targets(ModelRc::new(VecModel::from(targets)));
    app.global::<crate::AddState>().set_adding(true);
    save(window, "add-send.png", 1180, 760);
    app.global::<crate::AddState>().set_adding(false);

    let texts = saganak_i18n::Texts::new("tr");
    let names = Names::new(&texts);
    let t = RowTexts {
        texts: &texts,
        names: &names,
        now: 0,
    };
    let sent = |id, title: &str, state, tries, error: Option<&str>| {
        let request = SentRequest {
            id,
            uid: id.to_string(),
            device_id: "a".into(),
            device_name: "Pixel 9".into(),
            created_at: 0,
            title: title.into(),
            items: 1,
            state,
            tries,
            next_try: None,
            error: error.map(str::to_owned),
        };
        sent_row(&request, &t)
    };
    let requests = app.global::<RequestsState>();
    requests.set_sent(ModelRc::new(VecModel::from(vec![
        sent(1, "ubuntu-26.10-desktop-amd64.iso", SentState::Queued, 2, None),
        sent(2, "clip.mp4", SentState::Delivered, 0, None),
        sent(3, "photo.zip", SentState::Accepted, 0, None),
        sent(4, "notes.pdf", SentState::Failed, 0, Some("unpaired")),
    ])));
    app.set_section(4);
    save(window, "requests-sent.png", 1180, 760);
    requests.set_sent(ModelRc::default());
    app.global::<DevicesState>().set_targets(ModelRc::default());
}

pub(super) fn render(app: &AppWindow, window: &MinimalSoftwareWindow) {
    app.set_section(3);
    app.global::<crate::SettingsState>().set_category(cat::REMOTE);
    let st = app.global::<DevicesState>();
    st.set_name(pick("Ev bilgisayarı", "Home computer").into());
    let empty = save(window, "devices-empty.png", 1180, 760);
    let device = |id: &str, name: &str, system, seen: &str| DeviceRow {
        id: id.into(),
        name: name.into(),
        system,
        seen: seen.into(),
    };
    st.set_devices(ModelRc::new(VecModel::from(vec![
        device("a", "Pixel 9", DeviceSystem::Phone, "14:32"),
        device("b", pick("Dizüstü", "Laptop"), DeviceSystem::Windows, "16 Ara 09:10"),
        device("c", pick("Sunucu", "Server"), DeviceSystem::Linux, "12 Ara 21:45"),
        device("d", "MacBook", DeviceSystem::Mac, "3 Ara 18:02"),
    ])));
    st.set_findable(true);
    assert_ne!(empty, save(window, "devices.png", 1180, 760));

    st.set_stage(DeviceStage::Find);
    st.set_searching(true);
    save(window, "devices-searching.png", 1180, 760);
    st.set_searching(false);
    st.set_found(ModelRc::new(VecModel::from(vec![
        found("192.168.1.20:48733", "Pixel 9", DeviceSystem::Phone),
        found("192.168.1.31:48733", "", DeviceSystem::Computer),
    ])));
    save(window, "devices-find.png", 1180, 760);

    show_pairing(app, number(false));
    save(window, "devices-number.png", 1180, 760);
    save(window, "devices-number-narrow.png", 720, 560);
    let answers = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&answers);
    st.on_answer(move |same| log.borrow_mut().push(same));
    press(window, Key::Return);
    press(window, Key::Space);
    assert_eq!(answers.borrow().len(), 0, "no key answers without going to a button");
    press(window, Key::Tab);
    press(window, Key::Return);
    assert_eq!(*answers.borrow(), [false], "the first button is that they differ");
    show_pairing(app, number(true));
    save(window, "devices-confirmed.png", 1180, 760);
    show_pairing(app, PairView::Failed(PairError::Closed));
    save(window, "devices-failed.png", 1180, 760);
    show_pairing(app, PairView::Done { name: "Pixel 9".into() });
    save(window, "devices-done.png", 1180, 760);
    show_pairing(app, PairView::Idle);
    assert_eq!(st.get_stage(), DeviceStage::None);
    render_sending(app, window);

    st.set_devices(ModelRc::default());
    st.set_findable(false);
    st.set_name("".into());
    app.global::<crate::SettingsState>().set_category(cat::GENERAL);
    app.set_section(0);
    settle(window, 50);
}
