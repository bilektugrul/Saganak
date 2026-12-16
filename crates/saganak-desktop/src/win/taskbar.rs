//! Download progress on the taskbar button.

use std::cell::Cell;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Shell::{ITaskbarList3, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    None,
    Running { done: u64, total: u64 },
    Paused { done: u64, total: u64 },
}

pub struct Taskbar {
    list: ITaskbarList3,
    hwnd: HWND,
    shown: Cell<Option<Progress>>,
}

impl Taskbar {
    pub fn new(hwnd: isize) -> Option<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok()?;
            list.HrInit().ok()?;
            Some(Self {
                list,
                hwnd: HWND(hwnd as *mut _),
                shown: Cell::new(None),
            })
        }
    }

    pub fn set(&self, progress: Progress) {
        if self.shown.get() == Some(progress) {
            return;
        }
        self.shown.set(Some(progress));
        unsafe {
            let _ = match progress {
                Progress::None => self.list.SetProgressState(self.hwnd, TBPF_NOPROGRESS),
                Progress::Running { done, total } | Progress::Paused { done, total } => {
                    let state = if matches!(progress, Progress::Paused { .. }) {
                        TBPF_PAUSED
                    } else {
                        TBPF_NORMAL
                    };
                    self.list
                        .SetProgressState(self.hwnd, state)
                        .and_then(|()| self.list.SetProgressValue(self.hwnd, done, total.max(1)))
                }
            };
        }
    }
}
