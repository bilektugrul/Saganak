//! The Torrents and `BitTorrent` settings pages, and the `BitTorrent` group on the Connection page.

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{ContentLayout, PeerProtocol};
#[cfg(feature = "torrent")]
use saganak_torrent::status::{EngineStatus, StartError};

use slint::ComponentHandle;

use super::Presenter;
use crate::SettingsState;

const LAYOUTS: [ContentLayout; 3] = [
    ContentLayout::Original,
    ContentLayout::Subfolder,
    ContentLayout::NoSubfolder,
];
const PROTOCOLS: [PeerProtocol; 3] = [PeerProtocol::Tcp, PeerProtocol::TcpAndUtp, PeerProtocol::Utp];

fn index_of<T: PartialEq>(list: &[T], value: &T) -> i32 {
    list.iter()
        .position(|x| x == value)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(0)
}

pub fn fill(st: &SettingsState<'_>, s: &Settings) {
    st.set_torrent_enabled(s.torrent_enabled);
    st.set_torrent_start_now(s.torrent_start_now);
    st.set_torrent_layout(index_of(&LAYOUTS, &s.torrent_content_layout));
    st.set_torrent_custom_dir(s.torrent_dir.is_some());
    st.set_torrent_part(s.torrent_part_extension);
    st.set_torrent_preallocate(s.torrent_preallocate);
    st.set_torrent_dht(s.torrent_dht);
    st.set_torrent_lsd(s.torrent_lsd);
    st.set_torrent_lan(s.torrent_lan_peers);
    st.set_torrent_direct(s.torrent_allow_direct);
    let queue = s
        .torrent_queue
        .as_deref()
        .and_then(|name| s.queues.iter().position(|q| q.name == name))
        .map_or(0, |i| i32::try_from(i + 1).unwrap_or(0));
    st.set_torrent_queue(queue);
    st.set_torrent_max(i32::from(s.torrent_max_downloads));
    st.set_torrent_idle_stop(s.torrent_stop_engine_idle);
    st.set_torrent_ipv4(s.torrent_ipv4_only);
    st.set_torrent_checking(i32::from(s.torrent_max_checking));
    st.set_torrent_protocol(index_of(&PROTOCOLS, &s.torrent_protocol));
    st.set_torrent_incoming(s.torrent_incoming);
    st.set_torrent_port(
        if s.torrent_port == 0 {
            String::new()
        } else {
            s.torrent_port.to_string()
        }
        .into(),
    );
    st.set_torrent_upnp(s.torrent_upnp);
    st.set_torrent_peers(i32::from(s.torrent_max_peers_per_torrent));
}

pub fn set_bool(s: &mut Settings, key: &str, v: bool) -> bool {
    match key {
        "torrent-enabled" => s.torrent_enabled = v,
        "torrent-start-now" => s.torrent_start_now = v,
        "torrent-part" => s.torrent_part_extension = v,
        "torrent-preallocate" => s.torrent_preallocate = v,
        "torrent-dht" => s.torrent_dht = v,
        "torrent-lsd" => s.torrent_lsd = v,
        "torrent-lan" => s.torrent_lan_peers = v,
        "torrent-direct" => s.torrent_allow_direct = v,
        "torrent-idle-stop" => s.torrent_stop_engine_idle = v,
        "torrent-ipv4" => s.torrent_ipv4_only = v,
        "torrent-incoming" => s.torrent_incoming = v,
        "torrent-upnp" => s.torrent_upnp = v,
        _ => return false,
    }
    true
}

pub fn set_int(s: &mut Settings, key: &str, v: i32) -> bool {
    let at = |len: usize| usize::try_from(v).ok().filter(|i| *i < len);
    let clamped = |lo: i32, hi: i32| v.clamp(lo, hi);
    match key {
        "torrent-layout" => {
            s.torrent_content_layout = at(LAYOUTS.len()).map_or(ContentLayout::Subfolder, |i| LAYOUTS[i]);
        }
        "torrent-protocol" => s.torrent_protocol = at(PROTOCOLS.len()).map_or(PeerProtocol::Tcp, |i| PROTOCOLS[i]),
        "torrent-queue" => {
            s.torrent_queue = usize::try_from(v - 1)
                .ok()
                .and_then(|i| s.queues.get(i))
                .map(|q| q.name.clone());
        }
        "torrent-max" => s.torrent_max_downloads = u8::try_from(clamped(1, 20)).unwrap_or(3),
        "torrent-checking" => s.torrent_max_checking = u8::try_from(clamped(1, 4)).unwrap_or(1),
        "torrent-peers" => s.torrent_max_peers_per_torrent = u16::try_from(clamped(10, 500)).unwrap_or(100),
        _ => return false,
    }
    true
}

/// An empty or unusable port lets the system pick one.
pub fn set_port(s: &mut Settings, text: &str) {
    s.torrent_port = text.trim().parse::<u16>().ok().filter(|p| *p >= 1024).unwrap_or(0);
}

/// A port in the range few programs use, different each time.
pub fn random_port() -> u16 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    u16::try_from(20_000 + nanos % 40_000).unwrap_or(51_413)
}

pub fn reset_torrents(s: &mut Settings, d: &Settings) {
    s.torrent_enabled = d.torrent_enabled;
    s.torrent_start_now = d.torrent_start_now;
    s.torrent_content_layout = d.torrent_content_layout;
    s.torrent_dir.clone_from(&d.torrent_dir);
    s.torrent_part_extension = d.torrent_part_extension;
    s.torrent_preallocate = d.torrent_preallocate;
}

pub fn reset_bittorrent(s: &mut Settings, d: &Settings) {
    s.torrent_dht = d.torrent_dht;
    s.torrent_lsd = d.torrent_lsd;
    s.torrent_lan_peers = d.torrent_lan_peers;
    s.torrent_allow_direct = d.torrent_allow_direct;
    s.torrent_queue.clone_from(&d.torrent_queue);
    s.torrent_max_downloads = d.torrent_max_downloads;
    s.torrent_stop_engine_idle = d.torrent_stop_engine_idle;
    s.torrent_ipv4_only = d.torrent_ipv4_only;
    s.torrent_max_checking = d.torrent_max_checking;
    s.torrent_protocol = d.torrent_protocol;
}

/// The line under the port: whether the engine listens, where, and whether the router opened it.
#[cfg(feature = "torrent")]
pub fn engine_line(t: &saganak_i18n::Texts, status: Option<&EngineStatus>) -> String {
    match status {
        Some(EngineStatus {
            start_error: Some(StartError::PortBusy(port)),
            ..
        }) => t.get("torrent_port_busy", &[port]),
        Some(EngineStatus {
            running: true,
            listen: Some(addr),
            port_mapped,
            ..
        }) => {
            let key = if *port_mapped == Some(true) {
                "torrent_listening_mapped"
            } else {
                "torrent_listening"
            };
            t.get(key, &[&addr.port()])
        }
        _ => t.get("torrent_engine_idle", &[]),
    }
}

impl Presenter {
    pub(super) fn refresh_torrent_status(&self) {
        let Some(w) = self.window() else { return };
        let t = saganak_i18n::Texts::new(&crate::language(&self.settings.borrow()));
        let st = w.global::<SettingsState>();
        #[cfg(feature = "torrent")]
        {
            let status = self.service.torrent_status();
            st.set_torrent_engine(engine_line(&t, status.as_ref()).into());
            st.set_torrent_system_proxy(self.service.torrent_system_proxy());
        }
        #[cfg(not(feature = "torrent"))]
        st.set_torrent_engine(t.get("torrent_engine_idle", &[]).into());
    }

    pub(super) fn torrent_change_dir(&self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            let dir = dir.display().to_string();
            self.service.update_settings(|s| s.torrent_dir = Some(dir));
        }
    }

    pub(super) fn torrent_default_dir(&self) {
        self.service.update_settings(|s| s.torrent_dir = None);
    }

    pub(super) fn torrent_random_port(&self) {
        let port = random_port();
        self.service.update_settings(|s| s.torrent_port = port);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_stay_in_range_and_ports_below_1024_mean_any() {
        let mut s = Settings::default();
        assert!(set_int(&mut s, "torrent-max", 99));
        assert_eq!(s.torrent_max_downloads, 20);
        assert!(set_int(&mut s, "torrent-protocol", 1));
        assert_eq!(s.torrent_protocol, PeerProtocol::TcpAndUtp);
        assert!(set_int(&mut s, "torrent-layout", 9));
        assert_eq!(s.torrent_content_layout, ContentLayout::Subfolder);
        set_port(&mut s, "51413");
        assert_eq!(s.torrent_port, 51_413);
        set_port(&mut s, "80");
        assert_eq!(s.torrent_port, 0);
        assert!((20_000..60_000).contains(&random_port()));
        assert!(!set_bool(&mut s, "nothing", true));
    }
}
