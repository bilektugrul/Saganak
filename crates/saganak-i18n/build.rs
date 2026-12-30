//! Turns the language table and the translations into Rust data.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

#[path = "src/po.rs"]
#[allow(dead_code)]
mod po;

const FOLDER: &str = "../../i18n";
const TABLE: &str = "../../i18n/languages.tsv";
const COUNTRIES: &str = "../../i18n/countries.tsv";

fn main() {
    println!("cargo:rerun-if-changed={FOLDER}");
    let dir = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let codes = write_languages(Path::new(&dir));
    write_catalogs(Path::new(&dir), &codes);
    write_countries(Path::new(&dir));
}

fn write_packed(path: &Path, text: &str) {
    let mut deflate = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    deflate.write_all(text.as_bytes()).expect("the texts pack");
    std::fs::write(path, deflate.finish().expect("the texts pack")).expect("the packed texts are writable");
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
        let packed = dir.join(format!("{code}.texts"));
        write_packed(&packed, &file.packed(ui));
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

/// Packs the countries' names in English and in each language with translations.
fn write_countries(dir: &Path) {
    let table = std::fs::read_to_string(COUNTRIES).expect("the countries' names are readable");
    let mut out = String::from("&[\n");
    for line in table.lines() {
        let (code, names) = line.split_once('\t').expect("a language and its names");
        if code != "en" && !Path::new(&format!("{FOLDER}/{code}.po")).exists() {
            continue;
        }
        let packed = dir.join(format!("{code}.countries"));
        write_packed(&packed, &names.replace('\t', "\n"));
        let _ = writeln!(out, "({code:?}, include_bytes!({:?})),", packed.display().to_string());
    }
    out.push(']');
    std::fs::write(dir.join("countries.rs"), out).expect("the generated names are writable");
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
            android != "-",
            !hidden.is_empty(),
        );
    }
    out.push(']');
    std::fs::write(dir.join("languages.rs"), out).expect("the generated table is writable");
    codes
}
