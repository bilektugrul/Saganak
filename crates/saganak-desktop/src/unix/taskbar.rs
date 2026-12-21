//! Download progress on the taskbar or dock: not shown on Linux and macOS yet.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    None,
    Running { done: u64, total: u64 },
    Paused { done: u64, total: u64 },
}

pub struct Taskbar;

impl Taskbar {
    pub fn new(_hwnd: isize) -> Option<Self> {
        None
    }

    #[allow(clippy::unused_self)]
    pub fn set(&self, _progress: Progress) {}
}
