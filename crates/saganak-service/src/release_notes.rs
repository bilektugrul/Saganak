//! Release notes read as plain blocks, for interfaces that draw them themselves.

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

const MAX_CHARS: usize = 20_000;
pub(crate) const MAX_BLOCKS: usize = 400;
const MAX_DEPTH: u8 = 3;
const MAX_TITLE: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoteKind {
    #[default]
    Paragraph,
    Heading,
    Item,
}

/// A piece of text with one look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// A web address.
    pub link: Option<String>,
}

impl NoteRun {
    fn looks_like(&self, other: &Self) -> bool {
        (self.bold, self.italic, self.code, &self.link) == (other.bold, other.italic, other.code, &other.link)
    }
}

/// A line of the notes; it holds no line breaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteBlock {
    pub kind: NoteKind,
    /// How many lists it is in.
    pub depth: u8,
    pub runs: Vec<NoteRun>,
}

impl NoteBlock {
    fn plain(kind: NoteKind, depth: u8, text: String) -> Self {
        let run = NoteRun {
            text,
            ..NoteRun::default()
        };
        Self {
            kind,
            depth,
            runs: vec![run],
        }
    }

    /// A paragraph that leads to `url`.
    pub(crate) fn link(text: String, url: &str) -> Self {
        let mut block = Self::plain(NoteKind::Paragraph, 0, text);
        block.runs[0].link = safe_link(url);
        block
    }

    /// Says that more was left out.
    pub(crate) fn cut() -> Self {
        Self::plain(NoteKind::Paragraph, 0, "…".into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionNotes {
    pub version: String,
    pub blocks: Vec<NoteBlock>,
}

/// Reads Markdown; what a block can't show keeps its text.
pub fn read_notes(markdown: &str) -> Vec<NoteBlock> {
    let end = markdown.char_indices().nth(MAX_CHARS).map(|(at, _)| at);
    let mut reader = Reader::default();
    for event in Parser::new(&markdown[..end.unwrap_or(markdown.len())]) {
        reader.take(event);
        if reader.blocks.len() > MAX_BLOCKS {
            break;
        }
    }
    reader.end_block();
    let mut blocks = reader.blocks;
    if end.is_some() || blocks.len() > MAX_BLOCKS {
        blocks.truncate(MAX_BLOCKS);
        blocks.push(NoteBlock::cut());
    }
    blocks
}

/// A commit's title as an item; it isn't read as Markdown. `None` when nothing of it can be shown.
pub(crate) fn title_block(title: &str) -> Option<NoteBlock> {
    let title = clean(title);
    let mut left = title.trim().chars();
    let mut text: String = left.by_ref().take(MAX_TITLE).collect();
    if left.next().is_some() {
        text.push('…');
    }
    (!text.is_empty()).then(|| NoteBlock::plain(NoteKind::Item, 1, text))
}

#[derive(Default)]
struct Reader {
    blocks: Vec<NoteBlock>,
    runs: Vec<NoteRun>,
    kind: NoteKind,
    depth: u8,
    bold: u8,
    italic: u8,
    links: Vec<Option<String>>,
    code_block: bool,
    html: Option<String>,
}

impl Reader {
    fn take(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(&tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) if self.code_block => self.push_lines(&text, true),
            Event::Text(text) => self.push(&text, false),
            Event::Code(text) => self.push(&text, true),
            Event::Html(text) => {
                if let Some(html) = &mut self.html {
                    html.push_str(&text);
                }
            }
            Event::InlineHtml(tag) if tag.get(..3).is_some_and(|t| t.eq_ignore_ascii_case("<br")) => self.end_block(),
            Event::SoftBreak | Event::HardBreak => self.end_block(),
            _ => {}
        }
    }

    fn start(&mut self, tag: &Tag<'_>) {
        match tag {
            Tag::Paragraph => self.end_block(),
            Tag::Heading { .. } => {
                self.end_block();
                self.kind = NoteKind::Heading;
            }
            Tag::List(_) => {
                self.end_block();
                self.depth = self.depth.saturating_add(1);
            }
            Tag::Item => {
                self.end_block();
                self.kind = NoteKind::Item;
            }
            Tag::CodeBlock(_) => {
                self.end_block();
                self.code_block = true;
            }
            Tag::HtmlBlock => {
                self.end_block();
                self.html = Some(String::new());
            }
            Tag::Strong => self.bold = self.bold.saturating_add(1),
            Tag::Emphasis => self.italic = self.italic.saturating_add(1),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => self.links.push(safe_link(dest_url)),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Heading(_) => self.end_block(),
            TagEnd::List(_) => {
                self.end_block();
                self.depth = self.depth.saturating_sub(1);
            }
            TagEnd::Item => {
                self.end_block();
                self.kind = NoteKind::Paragraph;
            }
            TagEnd::CodeBlock => {
                self.end_block();
                self.code_block = false;
            }
            TagEnd::HtmlBlock => {
                let html = self.html.take().unwrap_or_default();
                self.push_lines(&without_tags(&html), false);
                self.end_block();
            }
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Link | TagEnd::Image => {
                self.links.pop();
            }
            _ => {}
        }
    }

    fn push_lines(&mut self, text: &str, code: bool) {
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.end_block();
            }
            self.push(line, code);
        }
    }

    fn push(&mut self, text: &str, code: bool) {
        let run = NoteRun {
            text: clean(text),
            bold: self.bold > 0,
            italic: self.italic > 0,
            code,
            link: self.links.iter().flatten().next().cloned(),
        };
        if run.text.is_empty() {
            return;
        }
        if let Some(last) = self.runs.last_mut()
            && last.looks_like(&run)
        {
            last.text.push_str(&run.text);
        } else {
            self.runs.push(run);
        }
    }

    /// Closes the line being read; the lines after it in the same item or heading are paragraphs.
    fn end_block(&mut self) {
        let mut runs = trimmed(std::mem::take(&mut self.runs));
        if runs.is_empty() {
            return;
        }
        let mut kind = std::mem::take(&mut self.kind);
        if kind == NoteKind::Paragraph && runs.iter().all(|r| r.bold || r.text.trim().is_empty()) {
            kind = NoteKind::Heading;
        }
        if kind == NoteKind::Heading {
            for run in &mut runs {
                run.bold = false;
            }
        }
        self.blocks.push(NoteBlock {
            kind,
            depth: self.depth.min(MAX_DEPTH),
            runs,
        });
    }
}

/// The runs without the space around them.
fn trimmed(mut runs: Vec<NoteRun>) -> Vec<NoteRun> {
    let blank = |r: &NoteRun| r.text.trim().is_empty();
    while runs.last().is_some_and(blank) {
        runs.pop();
    }
    let start = runs.iter().take_while(|r| blank(r)).count();
    runs.drain(..start);
    if let Some(first) = runs.first_mut() {
        let start = first.text.len() - first.text.trim_start().len();
        first.text.drain(..start);
    }
    if let Some(last) = runs.last_mut() {
        last.text.truncate(last.text.trim_end().len());
    }
    runs
}

/// The text of an HTML block.
fn without_tags(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let is_tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
        let end = if rest.starts_with("<!--") { "-->" } else { ">" };
        let after = match rest.find(end) {
            Some(at) if is_tag => at + end.len(),
            None if is_tag => rest.len(),
            _ => {
                text.push('<');
                1
            }
        };
        rest = &rest[after..];
    }
    text.push_str(rest);
    text
}

/// The text without what could break or turn around a line.
pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|&c| {
            !(c.is_control()
                || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{E000}'..='\u{F8FF}')
                || c >= '\u{F0000}')
        })
        .collect()
}

fn safe_link(url: &str) -> Option<String> {
    let web = url.starts_with("https://") || url.starts_with("http://");
    let strange = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>');
    (web && !url.contains(strange)).then(|| url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(block: &NoteBlock) -> String {
        block.runs.iter().map(|r| r.text.as_str()).collect()
    }

    /// "# heading", "- item", "  - item in an item" or "text" for each block.
    fn told(markdown: &str) -> Vec<String> {
        read_notes(markdown)
            .iter()
            .map(|b| match b.kind {
                NoteKind::Paragraph => text_of(b),
                NoteKind::Heading => format!("# {}", text_of(b)),
                NoteKind::Item => format!("{}- {}", "  ".repeat(usize::from(b.depth) - 1), text_of(b)),
            })
            .collect()
    }

    fn run(text: &str) -> NoteRun {
        NoteRun {
            text: text.into(),
            ..NoteRun::default()
        }
    }

    #[test]
    fn titles_of_commits_stay_plain() {
        let told = |title: &str| title_block(title).map(|b| (b.kind, b.depth, b.runs));
        let item = |text: &str| Some((NoteKind::Item, 1, vec![run(text)]));
        assert_eq!(told(" *a* [b](http://c) \u{202E}"), item("*a* [b](http://c)"));
        assert_eq!(told(&"ş".repeat(200)), item(&"ş".repeat(200)));
        assert_eq!(told(&"ş".repeat(250)), item(&format!("{}…", "ş".repeat(200))));
        assert_eq!(told(" \u{202E} "), None);
    }

    #[test]
    fn reads_the_notes_of_a_release() {
        let notes =
            "A new look.\nIt is fast.\n\n**New design**\n- A `table` of downloads\n- Tabs\n\n**Fixes**\nMany.\n";
        assert_eq!(
            told(notes),
            [
                "A new look.",
                "It is fast.",
                "# New design",
                "- A table of downloads",
                "- Tabs",
                "# Fixes",
                "Many."
            ]
        );
        let code = NoteRun {
            code: true,
            ..run("table")
        };
        let item = &read_notes(notes)[3];
        assert_eq!(item.runs, [run("A "), code, run(" of downloads")]);
        assert_eq!(item.depth, 1);
    }

    #[test]
    fn keeps_the_text_of_what_it_cant_show() {
        let notes = "# Title\r\n\r\n![Alt](https://e.com/a.png)\r\n\r\nA <b>x</b> y<br>z\r\n\r\n<!-- a\r\ncomment -->\r\n\r\n\
            <div>\r\nIn <i>HTML</i>, 1 < 2\r\n</div>\r\n\r\n- outer\r\n  - inner\r\n    more\r\n\r\n```\r\none\r\ntwo\r\n```\r\n";
        assert_eq!(
            told(notes),
            [
                "# Title",
                "Alt",
                "A x y",
                "z",
                "In HTML, 1 < 2",
                "- outer",
                "  - inner",
                "more",
                "one",
                "two"
            ]
        );
        let blocks = read_notes(notes);
        let picture = NoteRun {
            link: Some("https://e.com/a.png".into()),
            ..run("Alt")
        };
        assert_eq!(blocks[1].runs, [picture]);
        assert_eq!((blocks[7].depth, blocks[8].depth), (2, 0));
        assert!(blocks[8].runs[0].code);
    }

    #[test]
    fn links_only_to_the_web() {
        let notes = "[a](javascript:alert) [b](file:///c) [c](<http://a b>) [d](https://e.com)";
        let link = NoteRun {
            link: Some("https://e.com".into()),
            ..run("d")
        };
        assert_eq!(read_notes(notes)[0].runs, [run("a b c "), link]);
    }

    #[test]
    fn cuts_long_notes() {
        let long = "ş".repeat(20_001);
        assert_eq!(told(&long), [&long[..40_000], "…"]);
        assert_eq!(told(&long[..40_000]), [&long[..40_000]]);
        let items = told(&"- x\n".repeat(500));
        assert_eq!(items.len(), 401);
        assert_eq!((items[399].as_str(), items[400].as_str()), ("- x", "…"));
    }

    #[test]
    fn broken_marks_stay_as_text() {
        assert_eq!(told(r"**half a\*b"), ["**half a*b"]);
        assert_eq!(told("***both*** and *one*"), ["both and one"]);
        assert_eq!(told(""), [""; 0]);
    }

    #[test]
    fn removes_what_turns_a_line_around() {
        assert_eq!(clean("a\u{202E}b\u{E541}c\td\u{7}\u{F0001}é"), "abc dé");
    }
}
