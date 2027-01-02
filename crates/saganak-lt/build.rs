use std::path::{Path, PathBuf};

fn library(root: &Path, target: &str) -> PathBuf {
    println!("cargo:rerun-if-env-changed=SAGANAK_LT_DIR");
    if let Some(own) = std::env::var_os("SAGANAK_LT_DIR") {
        return own.into();
    }
    let pins = root.join("native/libtorrent/libtorrent.json");
    println!("cargo:rerun-if-changed={}", pins.display());
    let text = std::fs::read_to_string(&pins).expect("the libtorrent versions are there");
    let pins: serde_json::Value = serde_json::from_str(&text).expect("the libtorrent versions are JSON");
    let release = pins["release"].as_str().expect("a release name");
    root.join("target/libtorrent").join(release).join(target)
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var("TARGET").expect("cargo sets TARGET");
    let library = library(&root, &target);
    let list = library.join("defines.txt");
    println!("cargo:rerun-if-changed={}", list.display());
    let Ok(defines) = std::fs::read_to_string(&list) else {
        panic!("libtorrent for {target} isn't here; run: python scripts/libtorrent.py fetch {target}");
    };
    let mut build = cxx_build::bridge("src/lib.rs");
    build
        .files(["cpp/session.cpp", "cpp/disk.cpp"])
        .include(library.join("include"))
        .include(root.join("native/libtorrent"))
        .include("cpp")
        .std("c++17")
        .define("NDEBUG", None)
        .warnings(false);
    for line in defines.lines().filter(|l| !l.is_empty()) {
        let (name, value) = line.split_once('=').map_or((line, None), |(n, v)| (n, Some(v)));
        build.define(name, value);
    }
    if target.contains("msvc") {
        for flag in [
            "/EHsc",
            "/permissive-",
            "/Zc:__cplusplus",
            "/utf-8",
            "/bigobj",
            "/guard:cf",
        ] {
            build.flag(flag);
        }
    }
    build.compile("saganak-lt");
    for file in [
        "cpp/session.h",
        "cpp/session.cpp",
        "cpp/disk.h",
        "cpp/disk.cpp",
        "cpp/watch.h",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rustc-link-search=native={}", library.join("lib").display());
    println!("cargo:rustc-link-lib=static=torrent-rasterbar");
    let more = std::fs::read_to_string(library.join("libraries.txt")).unwrap_or_default();
    for name in more.lines().filter(|l| !l.is_empty()) {
        println!("cargo:rustc-link-lib={name}");
    }
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => {
            for name in ["bcrypt", "mswsock", "ws2_32", "iphlpapi", "advapi32"] {
                println!("cargo:rustc-link-lib={name}");
            }
        }
        Ok("macos") => {
            for name in ["CoreFoundation", "SystemConfiguration"] {
                println!("cargo:rustc-link-lib=framework={name}");
            }
        }
        _ => {}
    }
}
