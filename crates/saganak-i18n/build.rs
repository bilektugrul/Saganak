//! Turns the language table into Rust data.

use std::fmt::Write as _;
use std::path::Path;

const TABLE: &str = "../../i18n/languages.tsv";

fn main() {
    println!("cargo:rerun-if-changed={TABLE}");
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
            _android,
            _chrome,
            aliases,
            hidden,
        ] = cells[..]
        else {
            panic!("{TABLE}:{}: {} columns instead of 13", i + 1, cells.len());
        };
        let decimal = decimal.chars().next().expect("a decimal separator");
        let parent = Some(parent).filter(|p| !p.is_empty());
        let aliases: Vec<&str> = aliases.split(',').filter(|a| !a.is_empty()).collect();
        let _ = writeln!(
            out,
            "Language {{ code: {code:?}, english: {english:?}, native: {native:?}, rtl: {}, parent: {parent:?}, \
             plural_forms: {plural:?}, decimal: {decimal:?}, percent: {percent:?}, font: {font:?}, \
             aliases: &{aliases:?}, hidden: {} }},",
            dir == "rtl",
            !hidden.is_empty(),
        );
    }
    out.push(']');
    let dir = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    std::fs::write(Path::new(&dir).join("languages.rs"), out).expect("the generated table is writable");
}
