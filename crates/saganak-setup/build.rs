const VERSION: [&str; 3] = [
    concat!("MAJOR=", env!("CARGO_PKG_VERSION_MAJOR")),
    concat!("MINOR=", env!("CARGO_PKG_VERSION_MINOR")),
    concat!("PATCH=", env!("CARGO_PKG_VERSION_PATCH")),
];

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    slint_build::compile("../saganak-desktop/ui/setup_window.slint").expect("the interface compiles");
    embed_resource::compile("assets/setup.rc", VERSION)
        .manifest_required()
        .expect("the Windows resources compile");
    carry_package();
}

/// Names the MSI to carry; without one, as in tests, an empty file stands in for it.
fn carry_package() {
    println!("cargo:rerun-if-env-changed=SAGANAK_MSI");
    println!("cargo:rerun-if-env-changed=SAGANAK_PRODUCT");
    println!("cargo:rerun-if-env-changed=SAGANAK_VERSION");
    let package = std::env::var("SAGANAK_MSI").unwrap_or_else(|_| {
        let empty = format!("{}/none.msi", std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
        std::fs::write(&empty, "").expect("OUT_DIR is writable");
        empty
    });
    println!("cargo:rerun-if-changed={package}");
    println!("cargo:rustc-env=SAGANAK_PACKAGE={package}");
}
