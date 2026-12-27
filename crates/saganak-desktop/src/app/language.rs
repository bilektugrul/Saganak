//! Changing the app's language while it runs.

use saganak_i18n::{Texts, texts};

use super::Presenter;

impl Presenter {
    /// Switches to the language in the settings. The interface's own texts follow by themselves; what is written here
    /// is what new settings don't paint again anyway.
    pub(super) fn follow_language(&self) {
        let tag = crate::language(&self.settings.borrow());
        if Texts::new(&tag).language() == texts().language() {
            return;
        }
        crate::locale::select(&tag);
        self.requests_changed();
        self.devices_changed();
        self.refresh_extension_rows();
        self.refresh_torrent_status();
    }
}
