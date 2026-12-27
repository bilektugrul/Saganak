//! Gives Slint the interface's texts in the app's language.

use std::borrow::Cow;
use std::sync::Arc;

use saganak_i18n::Texts;
use saganak_i18n::own::missing;
use slint::private_unstable_api::re_exports::SlintContext;

struct Interface(Arc<Texts>);

impl tr::Translator for Interface {
    fn translate<'a>(&'a self, string: &'a str, context: Option<&'a str>) -> Cow<'a, str> {
        let text = self.0.ui(context.unwrap_or_default(), string, None);
        text.map_or_else(|| missing(self.0.language(), string), Cow::Borrowed)
    }

    fn ntranslate<'a>(&'a self, n: u64, singular: &'a str, plural: &'a str, context: Option<&'a str>) -> Cow<'a, str> {
        let text = self.0.ui(context.unwrap_or_default(), singular, Some(n));
        text.map_or_else(
            || missing(self.0.language(), if n == 1 { singular } else { plural }),
            Cow::Borrowed,
        )
    }
}

/// Whether to mirror the interface in a language written from left to right, to look at it before there is a
/// translation: `SAGANAK_PSEUDO=rtl`.
fn mirrored() -> bool {
    std::env::var_os("SAGANAK_PSEUDO").is_some_and(|v| v == "rtl")
}

/// Gives a window the direction and the fonts of the language.
pub fn dress(locale: &crate::Locale<'_>) {
    let texts = saganak_i18n::texts();
    locale.set_rtl(texts.rtl() || mirrored());
    locale.set_font(texts.font().into());
}

/// Switches the interface and everything the core writes to the language of `tag`. The interface follows once a
/// window exists.
pub fn select(tag: &str) {
    saganak_i18n::set_language(tag);
    let texts = saganak_i18n::texts();
    if let Some(context) = SlintContext::current() {
        context.set_locale(texts.language());
        context.set_external_translator(Some(Box::new(Interface(texts))));
    }
}
