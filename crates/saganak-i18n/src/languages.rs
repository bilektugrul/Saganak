//! The languages the app knows, from `i18n/languages.tsv`, and picking one of them.

#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    /// A lower-case tag with no more parts than needed, such as "pt-br".
    pub code: &'static str,
    pub english: &'static str,
    pub native: &'static str,
    pub rtl: bool,
    /// The language whose texts stand in for missing ones before English does.
    pub parent: Option<&'static str>,
    /// The value of a PO file's `Plural-Forms` header.
    pub plural_forms: &'static str,
    pub decimal: char,
    /// How a percentage is written, with `{}` for the number.
    pub percent: &'static str,
    /// Comma-separated fonts to prefer; empty for the system's choice.
    pub font: &'static str,
    /// Other tags systems use for it.
    pub aliases: &'static [&'static str],
    /// Whether Android has a resource folder name for it.
    pub on_android: bool,
    pub hidden: bool,
}

pub static LANGUAGES: &[Language] = include!(concat!(env!("OUT_DIR"), "/languages.rs"));

pub fn find(code: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|l| l.code == code)
}

pub fn english() -> &'static Language {
    find("en").expect("the table has English")
}

fn named(tag: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|l| l.code == tag || l.aliases.contains(&tag))
}

/// The first language of `wanted` (tags as systems write them, most preferred first) that `usable` accepts, else
/// English. A language that isn't usable gives way to its parent, never to another script.
pub fn negotiate<T: AsRef<str>>(
    wanted: impl IntoIterator<Item = T>,
    usable: impl Fn(&Language) -> bool,
) -> &'static Language {
    for tag in wanted {
        let tag = tag.as_ref();
        let tag = tag.split(['.', '@']).next().unwrap_or_default();
        let tag = tag.replace('_', "-").to_ascii_lowercase();
        let mut rest = tag.as_str();
        let mut found = named(rest);
        while found.is_none()
            && let Some((shorter, _)) = rest.rsplit_once('-')
        {
            rest = shorter;
            found = named(rest);
        }
        while let Some(language) = found {
            if usable(language) {
                return language;
            }
            found = language.parent.and_then(find);
        }
    }
    english()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn system_tags_lead_to_languages() {
        for (tag, code) in [
            ("tr_TR.UTF-8", "tr"),
            ("pt-BR", "pt-br"),
            ("pt-PT", "pt"),
            ("pt-AO", "pt"),
            ("de-CH", "de"),
            ("es-ES", "es"),
            ("es-AR", "es-mx"),
            ("es-419", "es-mx"),
            ("zh", "zh-hans"),
            ("zh-SG", "zh-hans"),
            ("zh-Hans-CN", "zh-hans"),
            ("zh-TW", "zh-hant"),
            ("zh-Hant-HK", "zh-hant"),
            ("sr-RS", "sr"),
            ("sr-Latn-RS", "sr-latn"),
            ("sr_RS@latin", "sr"),
            ("no", "nb"),
            ("nb-NO", "nb"),
            ("iw", "he"),
            ("in-ID", "id"),
            ("tl-PH", "fil"),
            ("ca-ES", "ca"),
            ("ca-ES-valencia", "ca-es-valencia"),
            ("C.UTF-8", "en"),
            ("POSIX", "en"),
            ("xx", "en"),
            ("", "en"),
        ] {
            assert_eq!(negotiate([tag], |_| true).code, code, "{tag}");
        }
        assert_eq!(negotiate(["xx", "tr-TR"], |_| true).code, "tr");
    }

    #[test]
    fn unusable_languages_give_way_to_their_parent_or_the_next_wish() {
        let without = |code: &'static str| move |l: &Language| l.code != code;
        assert_eq!(negotiate(["pt-BR"], without("pt-br")).code, "pt");
        assert_eq!(negotiate(["de", "fr"], without("de")).code, "fr");
        assert_eq!(negotiate(["sr-Latn"], without("sr-latn")).code, "en");
        assert_eq!(negotiate(["de"], without("de")).code, "en");
    }

    #[test]
    fn the_table_is_sound() {
        let mut seen = HashSet::new();
        for l in LANGUAGES {
            for tag in std::iter::once(&l.code).chain(l.aliases) {
                assert!(seen.insert(*tag), "{tag} is there twice");
                assert_eq!(*tag, tag.to_ascii_lowercase());
            }
            assert!(l.parent.is_none_or(|p| find(p).is_some()), "{}", l.code);
            assert!(l.percent.contains("{}"), "{}", l.code);
            assert!(!l.native.is_empty() && !l.english.is_empty());
        }
        let rtl: Vec<&str> = LANGUAGES.iter().filter(|l| l.rtl).map(|l| l.code).collect();
        assert_eq!(rtl, ["ar", "fa", "he", "ug", "ur"]);
    }
}
