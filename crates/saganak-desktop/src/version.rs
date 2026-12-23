//! What this build calls itself: the version for a release, the commit it was built from for a development build.
//! The package scripts pass the name in `SAGANAK_VERSION`.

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

/// The name for logs, where nothing else says that it is a development build.
pub fn label() -> String {
    if is_development() {
        format!("development build {}", name())
    } else {
        name().to_owned()
    }
}
