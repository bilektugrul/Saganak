use saganak_i18n::tiers::{self, Tier};
use saganak_i18n::{Language, Texts};

/// A language the app can be shown in.
#[derive(Debug, uniffi::Record)]
pub struct FfiLanguage {
    pub tag: String,
    /// Its own name for itself.
    pub name: String,
    pub english: String,
    /// How much is translated, in percent.
    pub share: u32,
    pub complete: bool,
    /// Whether a machine wrote part of it and nobody has read that yet.
    pub machine: bool,
    /// The people who translated it and want to be named.
    pub translators: Vec<String>,
}

impl From<&Language> for FfiLanguage {
    fn from(l: &Language) -> Self {
        Self {
            tag: l.code.to_owned(),
            name: l.native.to_owned(),
            english: l.english.to_owned(),
            share: tiers::percent(l),
            complete: tiers::tier(l) == Tier::Complete,
            machine: tiers::by_machine(l),
            translators: tiers::translators(l).iter().map(ToString::to_string).collect(),
        }
    }
}

#[uniffi::export]
pub fn languages() -> Vec<FfiLanguage> {
    tiers::offered()
        .into_iter()
        .filter(|l| l.on_android)
        .map(Into::into)
        .collect()
}

/// The app's language for a system tag such as "tr-TR".
#[uniffi::export]
pub fn language_of(tag: String) -> String {
    Texts::new(&tag).language().to_owned()
}

/// Writes the log, the notifications and the errors in the language of `tag` from now on.
#[uniffi::export]
pub fn set_language(tag: String) {
    saganak_i18n::set_language(&tag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_the_languages_with_their_state() {
        let list = languages();
        let tr = list.iter().find(|l| l.tag == "tr").unwrap();
        assert_eq!((tr.name.as_str(), tr.complete, tr.machine), ("Türkçe", true, false));
        assert!(list.iter().any(|l| l.tag == "en"));
        assert_eq!(language_of("tr-TR".into()), "tr");
        assert_eq!(language_of("xx".into()), "en");
    }
}
