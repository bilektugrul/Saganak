//! The torrent settings about lists, trackers, the router and privacy, and what those are doing now.

use saganak_domain::settings::Settings;
use saganak_domain::torrent::trackers::announce_address;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::Presenter;
use super::pick::{Ask, pick};
use crate::{SettingsState, TorrentNetwork};

/// The adapters to pick from after "any": the connected ones, and the chosen one when it is gone.
fn adapter_names(chosen: Option<&str>) -> Vec<String> {
    let mut names = super::system_facts::known().adapter_names;
    if let Some(name) = chosen.filter(|n| !names.iter().any(|x| x == n)) {
        names.push(name.to_owned());
    }
    names
}

fn at_most(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

pub fn fill(st: &SettingsState<'_>, s: &Settings) {
    let chosen = s.torrent_bind_adapter.as_deref();
    let names = adapter_names(chosen);
    let adapter = chosen
        .and_then(|n| names.iter().position(|x| x == n))
        .map_or(0, |i| i32::try_from(i + 1).unwrap_or(0));
    let mut adapters = vec![st.get_any_adapter()];
    adapters.extend(names.into_iter().map(SharedString::from));
    st.set_torrent_adapters(ModelRc::new(VecModel::from(adapters)));
    st.set_torrent_network(TorrentNetwork { adapter, ..network(s) });
}

fn network(s: &Settings) -> TorrentNetwork {
    let ip = s.torrent_announce_ip.trim();
    TorrentNetwork {
        adapter: 0,
        adapter_works: cfg!(target_os = "linux"),
        knows_public: cfg!(windows),
        frees_cache: cfg!(target_os = "linux"),
        natpmp: s.torrent_natpmp,
        on_public: s.torrent_map_public_networks,
        anonymous: s.torrent_anonymous,
        filter_trackers: s.torrent_ip_filter_trackers,
        public_trackers: s.torrent_public_trackers,
        release_cache: s.torrent_release_cache,
        filter_days: i32::from(s.torrent_ip_filter_days),
        open_files: i32::from(s.torrent_open_files),
        hashing_threads: i32::from(s.torrent_hashing_threads),
        file_limit: i32::from(s.torrent_file_limit_mib),
        depth: i32::from(s.torrent_bdecode_depth),
        items: at_most(s.torrent_bdecode_tokens / 1_000_000).max(1),
        announces: i32::from(s.torrent_max_http_announces),
        stop_secs: i32::from(s.torrent_stop_tracker_timeout_secs),
        filter_path: s.torrent_ip_filter_path.as_deref().unwrap_or_default().into(),
        filter_url: s.torrent_ip_filter_url.as_str().into(),
        extra_trackers: s.torrent_extra_trackers.as_str().into(),
        public_url: s.torrent_public_trackers_url.as_str().into(),
        announce_ip: s.torrent_announce_ip.as_str().into(),
        announce_ip_wrong: !ip.is_empty() && announce_address(ip).is_none(),
    }
}

pub fn set_text(s: &mut Settings, key: &str, text: &str) -> bool {
    match key {
        "torrent-filter-url" => text.trim().clone_into(&mut s.torrent_ip_filter_url),
        "torrent-extra-trackers" => text.clone_into(&mut s.torrent_extra_trackers),
        "torrent-public-url" => text.trim().clone_into(&mut s.torrent_public_trackers_url),
        "torrent-announce-ip" => text.trim().clone_into(&mut s.torrent_announce_ip),
        _ => return false,
    }
    true
}

pub fn set_bool(s: &mut Settings, key: &str, v: bool) -> bool {
    match key {
        "torrent-natpmp" => s.torrent_natpmp = v,
        "torrent-on-public" => s.torrent_map_public_networks = v,
        "torrent-anonymous" => s.torrent_anonymous = v,
        "torrent-filter-trackers" => s.torrent_ip_filter_trackers = v,
        "torrent-public-trackers" => s.torrent_public_trackers = v,
        "torrent-release-cache" => s.torrent_release_cache = v,
        _ => return false,
    }
    true
}

pub fn set_int(s: &mut Settings, key: &str, v: i32) -> bool {
    let small = |lo: i32, hi: i32| u8::try_from(v.clamp(lo, hi)).unwrap_or_default();
    let wide = |lo: i32, hi: i32| u16::try_from(v.clamp(lo, hi)).unwrap_or_default();
    match key {
        "torrent-adapter" => {
            let mut names = adapter_names(s.torrent_bind_adapter.as_deref()).into_iter();
            s.torrent_bind_adapter = usize::try_from(v - 1).ok().and_then(|i| names.nth(i));
        }
        "torrent-filter-days" => s.torrent_ip_filter_days = small(1, 30),
        "torrent-open-files" => s.torrent_open_files = wide(0, 1024),
        "torrent-hashing-threads" => s.torrent_hashing_threads = small(0, 16),
        "torrent-file-limit" => s.torrent_file_limit_mib = wide(1, 512),
        "torrent-depth" => s.torrent_bdecode_depth = wide(10, 200),
        "torrent-items" => s.torrent_bdecode_tokens = v.clamp(1, 100).unsigned_abs() * 1_000_000,
        "torrent-announces" => s.torrent_max_http_announces = wide(8, 256),
        "torrent-stop-secs" => s.torrent_stop_tracker_timeout_secs = small(1, 30),
        _ => return false,
    }
    true
}

pub fn reset_connection(s: &mut Settings, d: &Settings) {
    s.torrent_bind_adapter.clone_from(&d.torrent_bind_adapter);
    s.torrent_incoming = d.torrent_incoming;
    s.torrent_port = d.torrent_port;
    s.torrent_natpmp = d.torrent_natpmp;
    s.torrent_upnp = d.torrent_upnp;
    s.torrent_map_public_networks = d.torrent_map_public_networks;
    s.torrent_max_peers_per_torrent = d.torrent_max_peers_per_torrent;
}

pub fn reset_bittorrent(s: &mut Settings, d: &Settings) {
    s.torrent_anonymous = d.torrent_anonymous;
    s.torrent_announce_ip.clone_from(&d.torrent_announce_ip);
    s.torrent_extra_trackers.clone_from(&d.torrent_extra_trackers);
    s.torrent_public_trackers = d.torrent_public_trackers;
    s.torrent_public_trackers_url.clone_from(&d.torrent_public_trackers_url);
    s.torrent_ip_filter_path.clone_from(&d.torrent_ip_filter_path);
    s.torrent_ip_filter_url.clone_from(&d.torrent_ip_filter_url);
    s.torrent_ip_filter_days = d.torrent_ip_filter_days;
    s.torrent_ip_filter_trackers = d.torrent_ip_filter_trackers;
    s.torrent_open_files = d.torrent_open_files;
    s.torrent_hashing_threads = d.torrent_hashing_threads;
    s.torrent_release_cache = d.torrent_release_cache;
    s.torrent_file_limit_mib = d.torrent_file_limit_mib;
    s.torrent_bdecode_depth = d.torrent_bdecode_depth;
    s.torrent_bdecode_tokens = d.torrent_bdecode_tokens;
    s.torrent_max_http_announces = d.torrent_max_http_announces;
    s.torrent_stop_tracker_timeout_secs = d.torrent_stop_tracker_timeout_secs;
}

#[cfg(feature = "torrent")]
mod status {
    use saganak_i18n::Texts;
    use saganak_service::torrent::{IpFilterStatus, PublicTrackersStatus};

    use crate::TorrentLists;
    use crate::list::added_date;

    /// Why a list couldn't be read, and what torrents do meanwhile.
    fn failed(t: &Texts, error: Option<&str>, in_use: bool, without: &str) -> String {
        error.map_or_else(String::new, |e| {
            let then = t.get(if in_use { "torrent_list_kept" } else { without }, &[]);
            format!("{} {then}", t.get("torrent_list_failed", &[&e]))
        })
    }

    pub fn lists(
        t: &Texts,
        filter: Option<&IpFilterStatus>,
        blocked: u64,
        trackers: Option<&PublicTrackersStatus>,
    ) -> TorrentLists {
        let mut out = TorrentLists::default();
        if let Some(f) = filter {
            let mut line = f.read_at.map_or_else(String::new, |at| {
                t.get("torrent_filter_read", &[&f.ranges, &added_date(at)])
            });
            if f.bad_lines > 0 && !line.is_empty() {
                line = format!("{line} · {}", t.get("torrent_filter_bad", &[&f.bad_lines]));
            }
            if blocked > 0 {
                line = format!("{line} · {}", t.get("torrent_filter_blocked", &[&blocked]));
            }
            out.filter_line = line.into();
            out.filter_error = failed(t, f.error.as_deref(), f.read_at.is_some(), "torrent_filter_without").into();
            out.filter_busy = f.reading;
            out.filter_set = true;
        }
        if let Some(p) = trackers {
            let line = p.read_at.map_or_else(String::new, |at| {
                t.get("torrent_trackers_read", &[&p.count, &added_date(at)])
            });
            out.trackers_line = line.into();
            out.trackers_error = failed(t, p.error.as_deref(), p.read_at.is_some(), "torrent_trackers_without").into();
            out.trackers_busy = p.reading;
            out.trackers_set = true;
        }
        out
    }
}

impl Presenter {
    /// What the port and the lists are doing, while their pages are open.
    #[cfg(feature = "torrent")]
    pub(super) fn refresh_torrent_network(&self) {
        let Some(w) = self.settings_window() else { return };
        let t = saganak_i18n::texts();
        let st = w.global::<SettingsState>();
        let engine = self.service.torrent_status();
        let line = super::torrent_settings::engine_line(&t, engine.as_ref(), self.service.port_mapping());
        st.set_torrent_engine(line.into());
        st.set_torrent_lists(status::lists(
            &t,
            self.service.ip_filter_status().as_ref(),
            engine.map_or(0, |e| e.blocked),
            self.service.public_trackers_status().as_ref(),
        ));
    }

    #[cfg(feature = "torrent")]
    pub(super) fn torrent_list_update(&self, trackers: bool) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            if trackers {
                service.refresh_public_trackers().await;
            } else {
                service.refresh_ip_filter().await;
            }
            super::later(|p| p.refresh_torrent_network());
        });
    }

    pub(super) fn torrent_filter_file(&self, choose: bool) {
        if !choose {
            self.service.update_settings(|s| s.torrent_ip_filter_path = None);
            return;
        }
        let Some(w) = self.settings_window() else { return };
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter("", &["dat", "p2p", "p2b", "txt", "gz", "zip", "cidr", "netset"])
            .add_filter("*", &["*"]);
        pick(w.window(), dialog, Ask::File, |p, path| {
            let path = path.display().to_string();
            p.service.update_settings(|s| s.torrent_ip_filter_path = Some(path));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stay_in_range_and_a_wrong_address_is_shown() {
        let mut s = Settings::default();
        assert!(set_int(&mut s, "torrent-items", 900));
        assert_eq!(s.torrent_bdecode_tokens, 100_000_000);
        assert!(set_int(&mut s, "torrent-stop-secs", 0));
        assert_eq!(s.torrent_stop_tracker_timeout_secs, 1);
        assert!(set_int(&mut s, "torrent-adapter", 0));
        assert_eq!(s.torrent_bind_adapter, None);
        assert!(!set_int(&mut s, "nothing", 0));
        assert!(!network(&s).announce_ip_wrong);
        assert!(set_text(&mut s, "torrent-announce-ip", " 1.2.3 "));
        assert!(network(&s).announce_ip_wrong);
        reset_bittorrent(&mut s, &Settings::default());
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn a_missing_adapter_stays_in_the_list() {
        let names = adapter_names(Some("wg-gone"));
        assert!(names.iter().any(|n| n == "wg-gone"));
    }

    #[cfg(feature = "torrent")]
    #[test]
    fn an_unreadable_list_says_what_happens_now() {
        let t = saganak_i18n::Texts::new("en");
        let mut filter = saganak_service::torrent::IpFilterStatus::default();
        filter.error = Some("HTTP 404".into());
        let shown = status::lists(&t, Some(&filter), 0, None);
        assert!(shown.filter_error.contains("run without"), "{}", shown.filter_error);
        assert!(shown.filter_line.is_empty() && !shown.trackers_set);
        filter.read_at = Some(0);
        filter.ranges = 7;
        let shown = status::lists(&t, Some(&filter), 3, None);
        assert!(shown.filter_error.contains("still used"), "{}", shown.filter_error);
        assert!(shown.filter_line.starts_with('7') && shown.filter_line.contains('3'));
    }
}
