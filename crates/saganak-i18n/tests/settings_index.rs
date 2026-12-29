#![allow(clippy::unwrap_used)]

//! Checks the settings search index against the settings pages, by reading `ui/settings.slint` as text.

use std::collections::{HashMap, HashSet};

use regex::Regex;

const ROWS: [&str; 4] = ["SettingRow", "ToggleRow", "NumberRow", "LinkRow"];
/// The choices of a setting, found through the anchor of the group or row they are in.
const OPTIONS: [&str; 1] = ["RadioRow"];
const LABELLED: [&str; 2] = ["TextField", "Dropdown"];
const EXPANDERS: [(&str, &str); 1] = [("SettingsState.ytdlp-advanced", "ytdlp-advanced")];
/// Android index titles whose rows get their titles at run time: the proxy modes and the permissions go through
/// `ChoiceRow` and `NavRow` in a loop, and yt-dlp's entry is its page.
const ANDROID_RUNTIME_ROWS: [&str; 8] = [
    "settings_proxy_system",
    "settings_proxy_none",
    "settings_proxy_manual",
    "perm_notifications",
    "perm_battery",
    "perm_all_files",
    "perm_alarms",
    "settings_ytdlp",
];
/// Settings deliberately left out of the index, as (page, title).
const UNINDEXED: [(&str, &str); 2] = [
    ("Ytdlp", "Sağanak's helper programs take {} on disk."),
    ("About", "Made with Slint"),
];

struct Entry {
    line: usize,
    category: String,
    anchor: String,
    reveal: String,
    titles: Vec<(String, String)>,
    description: Option<(String, String)>,
}

struct Ui {
    lines: Vec<String>,
}

impl Ui {
    fn load() -> Self {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../saganak-desktop/ui/settings.slint"
        ))
        .unwrap();
        Self {
            lines: text.lines().map(str::to_owned).collect(),
        }
    }

    fn indent(&self, i: usize) -> usize {
        let l = &self.lines[i];
        l.len() - l.trim_start().len()
    }

    /// The last line of the element that opens on line `i`.
    fn end(&self, i: usize) -> usize {
        if self.lines[i].trim_end().ends_with('}') {
            return i;
        }
        let d = self.indent(i);
        let mut j = i + 1;
        while j < self.lines.len() && (self.lines[j].trim().is_empty() || self.indent(j) > d) {
            j += 1;
        }
        j
    }

    /// The line that opens the element containing line `i`.
    fn parent(&self, i: usize) -> Option<usize> {
        let d = self.indent(i);
        (0..i)
            .rev()
            .find(|&k| !self.lines[k].trim().is_empty() && self.indent(k) < d)
    }

    /// The `if` conditions above line `i` up to its component, the line's own one included.
    fn conditions(&self, i: usize) -> Vec<String> {
        let cond = Regex::new(r"^\s+if (.*?): ").unwrap();
        let mut out = Vec::new();
        let mut at = Some(i);
        while let Some(k) = at {
            if self.lines[k].starts_with("component ") || self.lines[k].starts_with("export component ") {
                break;
            }
            if let Some(c) = cond.captures(&self.lines[k]) {
                out.push(c[1].to_owned());
            }
            let shown = format!("{}visible: ", " ".repeat(self.indent(k) + 4));
            out.extend(
                self.lines[k + 1..self.end(k).max(k + 1)]
                    .iter()
                    .filter_map(|l| l.strip_prefix(&shown).map(|v| v.trim_end_matches(';').to_owned())),
            );
            if self.lines[k].trim_start().starts_with("for ") {
                out.push("for".to_owned());
            }
            at = self.parent(k);
        }
        out
    }

    /// The page component each line belongs to, for the components the settings body shows.
    fn pages(&self) -> (HashMap<String, String>, Vec<Option<String>>) {
        let shown = Regex::new(r"if SettingsState\.category == Cat\.([\w-]+): (\w+) \{ \}").unwrap();
        let head = Regex::new(r"^(?:export )?component (\w+)").unwrap();
        let cats: HashMap<String, String> = self
            .lines
            .iter()
            .filter_map(|l| shown.captures(l).map(|c| (c[2].to_owned(), c[1].to_owned())))
            .collect();
        let mut current = None;
        let owner = self
            .lines
            .iter()
            .map(|l| {
                if let Some(c) = head.captures(l) {
                    current = cats.contains_key(&c[1]).then(|| c[1].to_owned());
                }
                current.clone()
            })
            .collect();
        (cats, owner)
    }

    fn entries(&self) -> Vec<Entry> {
        let row = Regex::new(
            r#"^\s+\{ category: Cat\.([\w-]+), anchor: "(.*?)", reveal: "(.*?)", title: (.*?), description: (.*?), keywords: "(.*?)" \},$"#,
        )
        .unwrap();
        let start = self
            .lines
            .iter()
            .position(|l| l.starts_with("export global SettingsIndex"))
            .unwrap();
        let mut out = Vec::new();
        for (i, line) in self.lines.iter().enumerate().skip(start) {
            if line == "}" {
                break;
            }
            let Some(c) = row.captures(line) else {
                assert!(
                    !line.trim_start().starts_with('{'),
                    "settings.slint:{} can't read this index entry",
                    i + 1
                );
                continue;
            };
            out.push(Entry {
                line: i + 1,
                category: c[1].to_owned(),
                anchor: c[2].to_owned(),
                reveal: c[3].to_owned(),
                titles: translated(&c[4]),
                description: translated(&c[5]).into_iter().next(),
            });
        }
        out
    }
}

/// The `@tr("Context" => "text")` pairs in an expression.
fn translated(expr: &str) -> Vec<(String, String)> {
    let tr = Regex::new(r#"@tr\("(\w+)" => "((?:[^"\\]|\\.)*)"\)"#).unwrap();
    tr.captures_iter(expr)
        .map(|c| (c[1].to_owned(), c[2].to_owned()))
        .collect()
}

/// The texts of `@tr("…")` on a line.
fn texts(line: &str) -> Vec<String> {
    let tr = Regex::new(r#"@tr\("((?:[^"\\]|\\.)*)"[,)]"#).unwrap();
    tr.captures_iter(line).map(|c| c[1].to_owned()).collect()
}

/// The anchors on the pages: anchor → (page, line of the anchored element).
fn anchors(ui: &Ui, owner: &[Option<String>]) -> HashMap<String, (String, usize)> {
    let anchor = Regex::new(r#"^\s+anchor: "(.+)";$"#).unwrap();
    let mut out = HashMap::new();
    for (i, l) in ui.lines.iter().enumerate() {
        let (Some(page), Some(c)) = (&owner[i], anchor.captures(l)) else {
            continue;
        };
        let element = ui.parent(i).unwrap();
        let before = out.insert(c[1].to_owned(), (page.clone(), element));
        assert!(
            before.is_none(),
            "settings.slint:{} anchor \"{}\" is used twice",
            i + 1,
            &c[1]
        );
    }
    out
}

/// The texts an element shows as its own name: its title, label or text lines (any depth for `PlainRow` and `Anchored`).
fn own_texts(ui: &Ui, element: usize) -> (HashSet<String>, Option<String>) {
    let whole = ["PlainRow {", "Anchored {"]
        .iter()
        .any(|k| ui.lines[element].contains(k));
    let d = ui.indent(element);
    let mut names = HashSet::new();
    let mut description = None;
    for k in element..=ui.end(element) {
        let line = ui.lines[k].trim_start();
        let direct = k == element || ui.indent(k) == d + 4;
        if (direct || whole)
            && ["title:", "label:", "text:"]
                .iter()
                .any(|p| line.starts_with(p) || line.contains(&format!(" {p} ")))
        {
            names.extend(texts(line));
        }
        if direct && line.starts_with("description:") {
            description = texts(line).into_iter().next();
        }
    }
    (names, description)
}

/// Whether a search reaches line `i` through what it is in: an option through any anchor, a row only through `Anchored`.
fn within_anchor(ui: &Ui, i: usize, option: bool) -> bool {
    std::iter::successors(ui.parent(i), |&p| ui.parent(p))
        .any(|p| has_anchor(ui, p) && (option || ui.lines[p].contains("Anchored {")))
}

fn has_anchor(ui: &Ui, i: usize) -> bool {
    (i..=ui.end(i)).any(|k| ui.indent(k) == ui.indent(i) + 4 && ui.lines[k].trim_start().starts_with("anchor:"))
}

/// Whether `text` is the title, label or text of something shown only under a condition on `page`.
fn conditional_on_page(ui: &Ui, owner: &[Option<String>], page: &str, text: &str) -> bool {
    ui.lines.iter().enumerate().any(|(i, l)| {
        owner[i].as_deref() == Some(page) && texts(l).iter().any(|t| t == text) && !ui.conditions(i).is_empty()
    })
}

/// Fails with every row that breaks a rule, so that one run shows them all.
fn report(mut wrong: Vec<(usize, String)>) {
    wrong.sort();
    let lines: Vec<String> = wrong
        .into_iter()
        .map(|(line, what)| format!("settings.slint:{line} {what}"))
        .collect();
    assert!(lines.is_empty(), "{} wrong:\n{}", lines.len(), lines.join("\n"));
}

/// What is wrong with an entry of the index.
fn entry_faults(
    ui: &Ui,
    owner: &[Option<String>],
    anchors: &HashMap<String, (String, usize)>,
    page: &str,
    e: &Entry,
) -> Vec<String> {
    let mut wrong = Vec::new();
    let Some((_, title)) = e.titles.first() else {
        return vec!["the title isn't a @tr(\"Page\" => \"…\")".to_owned()];
    };
    if e.titles
        .iter()
        .chain(&e.description)
        .any(|(context, _)| context != page)
    {
        wrong.push(format!("the text's context should be the page {page}"));
    }
    if e.anchor.is_empty() {
        if !conditional_on_page(ui, owner, page, title) {
            wrong.push(format!("\"{title}\" has no anchor and isn't on {page}"));
        }
        return wrong;
    }
    let Some((on, element)) = anchors.get(&e.anchor) else {
        wrong.push(format!("anchor \"{}\" is on no page", e.anchor));
        return wrong;
    };
    if on != page {
        wrong.push(format!("anchor \"{}\" is on {on}, not {page}", e.anchor));
    }
    let (names, description) = own_texts(ui, *element);
    if e.titles.iter().all(|(_, t)| names.contains(t)) {
        if let Some((_, d)) = &e.description
            && Some(d) != description.as_ref()
        {
            wrong.push(format!("the description differs from the page: {d:?}, {description:?}"));
        }
    } else if e.description.is_some() || !conditional_on_page(ui, owner, page, title) {
        wrong.push(format!(
            "\"{title}\" is neither the name of the row with anchor \"{}\" nor shown under a condition on {page}",
            e.anchor
        ));
    }
    let conditions = ui.conditions(*element);
    let section = conditions
        .iter()
        .find_map(|c| EXPANDERS.iter().find(|(x, _)| x == c).map(|(_, name)| *name));
    if e.reveal != section.unwrap_or("") {
        wrong.push(format!("reveal should name the section the row is in: {section:?}"));
    }
    wrong
}

#[test]
fn every_index_entry_leads_to_its_setting() {
    let ui = Ui::load();
    let (cats, owner) = ui.pages();
    let anchors = anchors(&ui, &owner);
    let mut seen = HashSet::new();
    let mut wrong = Vec::new();
    for e in ui.entries() {
        let Some((page, _)) = cats.iter().find(|(_, c)| **c == e.category) else {
            wrong.push((e.line, format!("Cat.{} has no page", e.category)));
            continue;
        };
        let faults = entry_faults(&ui, &owner, &anchors, page, &e);
        wrong.extend(faults.into_iter().map(|what| (e.line, what)));
        let title = e.titles.first().map_or_default(|(_, t)| t.clone());
        if !seen.insert((e.anchor.clone(), title.clone())) {
            wrong.push((e.line, format!("\"{title}\" is in the index twice")));
        }
    }
    for (anchor, (_, element)) in &anchors {
        if !seen.iter().any(|(a, _)| a == anchor) {
            wrong.push((element + 1, format!("anchor \"{anchor}\" isn't in the index")));
        }
    }
    report(wrong);
}

#[test]
fn every_setting_on_the_pages_has_an_anchor() {
    let ui = Ui::load();
    let (_, owner) = ui.pages();
    let element = Regex::new(r"^\s+(?:if .*?: )?(?:\w+ := )?(\w+) \{").unwrap();
    let mut wrong = Vec::new();
    for (i, l) in ui.lines.iter().enumerate() {
        let (Some(page), Some(c)) = (&owner[i], element.captures(l)) else {
            continue;
        };
        let kind = &c[1];
        let labelled = LABELLED.contains(&kind)
            && (i..=ui.end(i))
                .any(|k| ui.indent(k) == ui.indent(i) + 4 && ui.lines[k].trim_start().starts_with("label:"));
        let option = labelled || OPTIONS.contains(&kind);
        if !ROWS.contains(&kind) && !option {
            continue;
        }
        let conditions = ui.conditions(i);
        let anchored = has_anchor(&ui, i);
        if conditions.iter().any(|c| !EXPANDERS.iter().any(|(x, _)| x == c)) {
            if anchored {
                let what = "is shown only under a condition, so a search can't reach it; anchor the item above it";
                wrong.push((i + 1, format!("{kind} {what}")));
            }
            continue;
        }
        let (names, _) = own_texts(&ui, i);
        let skipped = UNINDEXED.iter().any(|(p, t)| p == page && names.contains(*t));
        if !(anchored || skipped || within_anchor(&ui, i, option)) {
            wrong.push((i + 1, format!("{kind} {names:?} ({page}) has no anchor")));
        }
    }
    report(wrong);
}

#[test]
fn every_index_text_is_translated() {
    let ui = Ui::load();
    let po = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../i18n/tr.po")).unwrap();
    let translated = po_entries(&po);
    let mut wrong = Vec::new();
    for e in ui.entries() {
        for (context, text) in e.titles.iter().chain(&e.description) {
            if !translated.contains(&(context.clone(), text.clone())) {
                wrong.push((e.line, format!("\"{text}\" ({context}) has no Turkish translation")));
            }
        }
    }
    report(wrong);
}

/// The (context, text) pairs that have a non-empty translation.
fn po_entries(po: &str) -> HashSet<(String, String)> {
    let mut out = HashSet::new();
    for block in po.replace("\r\n", "\n").split("\n\n") {
        let (mut context, mut id, mut text, mut field) = (String::new(), String::new(), String::new(), "");
        for line in block.lines() {
            let (name, rest) = match line.split_once(' ') {
                Some((n, r)) if n.starts_with("msg") => (n, r),
                _ if line.starts_with('"') => (field, line),
                _ => continue,
            };
            field = name;
            let value = rest.trim().trim_matches('"');
            match name {
                "msgctxt" => context.push_str(value),
                "msgid" => id.push_str(value),
                "msgstr" | "msgstr[0]" => text.push_str(value),
                _ => {}
            }
        }
        if let Some(context) = context.strip_prefix("desktop:")
            && !id.is_empty()
            && !text.is_empty()
        {
            out.insert((context.to_owned(), id));
        }
    }
    out
}

#[test]
fn every_android_index_entry_has_a_row_to_scroll_to() {
    let ui = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../android/ui/src/commonMain/kotlin/dev/saganak/ui/"
    );
    let Ok(index) = std::fs::read_to_string(format!("{ui}SettingsIndex.kt")) else {
        eprintln!("no Android sources, skipped");
        return;
    };
    let screens = [
        "SettingsScreen",
        "LanguagePicker",
        "TorrentFolderSettings",
        "TorrentNetworkSettings",
    ];
    let screens = screens.map(|name| std::fs::read_to_string(format!("{ui}{name}.kt")).unwrap());
    let entry = Regex::new(r"SettingsEntry\(SettingsCategory\.\w+, Res\.string\.(\w+),").unwrap();
    let row = Regex::new(
        r"\b(?:ToggleRow|SliderRow|Label|NavRow|ChoiceRow)\(\s*stringResource\(Res\.string\.(\w+)[,)]|settingAnchor\(stringResource\(Res\.string\.(\w+)\)\)|\bSettingField\(\s*[^,]+, Res\.string\.(\w+),|\bLimitField\(\s*Res\.string\.(\w+),",
    )
    .unwrap();
    let mut rows: HashSet<&str> = row
        .captures_iter(&screens[0])
        .chain(screens[1..].iter().flat_map(|screen| row.captures_iter(screen)))
        .filter_map(|c| c.iter().skip(1).flatten().next().map(|m| m.as_str()))
        .collect();
    rows.extend(ANDROID_RUNTIME_ROWS);
    let missing: Vec<&str> = entry
        .captures_iter(&index)
        .map(|c| c.get(1).unwrap().as_str())
        .filter(|t| !rows.contains(t))
        .collect();
    assert!(
        missing.is_empty(),
        "these Android index titles aren't the title of a settings row: {missing:?}"
    );
}
