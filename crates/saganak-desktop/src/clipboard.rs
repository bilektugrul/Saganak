//! The system clipboard.

pub fn set_text(text: &str) {
    if let Ok(mut c) = arboard::Clipboard::new() {
        let _ = c.set_text(text.to_owned());
    }
}

pub fn text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}
