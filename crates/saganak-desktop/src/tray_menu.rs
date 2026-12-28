//! What the tray icon's menu holds, apart from how each system draws it.

use saganak_domain::queues::WhenDone;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Action { id: u16, text: String, checked: bool },
    Sub { text: String, items: Vec<Item> },
    Separator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Show,
    AddFromClipboard,
    ResumeAll,
    PauseAll,
    /// A limit for all downloads in KB/s; 0 is none.
    Limit(u64),
    WhenDone(WhenDone),
    Mini,
    Quit,
    Requests,
}

pub const LIMITS_KB: [u64; 6] = [0, 512, 1024, 2048, 5120, 10240];
/// The texts of [`WhenDone::ALL`].
pub const DONE_KEYS: [&str; 5] = ["nothing", "quit", "sleep", "hibernate", "shut_down"];

const LIMIT_BASE: u16 = 100;
const DONE_BASE: u16 = 200;

impl Command {
    pub fn id(self) -> u16 {
        let index = |i: Option<usize>| u16::try_from(i.unwrap_or(0)).unwrap_or(0);
        match self {
            Self::Show => 1,
            Self::AddFromClipboard => 2,
            Self::ResumeAll => 3,
            Self::PauseAll => 4,
            Self::Mini => 5,
            Self::Quit => 6,
            Self::Requests => 7,
            Self::Limit(kb) => LIMIT_BASE + index(LIMITS_KB.iter().position(|l| *l == kb)),
            Self::WhenDone(a) => DONE_BASE + index(WhenDone::ALL.iter().position(|w| *w == a)),
        }
    }

    pub fn from_id(id: u16) -> Option<Self> {
        Some(match id {
            1 => Self::Show,
            2 => Self::AddFromClipboard,
            3 => Self::ResumeAll,
            4 => Self::PauseAll,
            5 => Self::Mini,
            6 => Self::Quit,
            7 => Self::Requests,
            i if i >= DONE_BASE => Self::WhenDone(*WhenDone::ALL.get(usize::from(i - DONE_BASE))?),
            i if i >= LIMIT_BASE => Self::Limit(*LIMITS_KB.get(usize::from(i - LIMIT_BASE))?),
            _ => return None,
        })
    }
}

/// The menu's texts, read from the app's language.
pub struct Labels {
    pub show: String,
    /// Only while requests wait.
    pub requests: Option<String>,
    pub add_from_clipboard: String,
    pub resume_all: String,
    pub pause_all: String,
    pub limit: String,
    /// One per entry of [`LIMITS_KB`].
    pub limits: Vec<String>,
    pub when_done: String,
    /// One per entry of [`WhenDone::ALL`].
    pub when_done_actions: Vec<String>,
    pub mini: String,
    pub quit: String,
}

/// The settings the menu shows ticked.
pub struct State {
    pub limit_kb: u64,
    pub when_done: WhenDone,
    pub mini: bool,
}

fn action(cmd: Command, text: &str, checked: bool) -> Item {
    Item::Action {
        id: cmd.id(),
        text: text.to_owned(),
        checked,
    }
}

pub fn items(l: &Labels, s: &State) -> Vec<Item> {
    let limits = LIMITS_KB
        .iter()
        .zip(&l.limits)
        .map(|(kb, text)| action(Command::Limit(*kb), text, *kb == s.limit_kb))
        .collect();
    let done = WhenDone::ALL
        .iter()
        .zip(&l.when_done_actions)
        .map(|(a, text)| action(Command::WhenDone(*a), text, *a == s.when_done))
        .collect();
    let mut out = vec![action(Command::Show, &l.show, false)];
    out.extend(l.requests.iter().map(|text| action(Command::Requests, text, false)));
    out.extend([
        action(Command::AddFromClipboard, &l.add_from_clipboard, false),
        Item::Separator,
        action(Command::ResumeAll, &l.resume_all, false),
        action(Command::PauseAll, &l.pause_all, false),
        Item::Sub {
            text: l.limit.clone(),
            items: limits,
        },
        Item::Sub {
            text: l.when_done.clone(),
            items: done,
        },
        Item::Separator,
        action(Command::Mini, &l.mini, s.mini),
        Item::Separator,
        action(Command::Quit, &l.quit, false),
    ]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_comes_back_from_its_id() {
        let mut all = vec![
            Command::Show,
            Command::AddFromClipboard,
            Command::ResumeAll,
            Command::PauseAll,
            Command::Mini,
            Command::Quit,
            Command::Requests,
        ];
        all.extend(LIMITS_KB.map(Command::Limit));
        all.extend(WhenDone::ALL.iter().copied().map(Command::WhenDone));
        for cmd in all {
            assert_eq!(Command::from_id(cmd.id()), Some(cmd));
        }
        assert_eq!(Command::from_id(0), None);
        assert_eq!(Command::from_id(LIMIT_BASE + 99), None);
    }

    #[test]
    fn ticks_the_current_limit_and_finish_action() {
        let labels = Labels {
            show: "Show".into(),
            requests: Some("Requests (3)".into()),
            add_from_clipboard: "Add".into(),
            resume_all: "Resume".into(),
            pause_all: "Pause".into(),
            limit: "Limit".into(),
            limits: LIMITS_KB.iter().map(ToString::to_string).collect(),
            when_done: "Done".into(),
            when_done_actions: WhenDone::ALL.iter().map(|a| format!("{a:?}")).collect(),
            mini: "Mini".into(),
            quit: "Quit".into(),
        };
        let menu = items(
            &labels,
            &State {
                limit_kb: 1024,
                when_done: WhenDone::Sleep,
                mini: true,
            },
        );
        let ticked = |items: &[Item]| {
            items
                .iter()
                .filter_map(|i| match i {
                    Item::Action {
                        text, checked: true, ..
                    } => Some(text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(menu[1], action(Command::Requests, "Requests (3)", false));
        assert_eq!(ticked(&menu), vec!["Mini"]);
        let subs: Vec<_> = menu
            .iter()
            .filter_map(|i| match i {
                Item::Sub { items, .. } => Some(ticked(items)),
                _ => None,
            })
            .collect();
        assert_eq!(subs, vec![vec!["1024".to_owned()], vec!["Sleep".to_owned()]]);
    }
}
