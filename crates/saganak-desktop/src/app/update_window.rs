//! The window with the notes of an offered update: made when it is opened, let go when it is closed.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_core::styled_text::get_raw_text;
use saganak_service::{NoteBlock, NoteKind, NoteRun, VersionNotes};
use slint::{ComponentHandle, ModelRc, StyledText, VecModel};

use super::desktop::{rescale, when_ready};
use super::window_places::raise;
use super::{Presenter, later};
use crate::add_window::Rect;
use crate::window_state::{self, put_back};
use crate::{NoteLine, UpdateWindow, version};

thread_local! {
    static OPEN: RefCell<Option<UpdateWindow>> = const { RefCell::new(None) };
}

fn plain(runs: &[NoteRun]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

fn push_code(markdown: &mut String, text: &str) {
    let longest = text.split(|c: char| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    for part in [fence.as_str(), pad, text, pad, &fence] {
        markdown.push_str(part);
    }
}

fn push_run(markdown: &mut String, run: &NoteRun) {
    let text = run.text.trim();
    if text.is_empty() {
        markdown.push_str(&run.text);
        return;
    }
    // Marks next to a space don't count.
    let start = run.text.len() - run.text.trim_start().len();
    let marks = match (run.bold, run.italic) {
        (true, true) => "***",
        (true, false) => "**",
        (false, true) => "*",
        (false, false) => "",
    };
    markdown.push_str(&run.text[..start]);
    markdown.push_str(marks);
    if run.link.is_some() {
        markdown.push('[');
    }
    if run.code {
        push_code(markdown, text);
    } else {
        for c in text.chars() {
            if c.is_ascii_punctuation() {
                markdown.push('\\');
            }
            markdown.push(c);
        }
    }
    if let Some(link) = &run.link {
        markdown.push_str("](<");
        markdown.push_str(&link.replace('\\', r"\\").replace('&', r"\&"));
        markdown.push_str(">)");
    }
    markdown.push_str(marks);
    markdown.push_str(&run.text[start + text.len()..]);
}

/// The runs as Slint draws them. It takes only Markdown; where that would change the text, the text stays plain.
fn styled(runs: &[NoteRun]) -> StyledText {
    let plain = plain(runs);
    let mut markdown = String::new();
    for run in runs {
        push_run(&mut markdown, run);
    }
    StyledText::from_markdown(&markdown)
        .ok()
        .filter(|t| get_raw_text(t) == plain)
        .unwrap_or_else(|| StyledText::from_plain_text(&plain))
}

fn note_line(block: &NoteBlock) -> NoteLine {
    let (kind, text) = match block.kind {
        NoteKind::Paragraph => (0, styled(&block.runs)),
        NoteKind::Heading => (1, StyledText::default()),
        NoteKind::Item => (2, styled(&block.runs)),
    };
    NoteLine {
        kind,
        depth: i32::from(block.depth),
        text,
        plain: plain(&block.runs).into(),
    }
}

/// The notes one after the other, each under its version when there are several.
pub fn note_lines(notes: &[VersionNotes]) -> Vec<NoteLine> {
    let mut lines = Vec::new();
    for version in notes {
        if notes.len() > 1 {
            lines.push(NoteLine {
                kind: 3,
                plain: version.version.as_str().into(),
                ..NoteLine::default()
            });
        }
        lines.extend(version.blocks.iter().map(note_line));
    }
    lines
}

impl Presenter {
    /// The update window while it is open.
    #[allow(clippy::unused_self)]
    pub(super) fn update_window(&self) -> Option<UpdateWindow> {
        OPEN.with_borrow(|w| w.as_ref().map(ComponentHandle::clone_strong))
    }

    /// Opens the window over the main one, or brings it to the front when it is open.
    pub(super) fn open_update(self: &Rc<Self>) {
        if let Some(w) = self.update_window() {
            raise(w.window());
            return;
        }
        if !Self::update_offered() {
            return;
        }
        let Ok(w) = UpdateWindow::new() else { return };
        self.connect_update_window(&w);
        self.dress_update_window(&w);
        OPEN.set(Some(w.clone_strong()));
        self.paint_update();
        self.paint_notes(true);
        let (size, place) = self.first_place(first(&w), least(&w), self.main_rect());
        w.window().set_size(size);
        if let Some(place) = place {
            w.window().set_position(place);
        }
        let _ = w.show();
        when_ready(&w, |p, w| rescale(w.window(), p.factor_of(w.window()), false));
        self.paint_title_bars();
        raise(w.window());
    }

    fn connect_update_window(self: &Rc<Self>, w: &UpdateWindow) {
        crate::menu_keys::install(&w.global());
        window_state::watch(w.window(), |_| false);
        Self::connect_update(&w.global(), &self.on());
        w.set_own(version::name().into());
        w.on_window_key(|action| super::with_presenter(|p| p.window_key(&action)));
        w.on_open_link(|url| crate::platform::open_url(&url));
        w.on_cancelled(|| super::with_presenter(|p| p.close_update()));
        w.window().on_close_requested(|| {
            later(|p| p.close_update());
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// Writes the notes of the offer into the open window; those of another one are read from their start.
    pub(super) fn paint_notes(&self, another: bool) {
        let Some(w) = self.update_window() else { return };
        w.set_notes(ModelRc::new(VecModel::from(Self::update_notes())));
        if another {
            w.invoke_to_top();
        }
    }

    /// Closes the window; a download under way goes on.
    pub(super) fn close_update(&self) {
        let Some(w) = self.update_window() else { return };
        OPEN.set(None);
        let _ = w.hide();
        // This may run in one of its own callbacks.
        slint::Timer::single_shot(Duration::ZERO, move || drop(w));
    }

    fn dress_update_window(&self, w: &UpdateWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
    }

    /// Follows the settings and the language while it is open.
    pub(super) fn repaint_update_window(&self) {
        if let Some(w) = self.update_window() {
            self.dress_update_window(&w);
        }
    }

    /// Gives the open window its first size and place, in front of the others.
    pub(super) fn put_back_update_window(&self, over: Option<Rect>) {
        let Some(w) = self.update_window() else { return };
        let (size, place) = self.first_place(first(&w), least(&w), over);
        put_back(w.window(), size, place);
        raise(w.window());
    }
}

fn first(w: &UpdateWindow) -> (f32, f32) {
    (w.get_first_width(), w.get_first_height())
}

fn least(w: &UpdateWindow) -> (f32, f32) {
    (w.get_least_width(), w.get_least_height())
}

#[cfg(test)]
mod tests {
    use saganak_service::read_notes;

    use super::*;

    fn run(text: &str) -> NoteRun {
        NoteRun {
            text: text.into(),
            ..NoteRun::default()
        }
    }

    fn notes(version: &str, markdown: &str) -> VersionNotes {
        VersionNotes {
            version: version.into(),
            blocks: read_notes(markdown),
        }
    }

    #[test]
    fn several_versions_stand_under_their_names() {
        let nine = notes("0.9.0", "New look.\n\n**Fixes**\n- One\n  - Two");
        let eight = notes("0.8.1", "Eight");
        let told = |notes: &[VersionNotes]| -> Vec<(i32, i32, String)> {
            let lines = note_lines(notes);
            lines.iter().map(|l| (l.kind, l.depth, l.plain.to_string())).collect()
        };
        let line = |kind, depth, text: &str| (kind, depth, text.to_owned());
        let first = [
            line(0, 0, "New look."),
            line(1, 0, "Fixes"),
            line(2, 1, "One"),
            line(2, 2, "Two"),
        ];
        assert_eq!(told(std::slice::from_ref(&nine)), first);
        let mut both = vec![line(3, 0, "0.9.0")];
        both.extend(first);
        both.extend([line(3, 0, "0.8.1"), line(0, 0, "Eight")]);
        assert_eq!(told(&[nine, eight]), both);
        assert_eq!(told(&[]), &both[..0]);
    }

    #[test]
    fn marks_in_the_text_stay_text() {
        let code = NoteRun {
            code: true,
            ..run("a`b")
        };
        let bold = NoteRun {
            bold: true,
            ..run("(x)")
        };
        for runs in [
            vec![run("a_b*c")],
            vec![run("1. x")],
            vec![run("- x")],
            vec![run("# x &amp; <b>")],
            vec![run("a"), bold, run("b")],
            vec![run("see "), code],
            Vec::new(),
        ] {
            assert_eq!(get_raw_text(&styled(&runs)), plain(&runs));
        }
    }

    #[test]
    fn looks_and_links_are_kept() {
        let bold = NoteRun { bold: true, ..run("a") };
        let link = NoteRun {
            link: Some("https://example.com/a?b=1".into()),
            ..run("page")
        };
        let markdown = |text: &str| StyledText::from_markdown(text).unwrap();
        assert_eq!(styled(&[bold, run(" b")]), markdown("**a** b"));
        assert_eq!(
            styled(&[run("the "), link]),
            markdown("the [page](<https://example.com/a?b=1>)")
        );
        assert_ne!(markdown("**a** b"), StyledText::from_plain_text("a b"));
    }
}
