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
