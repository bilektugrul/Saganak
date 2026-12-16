pub const ANDROID_USER_AGENT: &str =
    "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Mobile Safari/537.36";

pub const WINDOWS_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";

/// For servers that cut connections carrying a browser identity but not shaking hands like a browser.
pub const NEUTRAL_USER_AGENT: &str = "Saganak";

/// The browser identity used when no default is chosen: the platform's own browser.
pub fn for_platform(name: &str) -> &'static str {
    if name.eq_ignore_ascii_case("android") {
        ANDROID_USER_AGENT
    } else {
        WINDOWS_USER_AGENT
    }
}
