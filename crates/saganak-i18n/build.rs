//! Turns the language table and the translations into Rust data.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

#[path = "src/po.rs"]
#[allow(dead_code)]
mod po;

const FOLDER: &str = "../../i18n";
const TABLE: &str = "../../i18n/languages.tsv";

fn main() {
    println!("cargo:rerun-if-changed={FOLDER}");
    let dir = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let codes = write_languages(Path::new(&dir));
    write_catalogs(Path::new(&dir), &codes);
}

/// Packs `i18n/<code>.po` of each language: the core's texts, and the interface's for the desktop.
fn write_catalogs(dir: &Path, codes: &[String]) {
    let ui = std::env::var_os("CARGO_FEATURE_UI").is_some();
    let mut out = String::from("&[\n");
    for code in codes {
        let path = format!("{FOLDER}/{code}.po");
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        let file = po::parse(&source);
        assert!(file.errors.is_empty(), "{path}: can't read lines {:?}", file.errors);
        let live = file.entries.iter().filter(|e| !e.obsolete);
        let done: Vec<&po::Entry> = file.entries.iter().filter(|e| e.translated()).collect();
        let mut texts = String::new();
        for e in &done {
            if e.context.starts_with("core:") || (ui && e.context.starts_with("desktop:")) {
                let _ = write!(
                    texts,
                    "{}\u{1f}{}\u{1f}{}\u{1e}",
                    e.context,
                    e.id,
                    e.forms.join("\u{1f}")
                );
            }
        }
        let packed = dir.join(format!("{code}.texts"));
        let mut deflate = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        deflate.write_all(texts.as_bytes()).expect("the texts pack");
        std::fs::write(&packed, deflate.finish().expect("the texts pack")).expect("the packed texts are writable");
        let _ = writeln!(
            out,
            "Packed {{ code: {code:?}, texts: include_bytes!({:?}), done: {}, total: {}, machine: {}, translators: &{:?} }},",
            packed.display().to_string(),
            done.len(),
            live.count(),
            done.iter().filter(|e| e.machine).count(),
            file.translators,
        );
    }
    out.push(']');
    std::fs::write(dir.join("catalogs.rs"), out).expect("the generated catalogs are writable");
}

fn write_languages(dir: &Path) -> Vec<String> {
    let mut codes = Vec::new();
    let table = std::fs::read_to_string(TABLE).expect("the language table is readable");
    let mut out = String::from("&[\n");
    for (i, line) in table.lines().enumerate().filter(|(_, l)| !l.starts_with('#')) {
        let cells: Vec<&str> = line.split('\t').collect();
        let [
            code,
            english,
            native,
            dir,
            parent,
            plural,
            decimal,
            percent,
            font,
            android,
            _chrome,
            aliases,
            hidden,
        ] = cells[..]
        else {
            panic!("{TABLE}:{}: {} columns instead of 13", i + 1, cells.len());
        };
        codes.push(code.to_owned());
        let decimal = decimal.chars().next().expect("a decimal separator");
        let parent = Some(parent).filter(|p| !p.is_empty());
        let aliases: Vec<&str> = aliases.split(',').filter(|a| !a.is_empty()).collect();
        let _ = writeln!(
            out,
            "Language {{ code: {code:?}, english: {english:?}, native: {native:?}, rtl: {}, parent: {parent:?}, \
             plural_forms: {plural:?}, decimal: {decimal:?}, percent: {percent:?}, font: {font:?}, \
             aliases: &{aliases:?}, on_android: {}, hidden: {} }},",
            dir == "rtl",
            !android.is_empty(),
            !hidden.is_empty(),
        );
    }
    out.push(']');
    std::fs::write(dir.join("languages.rs"), out).expect("the generated table is writable");
    codes
}
