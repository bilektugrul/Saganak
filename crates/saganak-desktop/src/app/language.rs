//! Choosing the app's language and changing it while the app runs.

use saganak_domain::log::{LogCategory, LogLevel};
use saganak_i18n::own::{self, Missing};
use saganak_i18n::tiers::{self, Tier};
use saganak_i18n::{Language, Texts, texts};
use saganak_service::Logger;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::Presenter;
use super::settings_search::fold;
use crate::{LanguageRow, LanguageState};

const GUIDE: &str = "https://github.com/bilektugrul/Saganak/blob/master/TRANSLATING.md";

/// Reads the translators' own files, `translations/<code>.po` in the data folder; returns the lines that can't be read.
pub fn load_translations() -> Vec<(String, Vec<usize>)> {
    own::load(&crate::platform::data_dir().join("translations"))
}

pub fn log_unread(log: &Logger, unread: Vec<(String, Vec<usize>)>) {
    for (file, lines) in unread {
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        let message = texts().get("log_translation_lines", &[&file]);
        log.log(
            LogLevel::Warn,
            LogCategory::System,
            None,
            &message,
            Some(&lines.join(", ")),
        );
    }
}

fn row(language: &Language, selected: bool) -> LanguageRow {
    LanguageRow {
        code: language.code.into(),
        name: language.native.into(),
        english: language.english.into(),
        share: i32::try_from(tiers::percent(language)).unwrap_or(0),
        complete: tiers::tier(language) == Tier::Complete && !language.rtl,
        machine: tiers::by_machine(language),
        selected,
    }
}

/// The languages whose name has the typed words, after the system's own when nothing is typed.
fn rows(typed: &str, chosen: Option<&str>, system: &Language) -> Vec<LanguageRow> {
    let typed = fold(typed.trim());
    let matching = tiers::offered()
        .into_iter()
        .filter(|l| [l.native, l.english, l.code].iter().any(|n| fold(n).contains(&typed)))
        .map(|l| row(l, chosen == Some(l.code)));
    let first = typed.is_empty().then(|| LanguageRow {
        code: "".into(),
        ..row(system, chosen.is_none())
    });
    first.into_iter().chain(matching).collect()
}

impl Presenter {
    /// The saved language, unless the app doesn't offer it any more.
    fn chosen_language(&self) -> Option<&'static str> {
        let tag = self.settings.borrow().language.clone()?;
        Some(Texts::new(&tag).language())
    }

    pub(super) fn show_language(&self) {
        if let Some(main) = self.window() {
            crate::locale::dress(&main.global());
        }
        let Some(w) = self.settings_window() else { return };
        let st = w.global::<LanguageState>();
        st.set_automatic(self.chosen_language().is_none());
        st.set_name(texts().name().into());
        let people = saganak_i18n::languages::find(texts().language()).map_or(&[][..], tiers::translators);
        st.set_translators(people.join(", ").into());
        st.set_own(own::any());
        st.set_marking(own::marking());
    }

    pub(super) fn open_languages(&self) {
        self.search_languages("");
        if let Some(w) = self.settings_window() {
            w.global::<LanguageState>().set_open(true);
        }
    }

    pub(super) fn search_languages(&self, typed: &str) {
        let Some(w) = self.settings_window() else { return };
        let list = rows(typed, self.chosen_language(), crate::system_language());
        w.global::<LanguageState>().set_rows(ModelRc::new(VecModel::from(list)));
    }

    pub(super) fn pick_language(&self, code: &str) {
        self.service
            .update_settings(|s| s.language = Some(code.to_owned()).filter(|c| !c.is_empty()));
        if let Some(w) = self.settings_window() {
            w.global::<LanguageState>().set_open(false);
        }
    }

    pub(super) fn open_translation_guide() {
        crate::platform::open_url(GUIDE);
    }

    pub(super) fn mark_untranslated(&self, on: bool) {
        own::show_missing(if on { Missing::Marked } else { Missing::English });
        self.use_language(&crate::language(&self.settings.borrow()));
        self.refresh();
    }

    pub(super) fn reload_translations(&self) {
        log_unread(self.service.logger(), load_translations());
        self.use_language(&crate::language(&self.settings.borrow()));
        self.refresh();
        self.search_languages("");
    }

    /// Switches to the language in the settings. The interface's own texts follow by themselves; what is written here
    /// is what new settings don't paint again anyway.
    pub(super) fn follow_language(&self) {
        let tag = crate::language(&self.settings.borrow());
        if Texts::new(&tag).language() == texts().language() {
            return;
        }
        self.use_language(&tag);
    }

    /// Writes everything on screen again from the translations as they are now.
    fn use_language(&self, tag: &str) {
        crate::locale::select(tag);
        self.show_language();
        self.paint_mini();
        self.repaint_add_window();
        self.dress_windows();
        self.requests_changed();
        self.devices_changed();
        self.refresh_extension_rows();
        self.refresh_torrent_status();
        self.refresh_stats();
        self.refresh_logs();
        self.show_detail_logs();
        #[cfg(windows)]
        self.rt.spawn_blocking(crate::os::explorer::follow_language);
    }
}

#[cfg(test)]
mod tests {
    use saganak_i18n::languages::find;

    use super::*;

    #[test]
    fn the_list_starts_with_the_system_and_can_be_searched() {
        let tr = find("tr").unwrap();
        let codes = |typed: &str, chosen| {
            rows(typed, chosen, tr)
                .iter()
                .map(|r| (r.code.to_string(), r.selected))
                .collect::<Vec<_>>()
        };
        let all = codes("", None);
        assert_eq!(all[0], (String::new(), true));
        assert!(all.contains(&("en".into(), false)) && all.contains(&("tr".into(), false)));
        assert_eq!(codes("TURKC", Some("tr")), [("tr".to_owned(), true)]);
        assert_eq!(codes("turkish", None), [("tr".to_owned(), false)]);
        assert_eq!(codes("no such language", None), []);
        assert_eq!(rows("", Some("tr"), tr)[0].name, "Türkçe");
    }
}
