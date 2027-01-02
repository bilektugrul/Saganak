const VERSION: [&str; 3] = [
    concat!("MAJOR=", env!("CARGO_PKG_VERSION_MAJOR")),
    concat!("MINOR=", env!("CARGO_PKG_VERSION_MINOR")),
    concat!("PATCH=", env!("CARGO_PKG_VERSION_PATCH")),
];
const CARRIED: [&str; 4] = ["SETUP", "MSVCP140", "VCRUNTIME140", "VCRUNTIME140_1"];

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    embed_resource::compile("../saganak-setup/assets/setup.rc", VERSION)
        .manifest_required()
        .expect("the Windows resources compile");
    // Its own libraries come from System32 only, not from the folder it was downloaded into.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    carry();
}

/// Names the files to carry; without one, as in tests and for a library x86 doesn't have, an empty file stands in for it.
fn carry() {
    let empty = format!("{}/none", std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(&empty, "").expect("OUT_DIR is writable");
    for name in CARRIED {
        println!("cargo:rerun-if-env-changed=SAGANAK_CARRY_{name}");
        let file = std::env::var(format!("SAGANAK_CARRY_{name}")).unwrap_or_else(|_| empty.clone());
        println!("cargo:rerun-if-changed={file}");
        println!("cargo:rustc-env=SAGANAK_CARRIED_{name}={file}");
    }
}
