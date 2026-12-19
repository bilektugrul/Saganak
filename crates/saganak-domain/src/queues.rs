use serde::{Deserialize, Serialize};

/// A named line of downloads with its own concurrency; downloads without one use the main queue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Queue {
    pub name: String,
    pub max_concurrent: u8,
    /// A stopped queue starts none of its downloads.
    pub paused: bool,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            name: String::new(),
            max_concurrent: 1,
            paused: false,
        }
    }
}

impl Queue {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.trim().to_owned(),
            ..Self::default()
        }
    }
}

/// The longest queue name, in characters.
pub const NAME_MAX: usize = 40;

/// Why a queue name can't be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Taken,
    Reserved,
    TooLong,
}

/// What is wrong with `name` for a queue, comparing without case against `queues` other than the one at `except`.
/// An empty name has no problem; the form keeps it from being saved.
pub fn name_problem(name: &str, queues: &[Queue], except: Option<usize>) -> Option<NameProblem> {
    let name = name.trim();
    if name.chars().count() > NAME_MAX {
        return Some(NameProblem::TooLong);
    }
    let lower = name.to_lowercase();
    if lower == "main queue" || lower == "ana kuyruk" {
        return Some(NameProblem::Reserved);
    }
    let taken = queues
        .iter()
        .enumerate()
        .any(|(i, q)| Some(i) != except && !name.is_empty() && q.name.to_lowercase() == lower);
    taken.then_some(NameProblem::Taken)
}

text_enum! {
    /// What to do once every running and queued download has finished.
    pub enum WhenDone {
        Nothing = "NOTHING",
        Quit = "QUIT",
        Sleep = "SLEEP",
        Hibernate = "HIBERNATE",
        Shutdown = "SHUTDOWN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_queue_names() {
        let queues = vec![Queue::new("Videos"), Queue::new("Night")];
        assert_eq!(name_problem("", &queues, None), None);
        assert_eq!(name_problem("  videos ", &queues, None), Some(NameProblem::Taken));
        assert_eq!(name_problem("VIDEOS", &queues, Some(0)), None, "its own name");
        assert_eq!(name_problem("Ana Kuyruk", &queues, None), Some(NameProblem::Reserved));
        assert_eq!(name_problem("main queue", &queues, None), Some(NameProblem::Reserved));
        assert_eq!(name_problem(&"ş".repeat(40), &queues, None), None);
        assert_eq!(name_problem(&"ş".repeat(41), &queues, None), Some(NameProblem::TooLong));
    }
}
