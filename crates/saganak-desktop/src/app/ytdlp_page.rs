//! The yt-dlp settings page: what is installed, its channel, updates and Node.js.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use saganak_domain::settings::{HelperChannel, Settings, UpdateCheck, VideoContainer};
use saganak_helpers::{Helper, Source};
use saganak_i18n::texts;
use saganak_service::{ChannelChange, HelperStatus, HelperVersion};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::pick::{Ask, pick};
use super::{Presenter, later};
use crate::SettingsState;

pub const HEIGHTS: [u32; 7] = [0, 2160, 1440, 1080, 720, 480, 360];
pub const CHANNELS: [HelperChannel; 3] = [HelperChannel::Stable, HelperChannel::Nightly, HelperChannel::Master];
pub const CHECKS: [UpdateCheck; 4] = [
    UpdateCheck::EveryStart,
    UpdateCheck::Daily,
    UpdateCheck::Weekly,
    UpdateCheck::Never,
];

thread_local! {
    /// The versions listed for pinning, and the channel change waiting for the user to allow an older version.
    static VERSIONS: RefCell<Vec<HelperVersion>> = const { RefCell::new(Vec::new()) };
    static WAITING: RefCell<Option<(HelperChannel, Option<String>)>> = const { RefCell::new(None) };
}

fn index_of<T: PartialEq>(list: &[T], value: &T) -> i32 {
    list.iter()
        .position(|x| x == value)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(0)
}

/// Puts the video and yt-dlp settings into the page.
pub fn fill(st: &SettingsState<'_>, s: &Settings) {
    st.set_video_height(index_of(&HEIGHTS, &s.video_max_height));
    st.set_video_compatible(s.video_compatible);
    st.set_video_language(s.video_audio_language.as_str().into());
    st.set_video_subtitle_languages(s.video_subtitle_languages.as_str().into());
    st.set_video_auto_subtitles(s.video_auto_subtitles);
    st.set_video_subtitles_beside(s.video_subtitles_beside);
    st.set_video_container(i32::from(s.video_container == VideoContainer::Mkv));
    st.set_ytdlp_channel(index_of(&CHANNELS, &s.ytdlp_channel));
    st.set_ytdlp_pinned(s.ytdlp_pinned.clone().unwrap_or_default().into());
    st.set_ytdlp_check(index_of(&CHECKS, &s.ytdlp_check));
    st.set_ytdlp_auto_update(s.ytdlp_auto_update);
    st.set_ytdlp_update_on_failure(s.ytdlp_update_on_failure);
    st.set_ytdlp_check_metered(s.ytdlp_check_metered);
    st.set_ytdlp_notify(s.ytdlp_notify_update);
    st.set_ytdlp_use_config(s.ytdlp_use_config);
    st.set_ytdlp_extra_args(s.ytdlp_extra_args.as_str().into());
    st.set_ytdlp_extra_error(
        saganak_ytdlp::extra_args(&s.ytdlp_extra_args)
            .err()
            .map_or_default(|bad| bad.join(", "))
            .into(),
    );
    st.set_ytdlp_timeout(i32::from(s.ytdlp_timeout_secs));
    st.set_ytdlp_cache(i32::from(s.ytdlp_cache_minutes));
    st.set_ytdlp_verbose(s.ytdlp_verbose);
}

pub fn set_bool(s: &mut Settings, key: &str, v: bool) -> bool {
    match key {
        "video-compatible" => s.video_compatible = v,
        "video-auto-subtitles" => s.video_auto_subtitles = v,
        "video-subtitles-beside" => s.video_subtitles_beside = v,
        "ytdlp-auto-update" => s.ytdlp_auto_update = v,
        "ytdlp-update-on-failure" => s.ytdlp_update_on_failure = v,
        "ytdlp-check-metered" => s.ytdlp_check_metered = v,
        "ytdlp-notify" => s.ytdlp_notify_update = v,
        "ytdlp-use-config" => s.ytdlp_use_config = v,
        "ytdlp-verbose" => s.ytdlp_verbose = v,
        _ => return false,
    }
    true
}

pub fn set_int(s: &mut Settings, key: &str, v: i32) -> bool {
    let at = |list_len: usize| usize::try_from(v).ok().filter(|i| *i < list_len);
    match key {
        "video-height" => s.video_max_height = at(HEIGHTS.len()).map_or(0, |i| HEIGHTS[i]),
        "video-container" => {
            s.video_container = if v == 1 {
                VideoContainer::Mkv
            } else {
                VideoContainer::Mp4
            };
        }
        "ytdlp-check" => s.ytdlp_check = at(CHECKS.len()).map_or(UpdateCheck::Daily, |i| CHECKS[i]),
        "ytdlp-timeout" => s.ytdlp_timeout_secs = u16::try_from(v.clamp(30, 300)).unwrap_or(120),
        "ytdlp-cache" => s.ytdlp_cache_minutes = u16::try_from(v.clamp(0, 60)).unwrap_or(10),
        _ => return false,
    }
    true
}

pub fn set_text(s: &mut Settings, key: &str, v: &str) -> bool {
    match key {
        "video-language" => v.trim().to_lowercase().clone_into(&mut s.video_audio_language),
        "video-subtitle-languages" => v.trim().to_lowercase().clone_into(&mut s.video_subtitle_languages),
        "ytdlp-extra-args" => v.clone_into(&mut s.ytdlp_extra_args),
        _ => return false,
    }
    true
}

pub fn reset_video(s: &mut Settings, d: &Settings) {
    s.video_max_height = d.video_max_height;
    s.video_compatible = d.video_compatible;
    s.video_audio_language.clone_from(&d.video_audio_language);
    s.video_subtitle_languages.clone_from(&d.video_subtitle_languages);
    s.video_auto_subtitles = d.video_auto_subtitles;
    s.video_subtitles_beside = d.video_subtitles_beside;
    s.video_container = d.video_container;
}

pub fn reset_ytdlp(s: &mut Settings, d: &Settings) {
    s.ytdlp_auto_update = d.ytdlp_auto_update;
    s.ytdlp_check = d.ytdlp_check;
    s.ytdlp_update_on_failure = d.ytdlp_update_on_failure;
    s.ytdlp_check_metered = d.ytdlp_check_metered;
    s.ytdlp_notify_update = d.ytdlp_notify_update;
    s.ytdlp_use_config = d.ytdlp_use_config;
    s.ytdlp_extra_args.clone_from(&d.ytdlp_extra_args);
    s.ytdlp_timeout_secs = d.ytdlp_timeout_secs;
    s.ytdlp_cache_minutes = d.ytdlp_cache_minutes;
    s.ytdlp_verbose = d.ytdlp_verbose;
}

fn source_index(source: Option<&Source>) -> i32 {
    match source {
        Some(Source::Own) => 0,
        Some(Source::Chosen) => 1,
        Some(Source::System) => 2,
        None => 3,
    }
}

impl Presenter {
    /// Reads what is installed and fills the status card.
    pub(super) fn show_ytdlp(self: &Rc<Self>) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            let status = service.ytdlp_status().await;
            let node = service.node();
            let node_version = match &node {
                Some(n) if n.source == Source::Own => {
                    saganak_helpers::install::current_version(&service.helpers_dir(), Helper::Node)
                }
                Some(n) => saganak_helpers::process::version(&n.path).await,
                None => None,
            };
            later(move |p| p.ytdlp_status(&status, node.as_ref().map(|n| &n.source), node_version));
        });
    }

    fn ytdlp_status(&self, status: &HelperStatus, node: Option<&Source>, node_version: Option<String>) {
        let decimal = self.decimal();
        let checked = Self::checked_text(status);
        self.with_settings(|st| {
            st.set_ytdlp_source(source_index(status.found.as_ref().map(|f| &f.source)));
            st.set_ytdlp_version(status.version.clone().unwrap_or_default().into());
            st.set_ytdlp_path(
                status
                    .found
                    .as_ref()
                    .map_or_default(|f| f.path.display().to_string())
                    .into(),
            );
            st.set_ytdlp_checked(checked.into());
            st.set_ytdlp_warning(status.failures >= 3);
            st.set_ytdlp_latest(if status.update_available() {
                status.latest.clone().unwrap_or_default().into()
            } else {
                SharedString::new()
            });
            st.set_ytdlp_previous(status.previous.clone().unwrap_or_default().into());
            st.set_ytdlp_disk(saganak_domain::format::bytes(status.disk_bytes, decimal).into());
            st.set_node_source(source_index(node));
            st.set_node_version(node_version.unwrap_or_default().into());
        });
    }

    fn checked_text(status: &HelperStatus) -> String {
        if status.failures >= 3 {
            return texts().get("ytdlp_check_failed", &[&status.failures]);
        }
        let Some(at) = status.checked_at else {
            return String::new();
        };
        let minutes = (jiff::Timestamp::now().as_millisecond() - at).max(0) / 60_000;
        match minutes {
            0 => texts().get("ytdlp_checked_now", &[]),
            1..60 => texts().get("ytdlp_checked_minutes", &[&minutes]),
            60..1440 => texts().get("ytdlp_checked_hours", &[&(minutes / 60)]),
            _ => texts().get("ytdlp_checked_days", &[&(minutes / 1440)]),
        }
    }

    fn ytdlp_busy(&self, busy: bool, message: &str) {
        self.with_settings(|st| {
            st.set_ytdlp_busy(busy);
            st.set_ytdlp_progress(0.0);
            st.set_ytdlp_message(message.into());
        });
    }

    /// Installs `channel`'s newest yt-dlp (or `tag`), asking first when that is older than the one in use.
    pub(super) fn ytdlp_install(self: &Rc<Self>, channel: HelperChannel, tag: Option<String>, allow_older: bool) {
        self.ytdlp_busy(true, "");
        let service = self.service.clone();
        self.rt.spawn(async move {
            let result = service
                .install_ytdlp_from(channel, tag.as_deref(), allow_older, |done, total| {
                    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                    let fraction = if total > 0 {
                        (done as f64 / total as f64) as f32
                    } else {
                        0.0
                    };
                    later(move |p| p.with_settings(|st| st.set_ytdlp_progress(fraction)));
                })
                .await;
            later(move |p| {
                let message = match &result {
                    Ok(ChannelChange::Installed(v)) => texts().get("ytdlp_installed", &[v]),
                    Ok(ChannelChange::Unchanged(v)) => texts().get("ytdlp_newest", &[v]),
                    Ok(ChannelChange::Downgrade { from, to }) => {
                        WAITING.with(|w| *w.borrow_mut() = Some((channel, tag.clone())));
                        let name = Self::channel_name(channel);
                        let text = texts().get("ytdlp_downgrade", &[&name, to, from]);
                        p.with_settings(|st| st.set_ytdlp_downgrade(text.into()));
                        String::new()
                    }
                    Err(e) => texts().get("ytdlp_failed", &[&e.to_string()]),
                };
                if matches!(result, Ok(ChannelChange::Installed(_)))
                    && let Some(tag) = &tag
                {
                    let tag = tag.clone();
                    p.service.update_settings(|s| s.ytdlp_pinned = Some(tag));
                }
                p.ytdlp_busy(false, &message);
                p.show_ytdlp();
            });
        });
    }

    fn channel_name(channel: HelperChannel) -> String {
        let key = match channel {
            HelperChannel::Stable => "ytdlp_channel_stable",
            HelperChannel::Nightly => "ytdlp_channel_nightly",
            HelperChannel::Master => "ytdlp_channel_master",
        };
        texts().get(key, &[])
    }

    /// A channel was picked: it is saved and, for Sağanak's own copy, its newest version installed.
    pub(super) fn ytdlp_channel_picked(self: &Rc<Self>, index: i32) {
        let Some(channel) = usize::try_from(index).ok().and_then(|i| CHANNELS.get(i)).copied() else {
            return;
        };
        if self.settings.borrow().ytdlp_channel == channel {
            return;
        }
        self.service.update_settings(|s| {
            s.ytdlp_channel = channel;
            s.ytdlp_pinned = None;
        });
        VERSIONS.with(|v| v.borrow_mut().clear());
        self.with_settings(|st| st.set_ytdlp_versions(ModelRc::default()));
        if self.service.ytdlp().is_some_and(|f| f.source == Source::Own) {
            self.ytdlp_install(channel, None, false);
        }
    }

    pub(super) fn ytdlp_pin(self: &Rc<Self>, index: i32) {
        let Some(version) = VERSIONS.with(|v| usize::try_from(index).ok().and_then(|i| v.borrow().get(i).cloned()))
        else {
            return;
        };
        let channel = self.settings.borrow().ytdlp_channel;
        self.ytdlp_install(channel, Some(version.tag), true);
    }

    pub(super) fn ytdlp_action(self: &Rc<Self>, action: &str) {
        let channel = self.settings.borrow().ytdlp_channel;
        match action {
            "refresh" => self.show_ytdlp(),
            "install" | "update" => self.ytdlp_install(channel, None, false),
            "check" => self.ytdlp_check(),
            "rollback" => {
                let message = match self.service.roll_back_ytdlp() {
                    Ok(Some(v)) => {
                        self.service.update_settings(|s| s.ytdlp_pinned = None);
                        texts().get("ytdlp_back", &[&v])
                    }
                    Ok(None) => String::new(),
                    Err(e) => texts().get("ytdlp_failed", &[&e.to_string()]),
                };
                self.ytdlp_busy(false, &message);
                self.show_ytdlp();
            }
            "open-folder" => {
                if let Some(found) = self.service.ytdlp() {
                    crate::platform::show_in_folder(&found.path);
                }
            }
            "uninstall" => {
                let message = match self.service.uninstall_helper(Helper::YtDlp) {
                    Ok(()) => texts().get("ytdlp_removed", &[]),
                    Err(e) => e.to_string(),
                };
                self.ytdlp_busy(false, &message);
                self.show_ytdlp();
            }
            "load-versions" => self.ytdlp_versions(channel),
            "unpin" => {
                self.service.update_settings(|s| s.ytdlp_pinned = None);
                self.ytdlp_install(channel, None, false);
            }
            "confirm-downgrade" | "cancel-downgrade" => {
                self.with_settings(|st| st.set_ytdlp_downgrade(SharedString::new()));
                if let Some((channel, tag)) = WAITING.with(|w| w.borrow_mut().take())
                    && action == "confirm-downgrade"
                {
                    self.ytdlp_install(channel, tag, true);
                }
            }
            "use-own" => {
                self.service.update_settings(|s| s.ytdlp_path = None);
                if self.service.ytdlp().is_none_or(|f| f.source != Source::Own) {
                    self.ytdlp_install(channel, None, false);
                }
            }
            "use-system" => {
                if let Some(path) = saganak_helpers::locate::on_path(Helper::YtDlp.id()) {
                    let path = path.display().to_string();
                    self.service.update_settings(|s| s.ytdlp_path = Some(path));
                }
                self.show_ytdlp();
            }
            "choose" => self.choose_helper(Helper::YtDlp),
            "node-choose" => self.choose_helper(Helper::Node),
            "node-install" => self.node_install(),
            "node-uninstall" => {
                let message = match self.service.uninstall_helper(Helper::Node) {
                    Ok(()) => String::new(),
                    Err(e) => e.to_string(),
                };
                self.with_settings(|st| st.set_node_message(message.into()));
                self.show_ytdlp();
            }
            _ => {}
        }
    }

    fn ytdlp_check(self: &Rc<Self>) {
        self.ytdlp_busy(true, "");
        let service = self.service.clone();
        self.rt.spawn(async move {
            let result = service.check_ytdlp().await;
            later(move |p| {
                let message = match result {
                    Ok(Some(v)) => texts().get("ytdlp_installed", &[&v]),
                    Ok(None) => String::new(),
                    Err(e) => texts().get("ytdlp_check_error", &[&e.to_string()]),
                };
                p.ytdlp_busy(false, &message);
                p.show_ytdlp();
            });
        });
    }

    fn ytdlp_versions(self: &Rc<Self>, channel: HelperChannel) {
        self.ytdlp_busy(true, "");
        let service = self.service.clone();
        self.rt.spawn(async move {
            let result = service.ytdlp_versions(channel).await;
            later(move |p| match result {
                Ok(list) => {
                    let labels: Vec<SharedString> = list
                        .iter()
                        .map(|v| {
                            if v.published.is_empty() {
                                v.tag.as_str().into()
                            } else {
                                format!("{} · {}", v.tag, v.published).into()
                            }
                        })
                        .collect();
                    VERSIONS.with(|v| *v.borrow_mut() = list);
                    p.with_settings(|st| st.set_ytdlp_versions(ModelRc::new(VecModel::from(labels))));
                    p.ytdlp_busy(false, "");
                }
                Err(e) => {
                    let message = texts().get("ytdlp_versions_failed", &[&e.to_string()]);
                    p.ytdlp_busy(false, &message);
                }
            });
        });
    }

    /// Lets the user pick a yt-dlp or Node.js program; it is kept only if it answers to `--version`.
    fn choose_helper(self: &Rc<Self>, helper: Helper) {
        let Some(w) = self.settings_window() else { return };
        pick(w.window(), rfd::AsyncFileDialog::new(), Ask::File, move |p, path| {
            p.check_helper(helper, path);
        });
    }

    fn check_helper(&self, helper: Helper, path: PathBuf) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            let version = saganak_helpers::process::version(&path).await;
            later(move |p| {
                let Some(_) = version else {
                    let text = texts().get("ytdlp_not_runnable", &[]);
                    match helper {
                        Helper::YtDlp => p.ytdlp_busy(false, &text),
                        Helper::Node => p.with_settings(|st| st.set_node_message(text.into())),
                    }
                    return;
                };
                let path = path.display().to_string();
                service.update_settings(|s| match helper {
                    Helper::YtDlp => s.ytdlp_path = Some(path),
                    Helper::Node => s.node_path = Some(path),
                });
                p.show_ytdlp();
            });
        });
    }

    fn node_install(self: &Rc<Self>) {
        self.with_settings(|st| {
            st.set_node_busy(true);
            st.set_node_message(SharedString::new());
        });
        let service = self.service.clone();
        let decimal = self.decimal();
        self.rt.spawn(async move {
            let result = service
                .install_own_node(move |done, total| {
                    let text = format!(
                        "{} / {}",
                        saganak_domain::format::bytes(done, decimal),
                        saganak_domain::format::bytes(total, decimal)
                    );
                    later(move |p| p.with_settings(|st| st.set_node_message(text.into())));
                })
                .await;
            later(move |p| {
                let message = match result {
                    Ok(_) => {
                        p.service.update_settings(|s| s.node_path = None);
                        let version = saganak_helpers::install::current_version(&p.service.helpers_dir(), Helper::Node)
                            .unwrap_or_default();
                        texts().get("node_installed", &[&version])
                    }
                    Err(e) => texts().get("node_failed", &[&e.to_string()]),
                };
                p.with_settings(|st| {
                    st.set_node_busy(false);
                    st.set_node_message(message.into());
                });
                p.show_ytdlp();
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_resets_the_video_and_ytdlp_choices() {
        let mut s = Settings::default();
        assert!(set_int(&mut s, "video-height", 3));
        assert_eq!(s.video_max_height, 1080);
        assert!(set_int(&mut s, "ytdlp-timeout", 999));
        assert_eq!(s.ytdlp_timeout_secs, 300);
        assert!(set_int(&mut s, "ytdlp-check", 3));
        assert_eq!(s.ytdlp_check, UpdateCheck::Never);
        assert!(set_text(&mut s, "video-subtitle-languages", " TR, en "));
        assert_eq!(s.video_subtitle_languages, "tr, en");
        assert!(set_bool(&mut s, "ytdlp-verbose", true));
        assert!(!set_bool(&mut s, "unknown", true));
        let d = Settings::default();
        reset_video(&mut s, &d);
        reset_ytdlp(&mut s, &d);
        assert_eq!(s.video_max_height, 0);
        assert_eq!(s.ytdlp_check, UpdateCheck::Daily);
        assert!(!s.ytdlp_verbose);
    }
}
