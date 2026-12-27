//! Reads gettext PO files, the form translators work with. The build script reads the app's own with it.

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub context: String,
    pub id: String,
    pub forms: Vec<String>,
    pub fuzzy: bool,
    /// Marked as written by a machine and not yet read by a person.
    pub machine: bool,
    pub obsolete: bool,
    pub line: usize,
}

impl Entry {
    pub fn translated(&self) -> bool {
        !self.fuzzy && !self.obsolete && !self.forms.is_empty() && self.forms.iter().all(|f| !f.is_empty())
    }
}

#[derive(Debug, Default)]
pub struct File {
    /// The people named at the top as "Name, 2027.", without their addresses.
    pub translators: Vec<String>,
    pub plural_forms: Option<String>,
    pub entries: Vec<Entry>,
    /// The lines that can't be read; their entries are left out.
    pub errors: Vec<usize>,
}

/// Between a text's context, English and translated forms.
pub const FIELD: char = '\u{1f}';
/// After each text.
pub const RECORD: char = '\u{1e}';

impl File {
    /// The translated texts of the core, and with `ui` of the interface, in the form a `Catalog` reads.
    pub fn packed(&self, ui: bool) -> String {
        let mut out = String::new();
        for e in self.entries.iter().filter(|e| e.translated()) {
            if e.context.starts_with("core:") || (ui && e.context.starts_with("desktop:")) {
                for field in [&e.context, &e.id].into_iter().chain(&e.forms) {
                    out.push_str(field);
                    out.push(FIELD);
                }
                out.pop();
                out.push(RECORD);
            }
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Context,
    Id,
    Plural,
    Form(usize),
}

const MAX_FORMS: usize = 6;

pub fn parse(source: &str) -> File {
    let mut file = File::default();
    let mut notes: Vec<String> = Vec::new();
    let mut entry = Entry::default();
    let mut field = None;
    let mut broken = false;
    for (i, line) in source.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        let (obsolete, text) = line
            .strip_prefix("#~")
            .map_or((false, line), |l| (true, l.trim_start()));
        let begins = text.starts_with("msgctxt") || text.starts_with("msgid ") || text.starts_with('#');
        if line.is_empty() || (begins && matches!(field, Some(Field::Form(_)))) {
            finish(&mut file, &mut entry, &mut notes, &mut broken);
            field = None;
        }
        if line.is_empty() || text.starts_with("#|") || text.starts_with('|') {
            continue;
        }
        if let Some(note) = text.strip_prefix('#') {
            match note.strip_prefix(',') {
                Some(flags) => entry.fuzzy |= flags.split(',').any(|f| f.trim() == "fuzzy"),
                None if note.starts_with([' ', '\t']) => notes.push(note.trim().to_owned()),
                None => {}
            }
            continue;
        }
        entry.obsolete |= obsolete;
        if entry.line == 0 {
            entry.line = i + 1;
        }
        let value = if text.starts_with('"') {
            unquote(text)
        } else {
            let (word, value) = text.split_once(' ').unwrap_or((text, ""));
            field = keyword(word);
            unquote(value.trim())
        };
        if let (Some(field), Some(value)) = (field, value) {
            match field {
                Field::Context => entry.context.push_str(&value),
                Field::Id => entry.id.push_str(&value),
                Field::Plural => {}
                Field::Form(n) => {
                    if entry.forms.len() <= n {
                        entry.forms.resize(n + 1, String::new());
                    }
                    entry.forms[n].push_str(&value);
                }
            }
        } else {
            broken = true;
            file.errors.push(i + 1);
        }
    }
    finish(&mut file, &mut entry, &mut notes, &mut broken);
    file
}

fn keyword(word: &str) -> Option<Field> {
    match word {
        "msgctxt" => Some(Field::Context),
        "msgid" => Some(Field::Id),
        "msgid_plural" => Some(Field::Plural),
        "msgstr" => Some(Field::Form(0)),
        _ => {
            let n = word.strip_prefix("msgstr[")?.strip_suffix(']')?.parse().ok()?;
            (n < MAX_FORMS).then_some(Field::Form(n))
        }
    }
}

fn finish(file: &mut File, entry: &mut Entry, notes: &mut Vec<String>, broken: &mut bool) {
    let mut done = std::mem::take(entry);
    let notes = std::mem::take(notes);
    if std::mem::take(broken) || done.forms.is_empty() {
        return;
    }
    if done.id.is_empty() && done.context.is_empty() {
        file.plural_forms = done.forms[0]
            .lines()
            .find_map(|l| l.strip_prefix("Plural-Forms:"))
            .map(|v| v.trim().to_owned());
        file.translators = notes.iter().filter_map(|n| translator(n)).collect();
        return;
    }
    done.machine = notes.iter().any(|n| n == "machine");
    file.entries.push(done);
}

/// "Ada" for "Ada <ada@example.com>, 2027."
fn translator(note: &str) -> Option<String> {
    let (name, year) = note.trim_end_matches('.').rsplit_once(',')?;
    let year = year.trim();
    if year.len() < 4 || !year.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return None;
    }
    let name = name.split('<').next().unwrap_or_default().trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn unquote(text: &str) -> Option<String> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return None,
            '\\' => out.push(match chars.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            }),
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"# German.
# Ada <ada@example.com>, 2027.
# Grace Hopper, 2027-2028.
msgid ""
msgstr ""
"Language: de\n"
"Plural-Forms: nplurals=2; plural=(n != 1);\n"

# machine
#. A note for translators
#: a.slint
msgctxt "desktop:Add"
msgid ""
"one \"two\" "
"three\n"
msgstr "eins"

#, fuzzy, c-format
#| msgid "Old"
msgctxt "core:n"
msgid "{ $a1 } file"
msgid_plural "{ $a1 } files"
msgstr[0] "{ $a1 } Datei"
msgstr[1] "{ $a1 } "
"Dateien"

#~ msgctxt "desktop:Add"
#~ msgid "Gone"
#~ msgstr "Weg"
"#;

    #[test]
    fn reads_what_translation_programs_write() {
        for source in [SAMPLE.to_owned(), format!("\u{feff}{}", SAMPLE.replace('\n', "\r\n"))] {
            let file = parse(&source);
            assert_eq!(file.errors, [0usize; 0]);
            assert_eq!(file.translators, ["Ada", "Grace Hopper"]);
            assert_eq!(file.plural_forms.as_deref(), Some("nplurals=2; plural=(n != 1);"));
            let [first, second, third] = &file.entries[..] else {
                panic!("{:?}", file.entries)
            };
            assert_eq!(
                (first.context.as_str(), first.id.as_str()),
                ("desktop:Add", "one \"two\" three\n")
            );
            assert_eq!((first.machine, first.translated(), first.line), (true, true, 12));
            assert_eq!(second.forms, ["{ $a1 } Datei", "{ $a1 } Dateien"]);
            assert_eq!(
                (second.fuzzy, second.machine, second.translated()),
                (true, false, false)
            );
            assert_eq!((third.obsolete, third.translated()), (true, false));
        }
    }

    #[test]
    fn a_broken_entry_is_left_out_with_its_line() {
        let file = parse("msgid \"a\"\nmsgstr \"x\n\nmsgid \"b\"\nmsgstr \"y\"\n\nmsgid \"c\"\nmsgstr[99] \"z\"\n");
        assert_eq!(file.errors, [2, 8]);
        assert_eq!(file.entries.len(), 1);
        assert_eq!(file.entries[0].id, "b");
    }

    #[test]
    fn entries_need_no_empty_line_between_them() {
        let file = parse("msgid \"a\"\nmsgstr \"x\"\n# note\nmsgid \"b\"\nmsgstr \"y\"\nmsgid \"c\"\nmsgstr \"\"\n");
        assert_eq!(file.entries.len(), 3);
        assert!(!file.entries[2].translated());
    }
}
