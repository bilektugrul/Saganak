//! The questions whether Windows may let torrent peers and other devices in, and the rule's row in the settings.

use super::{Presenter, later};
use crate::os::firewall;

const NO_RULE: i32 = 1;
const RULE: i32 = 2;

impl Presenter {
    /// Asks once, when torrents first run; until then nobody can connect to them.
    #[cfg(feature = "torrent")]
    pub(super) fn maybe_ask_firewall(&self) {
        let Some(w) = self.window().filter(|w| !w.get_firewall_ask()) else {
            return;
        };
        if super::desktop::visible() && self.service.firewall_question() {
            w.set_firewall_devices(false);
            w.set_firewall_ask(true);
        }
    }

    /// Asks when other devices should reach this computer and Windows has no rule for it, over the settings when they are
    /// open.
    pub(super) fn maybe_ask_device_firewall(&self) {
        self.rt.spawn_blocking(|| {
            if std::env::current_exe().is_ok_and(|exe| !firewall::rule_present(&exe)) {
                later(|p| {
                    if let Some(w) = p.settings_window() {
                        w.set_firewall_ask(true);
                    } else if let Some(w) = p.window().filter(|w| !w.get_firewall_ask()) {
                        w.set_firewall_devices(true);
                        w.set_firewall_ask(true);
                    }
                });
            }
        });
    }

    pub(super) fn answer_device_firewall(&self, allow: bool) {
        if let Some(w) = self.settings_window() {
            w.set_firewall_ask(false);
        }
        if allow {
            #[cfg(feature = "torrent")]
            self.service.answer_firewall();
            self.change_firewall_rule(true);
        }
    }

    pub(super) fn answer_firewall(&self, allow: bool) {
        let Some(w) = self.window() else { return };
        w.set_firewall_ask(false);
        #[cfg(feature = "torrent")]
        if allow || !w.get_firewall_devices() {
            self.service.answer_firewall();
        }
        if allow {
            self.change_firewall_rule(true);
        }
    }

    pub(super) fn change_firewall_rule(&self, add: bool) {
        self.with_settings(|st| st.set_firewall_working(true));
        self.rt.spawn_blocking(move || {
            if let Ok(exe) = std::env::current_exe() {
                let script = if add {
                    firewall::script(&exe)
                } else {
                    firewall::remove_script(&exe)
                };
                let _ = firewall::run_elevated(&script);
            }
            later(|p| p.refresh_firewall_rule());
        });
    }

    pub(super) fn refresh_firewall_rule(&self) {
        self.rt.spawn_blocking(|| {
            let present = std::env::current_exe().is_ok_and(|exe| firewall::rule_present(&exe));
            later(move |p| {
                p.with_settings(|st| {
                    st.set_firewall_rule(if present { RULE } else { NO_RULE });
                    st.set_firewall_working(false);
                });
            });
        });
    }
}
