//! The paired devices in the settings, and the dialog that pairs, renames and removes them.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use saganak_domain::download::DownloadId;
use saganak_domain::requests::{SentRequest, SentState};
use saganak_i18n::texts;
use saganak_service::{Device, DeviceKind, Found, PairError, PairView, RefusedRequest};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::requests::{RowTexts, when};
use super::undo::SnackAction;
use super::{Presenter, keep_rows, later};
use crate::adding::now_ms;
use crate::calendar::Names;
use crate::{
    AppWindow, DeviceRow, DeviceStage, DeviceSystem, DevicesState, FoundRow, MenuEntry, RequestsState, SentRow,
};

/// Whether the person has the page open, for the change under way below.
static FINDABLE: AtomicBool = AtomicBool::new(false);
/// Held while findability changes, so that quick changes end in the last one.
static CHANGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Counts the searches, so an earlier one adds nothing to the list of the next.
static SEARCH: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The device being renamed or removed.
    static PICKED: RefCell<String> = RefCell::default();
}

pub(super) fn system(kind: DeviceKind) -> DeviceSystem {
    match kind {
        DeviceKind::Computer => DeviceSystem::Computer,
        DeviceKind::Phone => DeviceSystem::Phone,
        DeviceKind::Windows => DeviceSystem::Windows,
        DeviceKind::Linux => DeviceSystem::Linux,
        DeviceKind::Mac => DeviceSystem::Mac,
    }
}

pub fn found_row(f: &Found) -> FoundRow {
    FoundRow {
        address: f.address.to_string().into(),
        name: f.name.clone().unwrap_or_default().into(),
        system: system(f.kind.unwrap_or_default()),
    }
}

/// The devices as entries of a menu that sends something to them; `prefix` begins their ids.
pub fn targets(devices: &[Device], prefix: &str) -> Vec<MenuEntry> {
    let icon = |kind| {
        let svg: &[u8] = match kind {
            DeviceKind::Computer => include_bytes!("../../ui/icons/devices-o.svg"),
            DeviceKind::Phone => include_bytes!("../../ui/icons/android-o.svg"),
            DeviceKind::Windows => include_bytes!("../../ui/icons/windows.svg"),
            DeviceKind::Linux => include_bytes!("../../ui/icons/linux.svg"),
            DeviceKind::Mac => include_bytes!("../../ui/icons/apple.svg"),
        };
        slint::Image::load_from_svg_data(svg).unwrap_or_default()
    };
    devices
        .iter()
        .map(|d| MenuEntry {
            id: format!("{prefix}{}", d.id).into(),
            text: d.name.as_str().into(),
            icon: icon(d.kind),
            ..MenuEntry::default()
        })
        .collect()
}

/// The same for files: a device that can't receive them is off, and the last entry asks for several devices.
pub fn file_targets(devices: &[Device]) -> Vec<MenuEntry> {
    let mut entries = targets(devices, "file:");
    for (entry, device) in entries.iter_mut().zip(devices) {
        entry.off = device.files == Some(false);
    }
    if devices.len() > 1 {
        entries.push(MenuEntry {
            separator: true,
            ..MenuEntry::default()
        });
        entries.push(MenuEntry {
            id: "file-several".into(),
            text: texts().get("send_several", &[]).into(),
            ..MenuEntry::default()
        });
    }
    entries
}

pub fn sent_row(s: &SentRequest, t: &RowTexts<'_>) -> SentRow {
    SentRow {
        id: i32::try_from(s.id).unwrap_or(-1),
        title: s.title.as_str().into(),
        device: s.device_name.as_str().into(),
        when: when(s.created_at, t.now, t.names, t.texts).into(),
        state: match s.state {
            SentState::Queued if s.tries == 0 => 0,
            SentState::Queued => 1,
            SentState::Delivered => 2,
            SentState::Accepted => 3,
            SentState::Rejected => 4,
            SentState::Expired => 5,
            SentState::Failed => 6,
            SentState::Done => 11,
            SentState::Stopped => 12,
        },
        error: s.error.as_deref().unwrap_or_default().into(),
    }
}

/// Shows how far a pairing is.
pub fn show_pairing(st: &DevicesState<'_>, view: PairView) {
    let pairing = matches!(
        st.get_stage(),
        DeviceStage::Waiting | DeviceStage::Number | DeviceStage::Done | DeviceStage::Failed
    );
    match view {
        PairView::Idle if pairing => st.set_stage(DeviceStage::None),
        PairView::Idle => {}
        PairView::Waiting => st.set_stage(DeviceStage::Waiting),
        PairView::Number {
            name,
            number,
            confirmed,
        } => {
            let digits: Vec<String> = number.chars().filter(char::is_ascii_digit).map(String::from).collect();
            st.set_other_name(name.into());
            st.set_number_spoken(digits.join(" ").into());
            st.set_number(number.into());
            st.set_confirmed(confirmed);
            st.set_stage(DeviceStage::Number);
        }
        PairView::Done { name } => {
            st.set_other_name(name.into());
            st.set_stage(DeviceStage::Done);
        }
        PairView::Failed(e) => {
            st.set_error(e.to_string().into());
            st.set_stage(DeviceStage::Failed);
        }
    }
}

impl Presenter {
    /// The person opened or left the page with the devices.
    pub(super) fn devices_page(&self, shown: bool) {
        if let Some(w) = self.settings_window().filter(|_| shown) {
            w.global::<DevicesState>().set_name(self.service.device_name().into());
        } else {
            self.save_device_name();
        }
        self.be_findable(shown);
    }

    /// Lets others find this device for a few minutes. Only an action of the person may turn it on: it also starts
    /// counting anew how many pairings others may try.
    pub(super) fn be_findable(&self, on: bool) {
        FINDABLE.store(on, Ordering::SeqCst);
        let service = self.service.clone();
        self.rt.spawn(async move {
            let _changing = CHANGING.lock().await;
            let on = FINDABLE.load(Ordering::SeqCst);
            let _ = service
                .set_findable(on, &crate::platform::device_name(), crate::version::name())
                .await;
            later(|p| p.show_remote_address());
        });
    }

    pub(super) fn save_device_name(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<DevicesState>();
        if st.get_name() != self.service.device_name().as_str() {
            self.service.set_device_name(&st.get_name());
            st.set_name(self.service.device_name().into());
        }
    }

    pub(super) fn devices_changed(&self) {
        let Some(main) = self.window() else { return };
        let names = Names::new(&texts());
        let now = now_ms();
        let devices = self.service.devices();
        let named = devices.iter().map(|d| (d.id.clone(), d.name.clone())).collect();
        if self.state.borrow().devices != named {
            self.state.borrow_mut().devices = named;
            self.refresh();
        }
        let st = main.global::<DevicesState>();
        st.set_targets(ModelRc::new(VecModel::from(targets(&devices, "send:"))));
        st.set_file_targets(ModelRc::new(VecModel::from(file_targets(&devices))));
        self.paint_send_box();
        self.repaint_add_window();
        self.paint_sent(&main, &names, now);
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<DevicesState>();
        let row = |d: &Device| DeviceRow {
            id: d.id.as_str().into(),
            name: d.name.as_str().into(),
            system: system(d.kind),
            seen: when(d.seen_at, now, &names, &texts()).into(),
        };
        let rows: Vec<DeviceRow> = devices.iter().map(row).collect();
        st.set_devices(ModelRc::new(VecModel::from(rows)));
        st.set_findable(self.service.findable());
        st.set_receiving(self.service.settings().receive_links);
        show_pairing(&st, self.service.pair_view());
    }

    fn paint_sent(&self, w: &AppWindow, names: &Names, now: i64) {
        let t = RowTexts {
            texts: &texts(),
            names,
            now,
        };
        let rows: Vec<SentRow> = self.service.sent().iter().map(|s| sent_row(s, &t)).collect();
        let st = w.global::<RequestsState>();
        keep_rows(&st.get_sent(), rows, |m| st.set_sent(m));
    }

    /// Devices that were off while this one asked may have answered meanwhile.
    pub(super) fn ask_for_answers(&self) {
        if self.window().is_some_and(|w| w.get_section() == 4) {
            self.devices_changed();
            self.service.refresh_sent();
        }
    }

    pub(super) fn send_downloads(&self, ids: &[DownloadId], target: &str) {
        let add = self.service.sendable(ids);
        let sent = self.service.send_to_device(target, add).map(|_| ());
        self.told_sent(target, sent);
    }

    /// Sends the files of finished downloads.
    pub(super) fn send_files_of(&self, ids: &[DownloadId], device: &str) {
        let (service, ids, device) = (self.service.clone(), ids.to_vec(), device.to_owned());
        self.rt.spawn_blocking(move || {
            let sent = service
                .shareable(&ids)
                .and_then(|files| service.send_files(&device, files));
            later(move |p| {
                let text = match sent {
                    Ok(_) => texts().get("req_sending", &[&p.device_named(&device)]),
                    Err(e) => p.refused_text(&device, &e),
                };
                p.snack(&text, SnackAction::None);
            });
        });
    }

    pub(super) fn device_named(&self, id: &str) -> String {
        let device = self.service.devices().into_iter().find(|d| d.id == id);
        device.map(|d| d.name).unwrap_or_default()
    }

    /// Sends what the add window shows; `target` is a menu entry's id.
    pub(super) fn send_form(&self, target: &str) {
        let device = target.strip_prefix("send:").unwrap_or(target);
        if let Some(sent) = self.adding.send_to(device) {
            self.told_sent(device, sent);
        }
    }

    fn told_sent(&self, device: &str, sent: Result<(), RefusedRequest>) {
        let key = match sent {
            Ok(()) => "req_sending",
            Err(RefusedRequest::Full) => "req_send_full",
            Err(_) => "req_send_failed",
        };
        let text = texts().get(key, &[&self.device_named(device)]);
        self.snack(&text, SnackAction::None);
    }

    pub(super) fn retry_sent(&self, id: i32) {
        self.service.retry_sent(i64::from(id));
    }

    pub(super) fn cancel_sent(&self, id: i32) {
        self.service.cancel_sent(i64::from(id));
    }

    pub(super) fn find_devices(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<DevicesState>();
        st.set_found(ModelRc::new(VecModel::<FoundRow>::default()));
        st.set_searching(true);
        st.set_no_network(false);
        st.set_address("".into());
        st.set_address_wrong(false);
        st.set_stage(DeviceStage::Find);
        let search = SEARCH.fetch_add(1, Ordering::Relaxed) + 1;
        let service = self.service.clone();
        self.rt.spawn(async move {
            let done = service
                .find_devices(|f| {
                    let row = found_row(&f);
                    later(move |p| p.device_found(search, row));
                })
                .await;
            later(move |p| {
                if let Some(w) = p.settings_window().filter(|_| SEARCH.load(Ordering::Relaxed) == search) {
                    let st = w.global::<DevicesState>();
                    st.set_searching(false);
                    st.set_no_network(done == Err(PairError::NoNetwork));
                }
            });
        });
    }

    fn device_found(&self, search: u64, row: FoundRow) {
        let Some(w) = self
            .settings_window()
            .filter(|_| SEARCH.load(Ordering::Relaxed) == search)
        else {
            return;
        };
        let st = w.global::<DevicesState>();
        let mut rows: Vec<FoundRow> = st.get_found().iter().collect();
        rows.push(row);
        rows.sort_by_key(|r| r.name.is_empty());
        st.set_found(ModelRc::new(VecModel::from(rows)));
    }

    pub(super) fn pair_device(&self, address: &str) {
        let service = self.service.clone();
        let address = address.to_owned();
        self.rt.spawn(async move {
            // What ends a pairing under way shows with its state; this is only for one that couldn't start.
            if let Err(e) = service.pair_with(&address).await {
                later(move |p| p.pairing_not_started(e));
            }
        });
    }

    fn pairing_not_started(&self, e: PairError) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<DevicesState>();
        if st.get_stage() != DeviceStage::Find {
            return;
        }
        if e == PairError::Address {
            st.set_address_wrong(true);
        } else {
            show_pairing(&st, PairView::Failed(e));
        }
    }

    pub(super) fn answer_pairing(&self, same: bool) {
        self.service.answer_pairing(same);
    }

    pub(super) fn close_device_dialog(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<DevicesState>();
        let stage = st.get_stage();
        st.set_stage(DeviceStage::None);
        SEARCH.fetch_add(1, Ordering::Relaxed);
        self.service.cancel_pairing();
        #[cfg(windows)]
        if stage == DeviceStage::Done {
            self.maybe_ask_device_firewall();
        }
        #[cfg(not(windows))]
        let _ = stage;
    }

    fn pick_device(&self, id: &str, stage: DeviceStage) {
        let Some(w) = self.settings_window() else { return };
        let Some(device) = self.service.devices().into_iter().find(|d| d.id == id) else {
            return;
        };
        PICKED.replace(id.to_owned());
        let st = w.global::<DevicesState>();
        st.set_new_name(device.name.as_str().into());
        st.set_other_name(device.name.into());
        st.set_stage(stage);
    }

    pub(super) fn rename_device(&self, id: &str) {
        self.pick_device(id, DeviceStage::Rename);
    }

    pub(super) fn remove_device(&self, id: &str) {
        self.pick_device(id, DeviceStage::Remove);
    }

    pub(super) fn device_renamed(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<DevicesState>();
        self.service.rename_device(&PICKED.take(), &st.get_new_name());
        st.set_stage(DeviceStage::None);
    }

    pub(super) fn device_removed(&self) {
        if let Some(w) = self.settings_window() {
            w.global::<DevicesState>().set_stage(DeviceStage::None);
        }
        let (service, id) = (self.service.clone(), PICKED.take());
        self.rt.spawn(async move { service.forget_device(&id).await });
    }
}
