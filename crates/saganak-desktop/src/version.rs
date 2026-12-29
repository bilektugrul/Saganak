//! What this build calls itself: the version for a release, the commit it was built from for a development build.
//! The package scripts pass the name in `SAGANAK_VERSION` and the number in `SAGANAK_BUILD`.

/// The last released version, which updates are compared with.
pub const NUMBER: &str = env!("CARGO_PKG_VERSION");

const NAME: Option<&str> = option_env!("SAGANAK_VERSION");

pub fn is_development() -> bool {
    NAME != Some(NUMBER)
}

/// `0.7.0`, a commit such as `1a2b3c4`, or `0.7.0+` when it was built without the package scripts.
pub fn name() -> &'static str {
    NAME.unwrap_or(concat!(env!("CARGO_PKG_VERSION"), "+"))
}

/// How many commits this build has behind it, which tells which of two builds is newer.
pub fn build() -> Option<u32> {
    option_env!("SAGANAK_BUILD")?.parse().ok()
}

/// What GitHub knows this build by: its commit, or the tag of its version.
pub fn reference() -> String {
    NAME.map(|name| name.trim_end_matches("-dirty"))
        .filter(|name| is_development() && name.len() >= 7 && name.bytes().all(|b| b.is_ascii_hexdigit()))
        .map_or_else(|| format!("v{NUMBER}"), str::to_owned)
}

/// The name for logs, where nothing else says that it is a development build.
pub fn label() -> String {
    if is_development() {
        let number = build().map_or_else(String::new, |n| format!(" ({n})"));
        format!("development build {}{number}", name())
    } else {
        name().to_owned()
    }
}
