//! The paired devices in the settings and the dialog that adds one, drawn without a screen.

use std::cell::RefCell;
use std::rc::Rc;

use saganak_service::{PairError, PairView};
use slint::platform::Key;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{pick, press, save, settle};
use crate::app::devices::show_pairing;
use crate::app::settings_page::cat;
use crate::{AppWindow, DeviceRow, DeviceStage, DevicesState, FoundRow};

fn found(address: &str, name: &str, phone: bool) -> FoundRow {
    FoundRow {
        address: address.into(),
        name: name.into(),
        phone,
    }
}

fn number(confirmed: bool) -> PairView {
    PairView::Number {
        name: "Pixel 9".into(),
        number: "482 913".into(),
        confirmed,
    }
}

pub(super) fn render(app: &AppWindow, window: &MinimalSoftwareWindow) {
    app.set_section(3);
    app.global::<crate::SettingsState>().set_category(cat::REMOTE);
    let st = app.global::<DevicesState>();
    st.set_name(pick("Ev bilgisayarı", "Home computer").into());
    let empty = save(window, "devices-empty.png", 1180, 760);
    let device = |id: &str, name: &str, phone, seen: &str| DeviceRow {
        id: id.into(),
        name: name.into(),
        phone,
        seen: seen.into(),
    };
    st.set_devices(ModelRc::new(VecModel::from(vec![
        device("a", "Pixel 9", true, "14:32"),
        device("b", pick("Dizüstü", "Laptop"), false, "16 Ara 09:10"),
    ])));
    st.set_findable(true);
    assert_ne!(empty, save(window, "devices.png", 1180, 760));

    st.set_stage(DeviceStage::Find);
    st.set_searching(true);
    save(window, "devices-searching.png", 1180, 760);
    st.set_searching(false);
    st.set_found(ModelRc::new(VecModel::from(vec![
        found("192.168.1.20:48733", "Pixel 9", true),
        found("192.168.1.31:48733", "", false),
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
    assert!(answers.borrow().is_empty(), "no key answers without going to a button");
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

    st.set_devices(ModelRc::default());
    st.set_findable(false);
    st.set_name("".into());
    app.global::<crate::SettingsState>().set_category(cat::GENERAL);
    app.set_section(0);
    settle(window, 50);
}
