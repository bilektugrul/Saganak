//! Site rules in the settings screen: the list, switching rules on and off, and the edit dialog.

use saganak_domain::download::StorageKind;
use saganak_domain::format;
use saganak_domain::queues::Queue;
use saganak_domain::settings::Settings;
use saganak_domain::site_rules::{self, RuleFolder, SiteRule};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::Presenter;
use crate::{QueueItem, RuleItem, SettingsState};

pub fn fill(st: &SettingsState<'_>, s: &Settings, decimal: char) {
    st.set_queues(ModelRc::new(VecModel::from(
        s.queues
            .iter()
            .map(|q| QueueItem {
                name: q.name.as_str().into(),
                max: i32::from(q.max_concurrent),
                running: !q.paused,
            })
            .collect::<Vec<_>>(),
    )));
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
        let Some(w) = self.window() else { return };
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
        let Some(w) = self.window() else { return };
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
        let Some(w) = self.window() else { return };
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            w.global::<SettingsState>()
                .set_rule_folder(dir.display().to_string().into());
        }
    }

    pub(super) fn rule_clear_folder(&self) {
        let Some(w) = self.window() else { return };
        w.global::<SettingsState>().set_rule_folder(SharedString::new());
    }

    pub(super) fn rule_save(&self) {
        let Some(w) = self.window() else { return };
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

    pub(super) fn queue_add(&self) {
        let Some(w) = self.window() else { return };
        let st = w.global::<SettingsState>();
        let name = st.get_new_queue().trim().to_owned();
        if name.is_empty() || self.settings.borrow().queues.iter().any(|q| q.name == name) {
            return;
        }
        st.set_new_queue(SharedString::new());
        self.service.update_settings(|s| s.queues.push(Queue::new(&name)));
    }

    pub(super) fn queue_max(&self, i: i32, delta: i32) {
        let Ok(i) = usize::try_from(i) else { return };
        self.service.update_settings(|s| {
            if let Some(q) = s.queues.get_mut(i) {
                q.max_concurrent = u8::try_from((i32::from(q.max_concurrent) + delta).clamp(1, 10)).unwrap_or(1);
            }
        });
    }

    pub(super) fn queue_toggle(&self, i: i32, running: bool) {
        let Ok(i) = usize::try_from(i) else { return };
        self.service.update_settings(|s| {
            if let Some(q) = s.queues.get_mut(i) {
                q.paused = !running;
            }
        });
    }

    pub(super) fn queue_delete(&self, i: i32) {
        let Ok(i) = usize::try_from(i) else { return };
        let Some(name) = self.settings.borrow().queues.get(i).map(|q| q.name.clone()) else {
            return;
        };
        let ids: Vec<_> = self
            .service
            .downloads()
            .into_iter()
            .filter(|d| d.queue.as_deref() == Some(name.as_str()))
            .map(|d| d.id)
            .collect();
        self.service.set_queue(&ids, None);
        self.service.update_settings(|s| s.queues.retain(|q| q.name != name));
    }
}
