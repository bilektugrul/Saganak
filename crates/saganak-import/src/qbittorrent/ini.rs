//! The settings file, in the format of Qt's `QSettings`.

use std::collections::BTreeMap;

/// Values by `Section/name`; one with several parts is a list.
#[derive(Default)]
pub struct Ini(BTreeMap<String, Vec<String>>);

impl Ini {
    pub fn parse(text: &str) -> Self {
        let mut values = BTreeMap::new();
        let mut section = String::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = if name.eq_ignore_ascii_case("general") {
                    String::new()
                } else {
                    format!("{}/", key(name))
                };
                continue;
            }
            if let Some((name, value)) = line.split_once('=')
                && let Some(value) = parts(value.trim())
            {
                values.insert(format!("{section}{}", key(name.trim())), value);
            }
        }
        Self(values)
    }

    pub fn list(&self, key: &str) -> &[String] {
        self.0.get(key).map_or(&[], Vec::as_slice)
    }

    /// `None` when it isn't there or empty.
    pub fn text(&self, key: &str) -> Option<String> {
        let parts = self.0.get(key)?;
        Some(parts.join(",")).filter(|t| !t.is_empty())
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        match self.text(key)?.to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        }
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        self.text(key)?.parse().ok()
    }

    pub fn float(&self, key: &str) -> Option<f64> {
        self.text(key)?.parse().ok().filter(|n: &f64| n.is_finite())
    }
}

/// `\` separates groups; `%20` is a byte and `%U0130` a UTF-16 unit.
fn key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == '\\' {
            out.push('/');
            continue;
        }
        if c == '%' {
            let (skip, digits) = if rest.starts_with('U') { (1, 4) } else { (0, 2) };
            let code = rest
                .get(skip..skip + digits)
                .and_then(|h| u32::from_str_radix(h, 16).ok());
            if let Some(c) = code.and_then(char::from_u32) {
                out.push(c);
                rest = &rest[skip + digits..];
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// The parts of a value, split at commas outside quotes; `None` for binary values.
fn parts(raw: &str) -> Option<Vec<String>> {
    if raw.starts_with("@Variant(") || raw.starts_with("@ByteArray(") {
        return None;
    }
    if raw == "@Invalid()" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    let mut units: Vec<u16> = Vec::new();
    let mut quoted = false;
    let mut was_quoted = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                was_quoted = true;
            }
            ',' if !quoted => {
                out.push(finish(&units, was_quoted));
                units.clear();
                was_quoted = false;
                while chars.next_if_eq(&' ').is_some() {}
            }
            '\\' => match chars.next() {
                Some('x') => {
                    let mut code: u32 = 0;
                    while let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) {
                        code = ((code << 4) | digit) & 0xffff;
                        chars.next();
                    }
                    units.push(u16::try_from(code).unwrap_or(0xfffd));
                }
                Some('n') => units.push(u16::from(b'\n')),
                Some('r') => units.push(u16::from(b'\r')),
                Some('t') => units.push(u16::from(b'\t')),
                Some('0') => units.push(0),
                Some(other) => units.extend(other.encode_utf16(&mut [0; 2]).iter()),
                None => {}
            },
            _ => units.extend(c.encode_utf16(&mut [0; 2]).iter()),
        }
    }
    out.push(finish(&units, was_quoted));
    Some(out)
}

fn finish(units: &[u16], quoted: bool) -> String {
    let text = String::from_utf16_lossy(units);
    let text = if quoted { text } else { text.trim_end().to_owned() };
    match text.strip_prefix("@@") {
        Some(rest) => format!("@{rest}"),
        None => text,
    }
}
