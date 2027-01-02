use std::io::Write as _;
use std::path::Path;

/// What `scripts/third_party.py` writes: the text of each license once.
const LICENSES: &str = "assets/third-party-licenses.json";

const VERSION: [&str; 3] = [
    concat!("MAJOR=", env!("CARGO_PKG_VERSION_MAJOR")),
    concat!("MINOR=", env!("CARGO_PKG_VERSION_MINOR")),
    concat!("PATCH=", env!("CARGO_PKG_VERSION_PATCH")),
];

fn pack_licenses() {
    println!("cargo:rerun-if-changed={LICENSES}");
    let texts = std::fs::read(LICENSES).expect("the licenses are readable");
    let mut deflate = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    deflate.write_all(&texts).expect("the licenses pack");
    let dir = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    std::fs::write(
        Path::new(&dir).join("licenses"),
        deflate.finish().expect("the licenses pack"),
    )
    .expect("the packed licenses are writable");
}

fn main() {
    pack_licenses();
    slint_build::compile("ui/app.slint").expect("the interface compiles");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/saganak.rc", VERSION)
            .manifest_optional()
            .expect("the Windows resources compile");
    }
}
