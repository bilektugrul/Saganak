const VERSION: [&str; 3] = [
    concat!("MAJOR=", env!("CARGO_PKG_VERSION_MAJOR")),
    concat!("MINOR=", env!("CARGO_PKG_VERSION_MINOR")),
    concat!("PATCH=", env!("CARGO_PKG_VERSION_PATCH")),
];

fn main() {
    slint_build::compile("ui/app.slint").expect("the interface compiles");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/saganak.rc", VERSION)
            .manifest_optional()
            .expect("the Windows resources compile");
    }
}
