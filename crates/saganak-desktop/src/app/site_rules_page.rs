//! Site rules in the settings screen: the list, switching rules on and off, and the edit dialog.

use saganak_domain::download::StorageKind;
use saganak_domain::format;
use saganak_domain::settings::Settings;
use saganak_domain::site_rules::{self, RuleFolder, SiteRule};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::Presenter;
use super::pick::{Ask, pick};
use crate::{RuleItem, SettingsState};

pub fn fill(st: &SettingsState<'_>, s: &Settings, decimal: char) {
    st.set_rules(ModelRc::new(VecModel::from(
        s.site_rules
            .iter()
            .map(|r| RuleItem {
                site: r.site.as_str().into(),
                enabled: r.enabled,
                connections: r.connections.map_or(0, i32::from),
                speed: r
                    .speed_limit
                    .map_or_else(String::new, |b| format::speed(b, s.speed_in_bits, decimal))
                    .into(),
                agent: r.user_agent.is_some(),
                referer: r.referer.is_some(),
                folder: r
                    .folder
                    .as_ref()
                    .map_or_else(SharedString::new, |f| f.dir_ref.as_str().into()),
                browser: r.browser_tls,
            })
            .collect::<Vec<_>>(),
    )));
}

fn blank(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn number(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok().filter(|n| *n > 0)
}

impl Presenter {
    pub(super) fn rule_edit(&self, i: i32) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let rule = usize::try_from(i)
            .ok()
            .and_then(|i| self.settings.borrow().site_rules.get(i).cloned());
        st.set_rule_index(if rule.is_some() { i } else { -1 });
        let r = rule.unwrap_or_default();
        let text = |v: Option<String>| v.map_or_else(SharedString::new, Into::into);
        st.set_rule_site(r.site.as_str().into());
        st.set_rule_connections(text(r.connections.map(|n| n.to_string())));
        st.set_rule_speed(text(r.speed_limit.map(|b| (b / 1024).to_string())));
        st.set_rule_agent(text(r.user_agent));
        st.set_rule_referer(text(r.referer));
        st.set_rule_folder(text(r.folder.map(|f| f.dir_ref)));
        st.set_rule_browser(r.browser_tls);
        st.set_rule_site_taken(false);
        st.set_editing_rule(true);
    }

    pub(super) fn rule_site_edited(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let site = site_rules::normalize(&st.get_rule_site());
        let index = usize::try_from(st.get_rule_index()).ok();
        let taken = self
            .settings
            .borrow()
            .site_rules
            .iter()
            .enumerate()
            .any(|(j, r)| Some(j) != index && r.site == site);
        st.set_rule_site_taken(taken);
    }

    pub(super) fn rule_pick_folder(&self) {
        let Some(w) = self.settings_window() else { return };
        let rule = w.global::<SettingsState>().get_rule_index();
        pick(w.window(), rfd::AsyncFileDialog::new(), Ask::Folder, move |p, dir| {
            let Some(w) = p.settings_window() else { return };
            let st = w.global::<SettingsState>();
            if st.get_editing_rule() && st.get_rule_index() == rule {
                st.set_rule_folder(dir.display().to_string().into());
            }
        });
    }

    pub(super) fn rule_clear_folder(&self) {
        let Some(w) = self.settings_window() else { return };
        w.global::<SettingsState>().set_rule_folder(SharedString::new());
    }

    pub(super) fn rule_save(&self) {
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<SettingsState>();
        let site = site_rules::normalize(&st.get_rule_site());
        if site.is_empty() || st.get_rule_site_taken() {
            return;
        }
        let index = usize::try_from(st.get_rule_index()).ok();
        let enabled = index
            .and_then(|i| self.settings.borrow().site_rules.get(i).map(|r| r.enabled))
            .unwrap_or(true);
        let rule = SiteRule {
            site,
            enabled,
            connections: number(&st.get_rule_connections()).and_then(|n| u16::try_from(n.min(32)).ok()),
            speed_limit: number(&st.get_rule_speed()).map(|kb| kb * 1024),
            user_agent: blank(&st.get_rule_agent()),
            referer: blank(&st.get_rule_referer()),
            folder: blank(&st.get_rule_folder()).map(|dir_ref| RuleFolder {
                kind: StorageKind::Path,
                dir_ref,
            }),
            browser_tls: st.get_rule_browser(),
        };
        st.set_editing_rule(false);
        self.service
            .update_settings(|s| match index.filter(|i| *i < s.site_rules.len()) {
                Some(i) => s.site_rules[i] = rule,
                None => s.site_rules.push(rule),
            });
    }

    pub(super) fn rule_toggle(&self, i: i32, on: bool) {
        let Ok(i) = usize::try_from(i) else { return };
        self.service.update_settings(|s| {
            if let Some(r) = s.site_rules.get_mut(i) {
                r.enabled = on;
            }
        });
    }

    pub(super) fn rule_delete(&self, i: i32) {
        let Ok(i) = usize::try_from(i) else { return };
        self.service.update_settings(|s| {
            if i < s.site_rules.len() {
                s.site_rules.remove(i);
            }
        });
    }
}
