//! The Torrents and `BitTorrent` settings pages, and the `BitTorrent` group on the Connection page.

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{
    ContentLayout, Encryption, LimitAction, PeerProtocol, SessionFrom, ShareAfter, TorrentProxy,
};
#[cfg(feature = "torrent")]
use saganak_service::torrent::PortMapping;
#[cfg(feature = "torrent")]
use saganak_torrent::status::{EngineStatus, StartError};

use slint::ComponentHandle;

use super::pick::{Ask, pick};
use super::{Presenter, torrent_network};
use crate::{SettingsState, TorrentMore};

const LAYOUTS: [ContentLayout; 3] = [
    ContentLayout::Original,
    ContentLayout::Subfolder,
    ContentLayout::NoSubfolder,
];
const PROTOCOLS: [PeerProtocol; 3] = [PeerProtocol::Tcp, PeerProtocol::TcpAndUtp, PeerProtocol::Utp];
const ENCRYPTIONS: [Encryption; 3] = [Encryption::Prefer, Encryption::Require, Encryption::Off];

const SHARING: [ShareAfter; 3] = [ShareAfter::Ask, ShareAfter::Always, ShareAfter::Never];
const ENDINGS: [LimitAction; 3] = [
    LimitAction::StopSeeding,
    LimitAction::Remove,
    LimitAction::RemoveWithFiles,
];
const PROXIES: [TorrentProxy; 4] = [
    TorrentProxy::IfSocks,
    TorrentProxy::Required,
    TorrentProxy::TrackersOnly,
    TorrentProxy::Never,
];
const SESSIONS: [SessionFrom; 2] = [SessionFrom::Opened, SessionFrom::Started];

fn index_of<T: PartialEq>(list: &[T], value: &T) -> i32 {
    list.iter()
        .position(|x| x == value)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(0)
}

pub fn fill(st: &SettingsState<'_>, s: &Settings, decimal: char) {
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
    st.set_torrent_encryption(index_of(&ENCRYPTIONS, &s.torrent_encryption));
    st.set_torrent_sequential(s.torrent_sequential);
    st.set_torrent_first_last(s.torrent_first_last);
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
    st.set_torrent_more(more(s, decimal));
    torrent_network::fill(st, s);
}

/// "1.5" or "1,5" as a percentage.
pub(super) fn ratio_from(text: &str) -> Option<u32> {
    let text = text.trim().replace(',', ".");
    if text.is_empty() {
        return None;
    }
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let digits: String = part.chars().chain("00".chars()).take(2).collect();
    let whole: u32 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    whole.checked_mul(100)?.checked_add(digits.parse().ok()?)
}

pub(super) fn ratio_shown(percent: u32, decimal: char) -> String {
    format!("{}{decimal}{:02}", percent / 100, percent % 100)
}

fn number(n: Option<u64>) -> slint::SharedString {
    n.filter(|n| *n > 0).map_or_else(String::new, |n| n.to_string()).into()
}

fn more(s: &Settings, decimal: char) -> TorrentMore {
    let limits = &s.torrent_share_limits;
    let int = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
    TorrentMore {
        recheck: s.torrent_recheck_on_finish,
        share_all: limits.match_all,
        awake: s.torrent_prevent_sleep,
        notify_added: s.torrent_notify_added,
        notify_done: s.torrent_notify_seed_done,
        notify_errors: s.torrent_notify_errors,
        links_as_files: s.torrent_links_as_files,
        leave_magnets: s.torrent_leave_magnets,
        ignore_slow: s.torrent_ignore_slow,
        upload_auto: s.torrent_upload_limit.is_none(),
        validate_https: s.torrent_validate_https,
        history_len: i32::from(s.torrent_save_history_len),
        share_after: index_of(&SHARING, &s.torrent_share_after),
        share_then: index_of(&ENDINGS, &limits.action),
        metered_upload: int(s.torrent_metered_upload_kib.max(16)),
        max_seeds: i32::from(s.torrent_max_seeds),
        max_active: i32::from(s.torrent_max_active),
        slow_down: int(s.torrent_slow_down_kib),
        slow_up: int(s.torrent_slow_up_kib),
        slow_secs: int(s.torrent_slow_secs),
        proxy: index_of(&PROXIES, &s.torrent_proxy),
        session_from: index_of(&SESSIONS, &s.torrent_session_from),
        peer_countries: s.torrent_peer_countries,
        peer_country_names: s.torrent_peer_country_names,
        share_ratio: limits
            .ratio_percent
            .map_or_else(String::new, |p| ratio_shown(p, decimal))
            .into(),
        share_time: number(limits.seeding_minutes.map(u64::from)),
        share_idle: number(limits.inactive_minutes.map(u64::from)),
        incomplete_dir: s.torrent_incomplete_dir.as_deref().unwrap_or_default().into(),
        excluded: s.torrent_excluded_names.join("\n").into(),
        download_limit: number(Some(s.torrent_download_limit / 1024)),
        upload_limit: number(s.torrent_upload_limit.map(|n| n / 1024)),
    }
}

/// Typed values; anything that isn't a number means no limit.
pub fn set_text(s: &mut Settings, key: &str, text: &str) -> bool {
    let number = text.trim().parse::<u32>().ok().filter(|n| *n > 0);
    let bytes = u64::from(number.unwrap_or(0)) * 1024;
    match key {
        "torrent-share-ratio" => s.torrent_share_limits.ratio_percent = ratio_from(text),
        "torrent-share-time" => s.torrent_share_limits.seeding_minutes = number,
        "torrent-share-idle" => s.torrent_share_limits.inactive_minutes = number,
        "torrent-download-limit" => s.torrent_download_limit = bytes,
        "torrent-upload-limit" => s.torrent_upload_limit = Some(bytes),
        "torrent-port" => set_port(s, text),
        "torrent-excluded" => {
            let names = text.lines().map(str::trim).filter(|l| !l.is_empty());
            s.torrent_excluded_names = names.map(str::to_owned).collect();
        }
        _ => return torrent_network::set_text(s, key, text),
    }
    true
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
        "torrent-recheck" => s.torrent_recheck_on_finish = v,
        "torrent-share-all" => s.torrent_share_limits.match_all = v,
        "torrent-awake" => s.torrent_prevent_sleep = v,
        "torrent-notify-added" => s.torrent_notify_added = v,
        "torrent-notify-done" => s.torrent_notify_seed_done = v,
        "torrent-notify-errors" => s.torrent_notify_errors = v,
        "torrent-links-as-files" => s.torrent_links_as_files = v,
        "torrent-peer-countries" => s.torrent_peer_countries = v,
        "torrent-peer-country-names" => s.torrent_peer_country_names = v,
        "torrent-leave-magnets" => s.torrent_leave_magnets = v,
        "torrent-ignore-slow" => s.torrent_ignore_slow = v,
        "torrent-upload-auto" => s.torrent_upload_limit = if v { None } else { Some(0) },
        "torrent-sequential" => s.torrent_sequential = v,
        "torrent-first-last" => s.torrent_first_last = v,
        "torrent-validate-https" => s.torrent_validate_https = v,
        _ => return torrent_network::set_bool(s, key, v),
    }
    true
}

pub fn set_int(s: &mut Settings, key: &str, v: i32) -> bool {
    let at = |len: usize| usize::try_from(v).ok().filter(|i| *i < len);
    let clamped = |lo: i32, hi: i32| v.clamp(lo, hi);
    let within = |lo: i32, hi: i32| v.clamp(lo, hi).unsigned_abs();
    let small = |hi: i32| u8::try_from(v.clamp(0, hi)).unwrap_or(0);
    match key {
        "torrent-layout" => {
            s.torrent_content_layout = at(LAYOUTS.len()).map_or(ContentLayout::Subfolder, |i| LAYOUTS[i]);
        }
        "torrent-protocol" => s.torrent_protocol = at(PROTOCOLS.len()).map_or_default(|i| PROTOCOLS[i]),
        "torrent-encryption" => s.torrent_encryption = at(ENCRYPTIONS.len()).map_or_default(|i| ENCRYPTIONS[i]),
        "torrent-queue" => {
            s.torrent_queue = usize::try_from(v - 1)
                .ok()
                .and_then(|i| s.queues.get(i))
                .map(|q| q.name.clone());
        }
        "torrent-max" => s.torrent_max_downloads = u8::try_from(clamped(1, 20)).unwrap_or(3),
        "torrent-checking" => s.torrent_max_checking = u8::try_from(clamped(1, 4)).unwrap_or(1),
        "torrent-history-len" => s.torrent_save_history_len = small(20),
        "torrent-share-after" => s.torrent_share_after = at(SHARING.len()).map_or(ShareAfter::Ask, |i| SHARING[i]),
        "torrent-share-then" => {
            s.torrent_share_limits.action = at(ENDINGS.len()).map_or(LimitAction::StopSeeding, |i| ENDINGS[i]);
        }
        "torrent-metered-upload" => s.torrent_metered_upload_kib = within(16, 256),
        "torrent-max-seeds" => s.torrent_max_seeds = small(50),
        "torrent-max-active" => s.torrent_max_active = small(50),
        "torrent-slow-down" => s.torrent_slow_down_kib = within(1, 100),
        "torrent-slow-up" => s.torrent_slow_up_kib = within(1, 100),
        "torrent-slow-secs" => s.torrent_slow_secs = within(10, 600),
        "torrent-proxy" => s.torrent_proxy = at(PROXIES.len()).map_or(TorrentProxy::IfSocks, |i| PROXIES[i]),
        "torrent-session-from" => {
            s.torrent_session_from = at(SESSIONS.len()).map_or(SessionFrom::Opened, |i| SESSIONS[i]);
        }
        "torrent-peers" => s.torrent_max_peers_per_torrent = u16::try_from(clamped(10, 500)).unwrap_or(200),
        _ => return torrent_network::set_int(s, key, v),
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
    u16::try_from(20_000 + nanos % 12_768).unwrap_or(51_413)
}

pub fn reset_torrents(s: &mut Settings, d: &Settings) {
    s.torrent_enabled = d.torrent_enabled;
    s.torrent_start_now = d.torrent_start_now;
    s.torrent_content_layout = d.torrent_content_layout;
    s.torrent_excluded_names.clone_from(&d.torrent_excluded_names);
    s.torrent_dir.clone_from(&d.torrent_dir);
    s.torrent_incomplete_dir.clone_from(&d.torrent_incomplete_dir);
    s.torrent_part_extension = d.torrent_part_extension;
    s.torrent_preallocate = d.torrent_preallocate;
    s.torrent_save_history_len = d.torrent_save_history_len;
    s.torrent_recheck_on_finish = d.torrent_recheck_on_finish;
    s.torrent_share_after = d.torrent_share_after;
    s.torrent_share_limits = d.torrent_share_limits;
    s.torrent_prevent_sleep = d.torrent_prevent_sleep;
    s.torrent_notify_added = d.torrent_notify_added;
    s.torrent_notify_seed_done = d.torrent_notify_seed_done;
    s.torrent_notify_errors = d.torrent_notify_errors;
    s.torrent_links_as_files = d.torrent_links_as_files;
    s.torrent_leave_magnets = d.torrent_leave_magnets;
    s.torrent_session_from = d.torrent_session_from;
    s.torrent_peer_countries = d.torrent_peer_countries;
    s.torrent_peer_country_names = d.torrent_peer_country_names;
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
    s.torrent_encryption = d.torrent_encryption;
    s.torrent_sequential = d.torrent_sequential;
    s.torrent_first_last = d.torrent_first_last;
    s.torrent_max_seeds = d.torrent_max_seeds;
    s.torrent_max_active = d.torrent_max_active;
    s.torrent_ignore_slow = d.torrent_ignore_slow;
    s.torrent_slow_down_kib = d.torrent_slow_down_kib;
    s.torrent_slow_up_kib = d.torrent_slow_up_kib;
    s.torrent_slow_secs = d.torrent_slow_secs;
    s.torrent_download_limit = d.torrent_download_limit;
    s.torrent_upload_limit = d.torrent_upload_limit;
    s.torrent_validate_https = d.torrent_validate_https;
    torrent_network::reset_bittorrent(s, d);
}

/// The line under the port: whether the engine listens, where, and whether the router opened it.
#[cfg(feature = "torrent")]
pub fn engine_line(t: &saganak_i18n::Texts, status: Option<&EngineStatus>, mapping: PortMapping) -> String {
    match status {
        Some(EngineStatus {
            start_error: Some(StartError::PortBusy(port)),
            ..
        }) => t.get("torrent_port_busy", &[port]),
        Some(EngineStatus {
            running: true,
            listen: Some(addr),
            ..
        }) => {
            let key = match mapping {
                PortMapping::Open => "torrent_listening_mapped",
                PortMapping::Failed => "torrent_listening_unmapped",
                PortMapping::PublicNetwork => "torrent_listening_public",
                PortMapping::Off | PortMapping::Trying => "torrent_listening",
            };
            t.get(key, &[&addr.port()])
        }
        _ => t.get("torrent_engine_idle", &[]),
    }
}

impl Presenter {
    pub(super) fn refresh_torrent_status(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        #[cfg(feature = "torrent")]
        {
            self.refresh_torrent_network();
            let (ours, taken) = super::system_facts::links();
            st.set_torrent_links(ours);
            st.set_torrent_links_taken(taken);
            st.set_torrent_system_proxy(self.service.torrent_system_proxy());
            let banned: Vec<slint::SharedString> = self
                .service
                .banned_peers()
                .iter()
                .map(|ip| ip.to_string().into())
                .collect();
            st.set_torrent_banned(slint::ModelRc::from(banned.as_slice()));
        }
        #[cfg(not(feature = "torrent"))]
        st.set_torrent_engine(saganak_i18n::texts().get("torrent_engine_idle", &[]).into());
    }

    #[cfg_attr(not(feature = "torrent"), allow(clippy::unused_self))]
    pub(super) fn torrent_unban(&self, ip: &str) {
        #[cfg(not(feature = "torrent"))]
        let _ = ip;
        #[cfg(feature = "torrent")]
        if let Ok(ip) = ip.parse() {
            self.service.unban_peers(&[ip]);
            self.refresh_torrent_status();
        }
    }

    /// After the first torrent, once.
    #[cfg(feature = "torrent")]
    pub fn maybe_ask_torrent_links(&self) {
        let Some(w) = self.window().filter(|_| !cfg!(target_os = "macos")) else {
            return;
        };
        if !crate::os::associations::enabled() && self.service.links_question() {
            w.set_links_ask(true);
        }
    }

    #[cfg(feature = "torrent")]
    pub(super) fn set_torrent_links(&self, on: bool) {
        use crate::os::associations;
        let done = associations::set(on).is_ok();
        let taken = on && done && associations::taken();
        if taken {
            associations::open_system_settings();
        }
        if let Some(w) = self.window() {
            w.set_links_ask(false);
        }
        let (ours, _) = super::system_facts::read_links_again();
        self.with_settings(|st| {
            st.set_torrent_links(ours);
            st.set_torrent_links_taken(taken);
        });
    }

    pub(super) fn torrent_change_dir(&self) {
        let Some(w) = self.settings_window() else { return };
        pick(w.window(), rfd::AsyncFileDialog::new(), Ask::Folder, |p, dir| {
            let dir = dir.display().to_string();
            p.service.update_settings(|s| s.torrent_dir = Some(dir));
        });
    }

    pub(super) fn torrent_default_dir(&self) {
        self.service.update_settings(|s| s.torrent_dir = None);
    }

    pub(super) fn torrent_incomplete_dir(&self, choose: bool) {
        if !choose {
            self.service.update_settings(|s| s.torrent_incomplete_dir = None);
            return;
        }
        let Some(w) = self.settings_window() else { return };
        pick(w.window(), rfd::AsyncFileDialog::new(), Ask::Folder, |p, dir| {
            let dir = dir.display().to_string();
            p.service.update_settings(|s| s.torrent_incomplete_dir = Some(dir));
        });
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
        assert!(set_int(&mut s, "torrent-protocol", 2));
        assert_eq!(s.torrent_protocol, PeerProtocol::Utp);
        assert!(set_int(&mut s, "torrent-encryption", 1));
        assert_eq!(s.torrent_encryption, Encryption::Require);
        assert!(set_int(&mut s, "torrent-encryption", 3));
        assert_eq!(s.torrent_encryption, Encryption::Prefer);
        assert!(set_int(&mut s, "torrent-layout", 9));
        assert_eq!(s.torrent_content_layout, ContentLayout::Subfolder);
        set_port(&mut s, "51413");
        assert_eq!(s.torrent_port, 51_413);
        set_port(&mut s, "80");
        assert_eq!(s.torrent_port, 0);
        assert!((20_000..32_768).contains(&random_port()));
        assert!(!set_bool(&mut s, "nothing", true));
    }

    #[test]
    fn a_session_counts_from_what_was_picked() {
        let mut s = Settings::default();
        assert_eq!(more(&s, '.').session_from, 0);
        assert!(set_int(&mut s, "torrent-session-from", 1));
        assert_eq!(s.torrent_session_from, SessionFrom::Started);
        assert_eq!(more(&s, '.').session_from, 1);
        reset_torrents(&mut s, &Settings::default());
        assert_eq!(s.torrent_session_from, SessionFrom::Opened);
    }

    #[test]
    fn countries_of_peers_can_be_turned_off() {
        let mut s = Settings::default();
        assert!(more(&s, '.').peer_countries);
        assert!(set_bool(&mut s, "torrent-peer-countries", false));
        assert!(!s.torrent_peer_countries && !more(&s, '.').peer_countries);
        assert!(set_bool(&mut s, "torrent-peer-country-names", false));
        assert!(!s.torrent_peer_country_names && !more(&s, '.').peer_country_names);
        reset_torrents(&mut s, &Settings::default());
        assert!(s.torrent_peer_countries && s.torrent_peer_country_names);
    }

    #[test]
    fn typed_limits_are_read_and_empty_means_none() {
        let mut s = Settings::default();
        assert!(set_text(&mut s, "torrent-share-ratio", "1,5"));
        assert!(set_text(&mut s, "torrent-share-time", ""));
        assert!(set_text(&mut s, "torrent-upload-limit", "200"));
        assert_eq!(s.torrent_share_limits.ratio_percent, Some(150));
        assert_eq!(s.torrent_share_limits.seeding_minutes, None);
        assert_eq!(s.torrent_upload_limit, Some(204_800));
        let shown = more(&s, ',');
        assert_eq!((shown.upload_auto, shown.upload_limit.as_str()), (false, "200"));
        assert_eq!(shown.share_time, "");
        assert!(set_bool(&mut s, "torrent-upload-auto", true));
        assert_eq!(s.torrent_upload_limit, None);
        reset_torrents(&mut s, &Settings::default());
        assert_eq!(s.torrent_share_limits, Settings::default().torrent_share_limits);
    }
}
