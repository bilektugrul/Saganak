//! The settings screen: shows the settings and writes each change through the service.

use std::rc::Rc;

use rfd::AsyncFileDialog;
use saganak_domain::download::StorageKind;
use saganak_domain::proxy::{ProxyKind, ProxyParts};
use saganak_domain::settings::{
    ConflictPolicy, DeleteMode, DnsMode, DnsProtocol, DnsProvider, ListColumn, ListDensity, ProxyMode, Settings,
    ThemeMode, UpdateChannel, UserAgentPreset,
};
use saganak_i18n::texts;
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::pick::{Ask, pick as ask};
use super::{Presenter, later};
use crate::theme::ACCENTS;
use crate::{AgentItem, LibraryItem, SearchEntry, SettingsState};

const THEMES: [ThemeMode; 4] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark, ThemeMode::Amoled];
const DELETE_MODES: [DeleteMode; 3] = [DeleteMode::Record, DeleteMode::RecordAndFiles, DeleteMode::Files];
const PROXY_MODES: [ProxyMode; 4] = [ProxyMode::System, ProxyMode::Direct, ProxyMode::Manual, ProxyMode::Pac];
const UPDATE_CHANNELS: [UpdateChannel; 2] = [UpdateChannel::Release, UpdateChannel::Latest];
const DENSITIES: [ListDensity; 3] = [ListDensity::Compact, ListDensity::Normal, ListDensity::Comfortable];
use super::shortcuts::SCALES;
/// Square, slightly rounded and rounded corners.
const CORNERS: [u8; 3] = [0, 20, 32];
const DELETED_DAYS: [u16; 4] = [0, 7, 30, 90];
const COLUMNS: [(&str, ListColumn); 5] = [
    ("col-size", ListColumn::Size),
    ("col-speed", ListColumn::Speed),
    ("col-eta", ListColumn::TimeLeft),
    ("col-added", ListColumn::Added),
    ("col-site", ListColumn::Site),
];
const DNS_MODES: [DnsMode; 3] = [DnsMode::Fallback, DnsMode::Doh, DnsMode::System];
const DNS_PROVIDERS: [DnsProvider; 6] = [
    DnsProvider::Cloudflare,
    DnsProvider::Google,
    DnsProvider::Quad9,
    DnsProvider::AdGuard,
    DnsProvider::NextDns,
    DnsProvider::Custom,
];
const DNS_PROTOCOLS: [DnsProtocol; 3] = [DnsProtocol::Https, DnsProtocol::Tls, DnsProtocol::Plain];

/// The addresses behind the "Connect through" choices; the first, empty, is "any adapter".
fn adapter_addresses(saved: &str) -> Vec<(String, String)> {
    let mut list = vec![(String::new(), String::new())];
    list.extend(
        super::system_facts::known()
            .adapters
            .into_iter()
            .map(|(name, address)| (address.to_string(), format!("{name} ({address})"))),
    );
    let saved = saved.trim();
    if !saved.is_empty() && !list.iter().any(|(a, _)| a == saved) {
        list.push((saved.to_owned(), saved.to_owned()));
    }
    list
}

fn index_of<T: PartialEq>(list: &[T], value: &T) -> i32 {
    list.iter()
        .position(|x| x == value)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(0)
}

fn pick<T: Copy>(list: &[T], i: i32) -> Option<T> {
    usize::try_from(i).ok().and_then(|i| list.get(i).copied())
}

/// The density as the interface numbers it: compact, normal, comfortable.
pub(super) fn density_index(density: ListDensity) -> i32 {
    index_of(&DENSITIES, &density)
}

/// The corner style nearest to a radius, which older versions let people set freely.
fn corner_index(radius: u8) -> i32 {
    let nearest = CORNERS.iter().min_by_key(|corner| corner.abs_diff(radius));
    index_of(&CORNERS, nearest.unwrap_or(&CORNERS[1]))
}

/// Identities are stored line by line, so tabs and line breaks become spaces.
fn clean(text: &str) -> String {
    text.split(['\t', '\r', '\n'])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_owned()
}

/// The settings categories, as `Cat` in settings.slint numbers them.
pub(crate) mod cat {
    pub const GENERAL: i32 = 0;
    pub const APPEARANCE: i32 = 1;
    pub const REGIONAL: i32 = 2;
    pub const NOTIFICATIONS: i32 = 3;
    pub const UPDATES: i32 = 4;
    pub const IMPORT: i32 = 5;
    pub const DOWNLOADS: i32 = 6;
    pub const QUEUES: i32 = 7;
    pub const SPEED: i32 = 8;
    pub const FILES: i32 = 9;
    pub const DELETING: i32 = 10;
    pub const STREAMS: i32 = 11;
    pub const TORRENTS: i32 = 12;
    pub const VIDEO: i32 = 13;
    pub const YTDLP: i32 = 14;
    pub const CONNECTION: i32 = 15;
    pub const BITTORRENT: i32 = 16;
    pub const PROXY: i32 = 17;
    pub const DNS: i32 = 18;
    #[cfg_attr(not(test), allow(dead_code))]
    pub const SITE_RULES: i32 = 19;
    #[cfg_attr(not(test), allow(dead_code))]
    pub const SERVERS: i32 = 20;
    pub const BROWSER: i32 = 21;
    pub const REMOTE: i32 = 22;
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ABOUT: i32 = 23;
    #[cfg_attr(not(test), allow(dead_code))]
    pub const COUNT: usize = 24;
}

/// The settings of one category back at their defaults.
pub fn reset(category: i32, mut s: Settings) -> Settings {
    let d = Settings::default();
    match category {
        cat::GENERAL => {
            s.language = d.language;
            s.clipboard_detection = d.clipboard_detection;
            s.stats_record = d.stats_record;
            s.close_to_tray = d.close_to_tray;
            s.prevent_sleep = d.prevent_sleep;
        }
        cat::APPEARANCE => {
            s.theme_mode = d.theme_mode;
            crate::window_state::desktop_defaults(&mut s);
            s.ui_scale = d.ui_scale;
            s.mini_window = d.mini_window;
            s.corner_radius = d.corner_radius;
            s.show_segment_map = d.show_segment_map;
            s.accent = d.accent;
            s.dynamic_color = d.dynamic_color;
        }
        cat::REGIONAL => s.speed_in_bits = d.speed_in_bits,
        cat::NOTIFICATIONS => s.notify_per_download = d.notify_per_download,
        cat::UPDATES => {
            s.check_updates = d.check_updates;
            s.update_channel = d.update_channel;
        }
        cat::DOWNLOADS => {
            s.max_concurrent = d.max_concurrent;
            s.auto_retries = d.auto_retries;
            s.restart_non_resumable = d.restart_non_resumable;
            s.auto_resume = d.auto_resume;
        }
        cat::SPEED => {
            s.global_speed_limit = d.global_speed_limit;
            s.reset_rules();
            s.torrent_metered_upload_kib = d.torrent_metered_upload_kib;
        }
        cat::FILES => {
            s.storage_kind = d.storage_kind;
            s.storage_dir = d.storage_dir;
            s.category_subfolders = d.category_subfolders;
            s.own_folders = d.own_folders;
            s.conflict_policy = d.conflict_policy;
            s.preallocate = d.preallocate;
        }
        cat::DELETING => {
            s.delete_mode = d.delete_mode;
            s.recycle_deleted = d.recycle_deleted;
            s.keep_deleted = d.keep_deleted;
            s.deleted_keep_days = d.deleted_keep_days;
        }
        cat::STREAMS => {
            s.web_ready_video = d.web_ready_video;
            s.join_while_downloading = d.join_while_downloading;
        }
        cat::CONNECTION => {
            super::torrent_network::reset_connection(&mut s, &d);
            s.default_connections = d.default_connections;
            s.use_http2 = d.use_http2;
            s.bind_address = d.bind_address;
            s.user_agents = d.user_agents;
            s.default_user_agent = d.default_user_agent;
        }
        cat::PROXY => {
            s.proxy_mode = d.proxy_mode;
            s.proxy_url = d.proxy_url;
            s.proxy_remote_dns = d.proxy_remote_dns;
            s.proxy_http = d.proxy_http;
            s.proxy_https = d.proxy_https;
            s.pac_url = d.pac_url;
            s.torrent_proxy = d.torrent_proxy;
        }
        cat::DNS => {
            s.dns_mode = d.dns_mode;
            s.dns_provider = d.dns_provider;
            s.dns_protocol = d.dns_protocol;
            s.dns_servers = d.dns_servers;
            s.dns_tls_name = d.dns_tls_name;
            s.dns_doh_url = d.dns_doh_url;
            s.dns_nextdns_id = d.dns_nextdns_id;
            s.dns_fallback = d.dns_fallback;
        }
        cat::VIDEO => super::ytdlp_page::reset_video(&mut s, &d),
        cat::TORRENTS => super::torrent_settings::reset_torrents(&mut s, &d),
        cat::BITTORRENT => super::torrent_settings::reset_bittorrent(&mut s, &d),
        cat::YTDLP => super::ytdlp_page::reset_ytdlp(&mut s, &d),
        cat::BROWSER => s.extension_offer_at_start = d.extension_offer_at_start,
        cat::REMOTE => {
            s.receive_links = d.receive_links;
            s.remote_control = d.remote_control;
            s.accept_requests = d.accept_requests;
            s.accept_files = d.accept_files;
            s.local_send_limit = d.local_send_limit;
            s.local_receive_limit = d.local_receive_limit;
        }
        _ => {}
    }
    s
}

/// The bytes of what is typed in KB; 0 without a number.
fn typed_kb(typed: &str) -> u64 {
    let digits: String = typed.chars().filter(char::is_ascii_digit).take(8).collect();
    digits.parse::<u64>().map_or(0, |kb| kb * 1024)
}

/// Empty without a limit.
pub fn kb_text(limit: u64) -> String {
    if limit > 0 {
        (limit / 1024).to_string()
    } else {
        String::new()
    }
}

fn set_bool(s: &mut Settings, key: &str, v: bool) {
    if super::ytdlp_page::set_bool(s, key, v) || super::torrent_settings::set_bool(s, key, v) {
        return;
    }
    if let Some((_, column)) = COLUMNS.iter().find(|(k, _)| *k == key) {
        s.list_columns.retain(|c| c != column);
        if v {
            s.list_columns.push(*column);
            s.list_columns
                .sort_by_key(|c| COLUMNS.iter().position(|(_, x)| x == c).unwrap_or(0));
        }
        return;
    }
    match key {
        "mini-window" => s.mini_window = v,
        "segment-map" => s.show_segment_map = v,
        "bits" => s.speed_in_bits = v,
        "restart-nonresumable" => s.restart_non_resumable = v,
        "auto-resume" => s.auto_resume = v,
        "preallocate" => s.preallocate = v,
        "web-ready" => s.web_ready_video = v,
        "join-early" => s.join_while_downloading = v,
        "recycle" => s.recycle_deleted = v,
        "keep-deleted" => s.keep_deleted = v,
        "clipboard" => s.clipboard_detection = v,
        "close-to-tray" => s.close_to_tray = v,
        "prevent-sleep" => s.prevent_sleep = v,
        "receive-links" => s.receive_links = v,
        "remote-control" => s.remote_control = v,
        "accept-requests" => s.accept_requests = v,
        "accept-files" => s.accept_files = v,
        "http2" => s.use_http2 = v,
        "proxy-remote-dns" => s.proxy_remote_dns = v,
        "proxy-http" => s.proxy_http = v,
        "proxy-https" => s.proxy_https = v,
        "dns-fallback" => s.dns_fallback = v,
        "category-dirs" => s.category_subfolders = v,
        "own-dirs" => s.own_folders = v,
        "check-updates" => s.check_updates = v,
        "stats-record" => s.stats_record = v,
        "extension-offer" => s.extension_offer_at_start = v,
        "notify-each" => s.notify_per_download = v,
        _ => {}
    }
}

fn set_int(s: &mut Settings, key: &str, v: i32) {
    if super::ytdlp_page::set_int(s, key, v) || super::torrent_settings::set_int(s, key, v) {
        return;
    }
    let small = |v: i32| u8::try_from(v).unwrap_or(0);
    match key {
        "default-queue" => super::queues_page::set_default(s, v),
        "theme" => s.theme_mode = pick(&THEMES, v).unwrap_or(ThemeMode::System),
        "density" => s.density = pick(&DENSITIES, v).unwrap_or(ListDensity::Normal),
        "corner" => {
            if let Some(radius) = pick(&CORNERS, v) {
                s.corner_radius = radius;
            }
        }
        "ui-scale" => {
            s.ui_scale = usize::try_from(v)
                .ok()
                .and_then(|i| SCALES.get(i))
                .copied()
                .unwrap_or(100);
        }
        "update-channel" => s.update_channel = pick(&UPDATE_CHANNELS, v).unwrap_or_default(),
        "accent" => s.accent = u32::try_from(v).unwrap_or(0),
        "max-concurrent" => s.max_concurrent = small(v).max(1),
        "connections" => s.default_connections = u16::try_from(v).unwrap_or(8).max(1),
        "retries" => s.auto_retries = small(v),
        "delete-mode" => s.delete_mode = pick(&DELETE_MODES, v).unwrap_or(DeleteMode::Record),
        "deleted-days" => s.deleted_keep_days = pick(&DELETED_DAYS, v).unwrap_or(30),
        "proxy-mode" => s.proxy_mode = pick(&PROXY_MODES, v).unwrap_or(ProxyMode::System),
        "proxy-kind" => {
            let mut parts = ProxyParts::parse(&s.proxy_url);
            parts.kind = usize::try_from(v)
                .ok()
                .and_then(|i| ProxyKind::ALL.get(i))
                .copied()
                .unwrap_or_default();
            s.proxy_url = parts.address();
        }
        "dns-mode" => s.dns_mode = pick(&DNS_MODES, v).unwrap_or(DnsMode::Fallback),
        "dns-provider" => s.dns_provider = pick(&DNS_PROVIDERS, v).unwrap_or(DnsProvider::Cloudflare),
        "dns-protocol" => s.dns_protocol = pick(&DNS_PROTOCOLS, v).unwrap_or(DnsProtocol::Https),
        "adapter" => {
            s.bind_address = usize::try_from(v)
                .ok()
                .and_then(|i| adapter_addresses(&s.bind_address).into_iter().nth(i))
                .map_or_default(|(a, _)| a);
        }
        "conflict" => {
            s.conflict_policy = if v == 1 {
                ConflictPolicy::Overwrite
            } else {
                ConflictPolicy::Rename
            }
        }
        _ => {}
    }
}

/// Puts the settings into the settings screen's properties.
fn fill_columns(st: &SettingsState<'_>, s: &Settings) {
    st.set_col_size(s.list_columns.contains(&ListColumn::Size));
    st.set_col_speed(s.list_columns.contains(&ListColumn::Speed));
    st.set_col_eta(s.list_columns.contains(&ListColumn::TimeLeft));
    st.set_col_added(s.list_columns.contains(&ListColumn::Added));
    st.set_col_site(s.list_columns.contains(&ListColumn::Site));
}

fn fill_proxy(st: &SettingsState<'_>, s: &Settings) {
    let proxy = ProxyParts::parse(&s.proxy_url);
    st.set_proxy_kind(i32::try_from(ProxyKind::ALL.iter().position(|k| *k == proxy.kind).unwrap_or(0)).unwrap_or(0));
    st.set_proxy_host(proxy.host.as_str().into());
    st.set_proxy_port(proxy.port.as_str().into());
    st.set_proxy_user(proxy.user.as_str().into());
    st.set_proxy_password(proxy.password.as_str().into());
    st.set_proxy_remote_dns(s.proxy_remote_dns);
    st.set_proxy_http(s.proxy_http);
    st.set_proxy_https(s.proxy_https);
}

/// Lower case without accents, so "proxi", "PROXY" and "çöp" find what "Proxy" and "çop" say.
fn fill_dns(st: &SettingsState<'_>, s: &Settings) {
    st.set_dns_mode(index_of(&DNS_MODES, &s.dns_mode));
    st.set_dns_provider(index_of(&DNS_PROVIDERS, &s.dns_provider));
    st.set_dns_protocol(index_of(&DNS_PROTOCOLS, &s.dns_protocol));
    st.set_dns_servers(s.dns_servers.as_str().into());
    st.set_dns_tls_name(s.dns_tls_name.as_str().into());
    st.set_dns_doh_url(s.dns_doh_url.as_str().into());
    st.set_dns_nextdns_id(s.dns_nextdns_id.as_str().into());
    st.set_dns_fallback(s.dns_fallback);
}

fn fill_deleting(st: &SettingsState<'_>, s: &Settings) {
    st.set_delete_mode(index_of(&DELETE_MODES, &s.delete_mode));
    st.set_recycle(s.recycle_deleted);
    st.set_keep_deleted(s.keep_deleted);
    st.set_deleted_days(index_of(&DELETED_DAYS, &s.deleted_keep_days));
}

pub fn fill(st: &SettingsState<'_>, s: &Settings, platform_agent: &str, location: &str) {
    st.set_theme_mode(index_of(&THEMES, &s.theme_mode));
    st.set_density(density_index(s.density));
    st.set_ui_scale(
        SCALES
            .iter()
            .position(|x| *x == s.ui_scale)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(2),
    );
    fill_columns(st, s);
    st.set_mini_window(s.mini_window);
    st.set_corner(corner_index(s.corner_radius));
    st.set_segment_map(s.show_segment_map);
    st.set_bits(s.speed_in_bits);
    st.set_accent(i32::try_from(s.accent).unwrap_or(0));
    st.set_accents(ModelRc::new(VecModel::from(
        ACCENTS
            .iter()
            .map(|c| Color::from_argb_encoded(0xFF00_0000 | c))
            .collect::<Vec<_>>(),
    )));
    st.set_max_concurrent(i32::from(s.max_concurrent));
    st.set_connections(i32::from(s.default_connections));
    st.set_retries(i32::from(s.auto_retries));
    st.set_restart_nonresumable(s.restart_non_resumable);
    st.set_auto_resume(s.auto_resume);
    st.set_preallocate(s.preallocate);
    st.set_web_ready(s.web_ready_video);
    st.set_join_early(s.join_while_downloading);
    st.set_clipboard(s.clipboard_detection);
    st.set_receive_links(s.receive_links);
    st.set_remote_control(s.remote_control);
    st.set_accept_requests(s.accept_requests);
    st.set_accept_files(s.accept_files);
    st.set_local_send_limit(kb_text(s.local_send_limit).into());
    st.set_local_receive_limit(kb_text(s.local_receive_limit).into());
    st.set_remote_code(s.remote_code.clone().into());
    fill_deleting(st, s);
    st.set_speed_limit(kb_text(s.global_speed_limit).into());
    st.set_http2(s.use_http2);
    st.set_proxy_mode(index_of(&PROXY_MODES, &s.proxy_mode));
    fill_proxy(st, s);
    st.set_pac_url(s.pac_url.as_str().into());
    fill_dns(st, s);
    let adapters = adapter_addresses(&s.bind_address);
    st.set_adapter(
        adapters
            .iter()
            .position(|(a, _)| a == s.bind_address.trim())
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0),
    );
    st.set_adapters(ModelRc::new(VecModel::from(
        adapters
            .into_iter()
            .enumerate()
            .map(
                |(i, (_, label))| {
                    if i == 0 { st.get_any_adapter() } else { label.into() }
                },
            )
            .collect::<Vec<_>>(),
    )));
    st.set_auto_agent(platform_agent.into());
    st.set_agents(ModelRc::new(VecModel::from(
        s.user_agents
            .iter()
            .map(|a| AgentItem {
                name: a.name.as_str().into(),
                value: a.value.as_str().into(),
            })
            .collect::<Vec<_>>(),
    )));
    st.set_default_agent(
        s.default_user_agent
            .as_ref()
            .and_then(|n| s.user_agents.iter().position(|a| &a.name == n))
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
    );
    st.set_torrent_dir(s.torrent_dir.clone().unwrap_or_else(|| location.to_owned()).into());
    st.set_location(location.into());
    st.set_custom_location(s.storage_kind == StorageKind::Path && s.storage_dir.is_some());
    st.set_category_dirs(s.category_subfolders);
    st.set_own_dirs(s.own_folders);
    st.set_check_updates(s.check_updates);
    st.set_update_channel(index_of(&UPDATE_CHANNELS, &s.update_channel));
    st.set_stats_record(s.stats_record);
    st.set_extension_offer(s.extension_offer_at_start);
    st.set_conflict(i32::from(s.conflict_policy == ConflictPolicy::Overwrite));
    st.set_notify_each(s.notify_per_download);
    fill_app(st, s);
}

/// The window, tray and About values.
fn fill_app(st: &SettingsState<'_>, s: &Settings) {
    st.set_version(crate::version::name().into());
    st.set_development(crate::version::is_development());
    st.set_platform(crate::platform::DesktopPlatform::NAME.into());
    st.set_close_to_tray(s.close_to_tray);
    st.set_prevent_sleep(s.prevent_sleep);
    if st.get_libraries().row_count() == 0 {
        st.set_libraries(ModelRc::new(VecModel::from(libraries())));
    }
}

#[derive(serde::Deserialize)]
struct Library {
    name: String,
    version: String,
    license: String,
    url: String,
}

/// The open-source libraries the app ships with, as `scripts/third_party.py` lists them.
fn libraries() -> Vec<LibraryItem> {
    serde_json::from_str::<Vec<Library>>(include_str!("../../assets/third-party.json"))
        .unwrap_or_default()
        .into_iter()
        .map(|l| LibraryItem {
            name: l.name.into(),
            version: l.version.into(),
            license: l.license.into(),
            url: l.url.into(),
        })
        .collect()
}

impl Presenter {
    pub(super) fn show_settings(&self) {
        self.show_language();
        let Some(w) = self.settings_window() else { return };
        let s = self.settings.borrow().clone();
        let location = match (s.storage_kind, &s.storage_dir) {
            (StorageKind::Path, Some(dir)) => dir.clone(),
            _ => self.adding.default_dir().display().to_string(),
        };
        let agent = saganak_domain::agents::for_platform(crate::platform::DesktopPlatform::NAME);
        let st = w.global::<SettingsState>();
        fill(&st, &s, agent, &location);
        self.show_network_rules(&st);
        super::site_rules_page::fill(&st, &s, self.decimal());
        super::queues_page::fill(
            &st,
            &s,
            &self.service.downloads(),
            crate::adding::AddView::main_queue_label(),
        );
        super::ytdlp_page::fill(&st, &s);
        super::torrent_settings::fill(&st, &s, self.decimal());
        let facts = super::system_facts::known();
        st.set_autostart(facts.autostart);
        st.set_firefox_linked(facts.firefox_linked);
        #[cfg(windows)]
        st.set_explorer_entry(facts.explorer_entry);
    }

    pub(super) fn setting_bool(&self, key: &str, v: bool) {
        if key == "autostart" {
            let _ = crate::os::autostart::set(v);
            super::system_facts::read_again();
            self.show_settings();
            return;
        }
        #[cfg(windows)]
        if key == "explorer-entry" {
            let _ = crate::os::explorer::show(v);
            super::system_facts::read_again();
            self.show_settings();
            return;
        }
        self.service.update_settings(|s| set_bool(s, key, v));
        if key == "stats-record"
            && !v
            && let Some(w) = self.settings_window()
        {
            w.global::<SettingsState>().set_confirm_stats(true);
        }
        #[cfg(windows)]
        if v && matches!(key, "receive-links" | "remote-control") {
            self.maybe_ask_device_firewall();
        }
    }

    pub(super) fn setting_int(self: &Rc<Self>, key: &str, v: i32) {
        if key == "ytdlp-channel" {
            self.ytdlp_channel_picked(v);
            return;
        }
        self.service.update_settings(|s| set_int(s, key, v));
    }

    pub(super) fn setting_text(&self, key: &str, v: &str) {
        if key.starts_with("torrent-") {
            self.service.update_settings(|s| {
                super::torrent_settings::set_text(s, key, v);
            });
            return;
        }
        if key.starts_with("video-") || key.starts_with("ytdlp-") {
            self.service.update_settings(|s| {
                super::ytdlp_page::set_text(s, key, v);
            });
            return;
        }
        if key.ends_with("-limit") {
            let limit = typed_kb(v);
            self.service.update_settings(|s| match key {
                "speed-limit" => s.global_speed_limit = limit,
                "local-send-limit" => s.local_send_limit = limit,
                "local-receive-limit" => s.local_receive_limit = limit,
                _ => {}
            });
        }
        if let Some(field) = key.strip_prefix("proxy-") {
            self.service.update_settings(|s| {
                let mut parts = ProxyParts::parse(&s.proxy_url);
                match field {
                    "host" => v.trim().clone_into(&mut parts.host),
                    "port" => parts.port = v.chars().filter(char::is_ascii_digit).take(5).collect(),
                    "user" => v.clone_into(&mut parts.user),
                    "password" => v.clone_into(&mut parts.password),
                    _ => return,
                }
                s.proxy_url = parts.address();
            });
        }
        if key == "pac-url" {
            self.service.update_settings(|s| v.trim().clone_into(&mut s.pac_url));
        }
        if let Some(field) = key.strip_prefix("dns-") {
            self.service.update_settings(|s| match field {
                "servers" => v.clone_into(&mut s.dns_servers),
                "tls-name" => v.trim().clone_into(&mut s.dns_tls_name),
                "doh-url" => v.trim().clone_into(&mut s.dns_doh_url),
                "nextdns-id" => v.trim().clone_into(&mut s.dns_nextdns_id),
                _ => {}
            });
        }
    }

    pub(super) fn settings_reset(&self) {
        let Some(w) = self.settings_window() else { return };
        let category = w.global::<SettingsState>().get_category();
        self.service.update_settings(|s| *s = reset(category, s.clone()));
    }

    pub(super) fn settings_search(&self, text: &str, entries: &ModelRc<SearchEntry>, pages: &ModelRc<SharedString>) {
        let Some(w) = self.settings_window() else { return };
        let entries: Vec<SearchEntry> = entries.iter().collect();
        let pages: Vec<SharedString> = pages.iter().collect();
        let (found, fuzzy) = super::settings_search::search(text, &entries, &pages);
        let st = w.global::<SettingsState>();
        st.set_search_results(ModelRc::new(VecModel::from(found)));
        st.set_search_fuzzy(fuzzy);
        st.set_search_opened("".into());
        st.set_search_current(-1);
    }

    pub(super) fn test_connection(self: &Rc<Self>) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        st.set_connection_testing(true);
        st.set_connection_test(SharedString::new());
        let service = self.service.clone();
        self.rt.spawn(async move {
            let result = service.test_connection().await;
            later(move |p| {
                let text = match &result {
                    Ok(took) => texts().get("connection_test_ok", &[&took.as_millis()]),
                    Err(e) => texts().get("connection_test_failed", &[e]),
                };
                p.with_settings(|st| {
                    st.set_connection_testing(false);
                    st.set_connection_test_ok(result.is_ok());
                    st.set_connection_test(text.into());
                });
            });
        });
    }

    pub(super) fn proxy_from_system(&self) {
        let found = crate::os::proxy::lookup(None).and_then(|lookup| lookup("https://www.gstatic.com/"));
        let Some(address) = found else {
            self.with_settings(|st| {
                st.set_connection_test_ok(false);
                st.set_connection_test(texts().get("system_proxy_none", &[]).into());
            });
            return;
        };
        self.service.update_settings(|s| {
            s.proxy_mode = ProxyMode::Manual;
            s.proxy_url = ProxyParts::parse(&address).address();
        });
    }

    pub(super) fn repair_firefox(&self) {
        let _ = crate::os::firefox::register(&saganak_ipc::data_dir());
        super::system_facts::read_again();
        self.show_settings();
        self.refresh_extension_rows();
    }

    pub(super) fn settings_category_opened(&self, category: i32) {
        self.renew_system_facts();
        if category == cat::QUEUES {
            self.show_settings();
        }
        if category == cat::IMPORT {
            self.import_look();
        }
        if category == cat::BROWSER {
            self.refresh_extension_rows();
        }
        if matches!(category, cat::CONNECTION | cat::TORRENTS | cat::BITTORRENT) {
            self.refresh_torrent_status();
            #[cfg(all(windows, feature = "torrent"))]
            self.refresh_firewall_rule();
        }
    }

    pub(super) fn settings_change_location(&self) {
        let Some(w) = self.settings_window() else { return };
        ask(w.window(), AsyncFileDialog::new(), Ask::Folder, |p, dir| {
            let dir = dir.display().to_string();
            p.service.update_settings(|s| {
                s.storage_kind = StorageKind::Path;
                s.storage_dir = Some(dir);
            });
        });
    }

    pub(super) fn settings_default_location(&self) {
        self.service.update_settings(|s| {
            s.storage_kind = StorageKind::Default;
            s.storage_dir = None;
        });
    }

    pub(super) fn agent_select(&self, i: i32) {
        self.service.update_settings(|s| {
            s.default_user_agent = usize::try_from(i)
                .ok()
                .and_then(|i| s.user_agents.get(i))
                .map(|a| a.name.clone());
        });
    }

    pub(super) fn agent_edit(&self, i: i32) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let current = usize::try_from(i)
            .ok()
            .and_then(|i| self.settings.borrow().user_agents.get(i).cloned());
        st.set_agent_index(if current.is_some() { i } else { -1 });
        st.set_agent_name(
            current
                .as_ref()
                .map_or_else(SharedString::new, |a| a.name.as_str().into()),
        );
        st.set_agent_value(
            current
                .as_ref()
                .map_or_else(SharedString::new, |a| a.value.as_str().into()),
        );
        st.set_agent_name_taken(false);
        st.set_editing_agent(true);
    }

    pub(super) fn agent_name_edited(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let name = clean(&st.get_agent_name());
        let index = usize::try_from(st.get_agent_index()).ok();
        let taken = self
            .settings
            .borrow()
            .user_agents
            .iter()
            .enumerate()
            .any(|(j, a)| Some(j) != index && a.name == name);
        st.set_agent_name_taken(taken);
    }

    pub(super) fn agent_save(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let saved = UserAgentPreset::new(clean(&st.get_agent_name()), clean(&st.get_agent_value()));
        if saved.name.is_empty() || saved.value.is_empty() || st.get_agent_name_taken() {
            return;
        }
        let index = usize::try_from(st.get_agent_index()).ok();
        st.set_editing_agent(false);
        self.service
            .update_settings(|s| match index.filter(|i| *i < s.user_agents.len()) {
                Some(i) => {
                    if s.default_user_agent.as_ref() == Some(&s.user_agents[i].name) {
                        s.default_user_agent = Some(saved.name.clone());
                    }
                    s.user_agents[i] = saved;
                }
                None => s.user_agents.push(saved),
            });
    }

    pub(super) fn agent_delete(&self, i: i32) {
        let Ok(i) = usize::try_from(i) else { return };
        self.service.update_settings(|s| {
            if i < s.user_agents.len() {
                let removed = s.user_agents.remove(i);
                if s.default_user_agent.as_ref() == Some(&removed.name) {
                    s.default_user_agent = None;
                }
            }
        });
    }
}

impl Presenter {
    pub(super) fn servers_refresh(&self) {
        let Some(w) = self.settings_window() else { return };
        let (_, _, units) = self.formats();
        let now = jiff::Timestamp::now().as_millisecond();
        let items: Vec<crate::ServerItem> = self
            .service
            .server_records()
            .into_iter()
            .map(|r| {
                let interval = r.rate.map_or(0, |l| l.interval_ms);
                let banned_until = r.rate.map_or(0, |l| l.banned_until);
                let banned = banned_until > now;
                crate::ServerItem {
                    host: r.host.into(),
                    connections: i32::from(r.connections.or(r.rate.map(|l| l.concurrent)).unwrap_or(0)),
                    pace: match interval {
                        0 => slint::SharedString::new(),
                        ms if ms < 1000 => format!("{ms} ms").into(),
                        ms => saganak_domain::format::duration(
                            ms / 1000,
                            saganak_domain::format::DurationUnits {
                                day: &units[0],
                                hour: &units[1],
                                minute: &units[2],
                                second: &units[3],
                            },
                        )
                        .into(),
                    },
                    banned_until: if banned {
                        crate::calendar::local(banned_until)
                            .map_or_else(String::new, |z| z.strftime("%H:%M").to_string())
                            .into()
                    } else {
                        slint::SharedString::new()
                    },
                    bounded: r.bounded,
                }
            })
            .collect();
        w.global::<SettingsState>()
            .set_servers(slint::ModelRc::new(slint::VecModel::from(items)));
    }

    pub(super) fn server_forget(&self, host: Option<&str>) {
        self.service.forget_server(host);
        self.servers_refresh();
    }

    pub(super) fn backup_export(&self) {
        let Some(w) = self.settings_window() else { return };
        let dialog = AsyncFileDialog::new()
            .set_file_name("saganak-backup.json")
            .add_filter("JSON", &["json"]);
        ask(w.window(), dialog, Ask::Save, |p, path| {
            let text = p.service.export_backup(true, true, true);
            let message = match std::fs::write(&path, text) {
                Ok(()) => texts().get("backup_saved", &[&path.display()]),
                Err(e) => e.to_string(),
            };
            p.with_settings(|st| st.set_backup_message(message.into()));
        });
    }

    pub(super) fn backup_import(&self) {
        let Some(w) = self.settings_window() else { return };
        let dialog = AsyncFileDialog::new().add_filter("JSON", &["json"]);
        ask(w.window(), dialog, Ask::File, |p, path| {
            let message = match std::fs::read_to_string(&path) {
                Err(e) => e.to_string(),
                Ok(text) => match p.service.import_backup(&text, true, true, true) {
                    Ok(added) => texts().get("backup_restored", &[&added]),
                    Err(e) => e.to_string(),
                },
            };
            p.with_settings(|st| st.set_backup_message(message.into()));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_network_rules_are_reset_on_their_own_page() {
        use saganak_domain::network::{NetColumn, TransferKind};
        let mut s = Settings {
            torrent_metered_upload_kib: 64,
            ..Settings::default()
        };
        s.set_cell(TransferKind::Share, NetColumn::Metered, true);
        let torrents = reset(cat::TORRENTS, s.clone());
        assert!(torrents.rule(TransferKind::Share).everywhere());
        assert_eq!(torrents.torrent_metered_upload_kib, 64);
        assert_eq!(reset(cat::SPEED, s), Settings::default());
    }

    #[test]
    fn the_update_settings_are_reset_on_their_own_page() {
        let mut s = Settings::default();
        set_bool(&mut s, "check-updates", false);
        set_int(&mut s, "update-channel", 1);
        let general = reset(cat::GENERAL, s.clone());
        assert_eq!(
            (general.check_updates, general.update_channel),
            (false, UpdateChannel::Latest)
        );
        assert_eq!(reset(cat::UPDATES, s), Settings::default());
        let mut s = Settings::default();
        set_bool(&mut s, "stats-record", false);
        set_bool(&mut s, "ytdlp-auto-update", false);
        assert_eq!(reset(cat::UPDATES, s.clone()), s);
    }

    #[test]
    fn keys_change_the_right_settings() {
        let mut s = Settings::default();
        set_int(&mut s, "theme", 2);
        s.language = Some("tr".into());
        set_int(&mut s, "delete-mode", 2);
        set_bool(&mut s, "keep-deleted", true);
        set_int(&mut s, "deleted-days", 3);
        assert_eq!((s.keep_deleted, s.deleted_keep_days), (true, 90));
        assert_eq!(
            (s.theme_mode, s.language.as_deref(), s.delete_mode),
            (ThemeMode::Dark, Some("tr"), DeleteMode::Files)
        );
        for (i, density) in DENSITIES.into_iter().enumerate() {
            set_int(&mut s, "density", i32::try_from(i).unwrap());
            assert_eq!(
                (s.density, density_index(density)),
                (density, i32::try_from(i).unwrap())
            );
        }
        for (radius, style) in [(0, 0), (9, 0), (12, 1), (20, 1), (25, 1), (28, 2), (32, 2)] {
            assert_eq!(corner_index(radius), style, "{radius}");
        }
        set_int(&mut s, "corner", 2);
        assert_eq!(s.corner_radius, 32);
        set_bool(&mut s, "stats-record", false);
        let back = reset(cat::APPEARANCE, reset(cat::GENERAL, s.clone()));
        assert_eq!((s.stats_record, back.stats_record), (false, true));
        assert_eq!((back.theme_mode, back.language), (ThemeMode::System, None));
        assert_eq!(back.delete_mode, DeleteMode::Files);
        assert_eq!(back.density, ListDensity::Normal);
        set_bool(&mut s, "accept-requests", true);
        assert!(s.accept_requests && !reset(cat::REMOTE, s.clone()).accept_requests);
        let deleting = reset(cat::DELETING, s);
        assert_eq!(
            (deleting.delete_mode, deleting.keep_deleted, deleting.deleted_keep_days),
            (DeleteMode::Record, false, 30)
        );
        assert_eq!(clean("a\tb\r\nc "), "a b c");
    }

    #[test]
    fn the_limits_between_devices_are_typed_in_kb() {
        for (typed, limit, shown) in [
            ("", 0, ""),
            ("0", 0, ""),
            ("512", 512 * 1024, "512"),
            ("1 000 KB", 1_024_000, "1000"),
        ] {
            assert_eq!(typed_kb(typed), limit, "{typed}");
            assert_eq!(kb_text(limit), shown);
        }
        let mut s = Settings::default();
        set_bool(&mut s, "accept-files", true);
        assert!(s.accept_files && !s.accept_requests);
        s.local_send_limit = 1;
        s.local_receive_limit = 2;
        assert_eq!(reset(cat::REMOTE, s), Settings::default());
    }
}
