//! Which browser started the helper, from the processes above it.

use saganak_ipc::browsers::{self, Browser};

/// Programs that stand between a browser and the helper (Chrome on Windows starts it through `cmd.exe`).
const GO_BETWEEN: &[&str] = &[
    "cmd",
    "conhost",
    "sh",
    "bash",
    "dash",
    "zsh",
    "fish",
    "env",
    "flatpak-spawn",
];

fn stem(path: &str) -> String {
    let file = path.replace('\\', "/");
    let file = file.rsplit('/').next().unwrap_or(&file).to_lowercase();
    file.strip_suffix(".exe").map_or_else(|| file.clone(), str::to_owned)
}

/// The browser among the programs above the helper, nearest first: go-betweens are passed over, the first other
/// program decides.
pub fn pick<S: AsRef<str>>(chain: &[S]) -> Option<&'static Browser> {
    chain
        .iter()
        .map(AsRef::as_ref)
        .find(|p| !GO_BETWEEN.contains(&stem(p).as_str()))
        .and_then(browsers::by_program)
}

/// The browser that started this helper, if the processes above it tell.
pub fn parent_browser(args: &[String]) -> Option<&'static Browser> {
    pick(&os::chain(args))
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod os {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Every process's parent, from one snapshot.
    fn parents() -> Vec<(u32, u32)> {
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let snap = Handle(snap);
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(0);
        let mut out = Vec::new();
        let mut ok = unsafe { Process32FirstW(snap.0, &raw mut entry) } != 0;
        while ok {
            out.push((entry.th32ProcessID, entry.th32ParentProcessID));
            ok = unsafe { Process32NextW(snap.0, &raw mut entry) } != 0;
        }
        out
    }

    fn open(pid: u32) -> Option<Handle> {
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!h.is_null()).then_some(Handle(h))
    }

    fn program(h: &Handle) -> Option<String> {
        let mut buf = vec![0_u16; 1024];
        let mut len = u32::try_from(buf.len()).unwrap_or(0);
        let ok = unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &raw mut len) } != 0;
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }

    fn started(h: &Handle) -> Option<u64> {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let ok =
            unsafe { GetProcessTimes(h.0, &raw mut created, &raw mut exited, &raw mut kernel, &raw mut user) } != 0;
        ok.then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }

    /// The programs above the helper, nearest first; Chrome's `--parent-window` names the browser directly.
    pub fn chain(args: &[String]) -> Vec<String> {
        let window = args
            .iter()
            .find_map(|a| a.strip_prefix("--parent-window="))
            .and_then(|w| w.parse::<isize>().ok())
            .filter(|w| *w != 0);
        if let Some(w) = window {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(w as _, &raw mut pid) };
            if let Some(p) = open(pid).as_ref().and_then(program) {
                return vec![p];
            }
        }
        let parents = parents();
        let mut out = Vec::new();
        let mut pid = unsafe { GetCurrentProcessId() };
        let mut child_start = open(pid).as_ref().and_then(started);
        for _ in 0..4 {
            let Some(&(_, parent)) = parents.iter().find(|(p, _)| *p == pid) else {
                break;
            };
            let Some(h) = open(parent) else { break };
            let start = started(&h);
            // A parent that started after its child is a new process reusing the number.
            if let (Some(p), Some(c)) = (start, child_start)
                && p > c
            {
                break;
            }
            let Some(path) = program(&h) else { break };
            out.push(path);
            pid = parent;
            child_start = start;
        }
        out
    }
}

#[cfg(unix)]
mod os {
    fn parent_of(pid: u32) -> Option<u32> {
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            // The program's name is in brackets and may hold spaces; the parent is the second field after it.
            let rest = stat.rsplit_once(')')?.1;
            return rest.split_whitespace().nth(1)?.parse().ok();
        }
        let out = std::process::Command::new("ps")
            .args(["-o", "ppid=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }

    fn program(pid: u32) -> Option<String> {
        if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            return Some(path.to_string_lossy().into_owned());
        }
        let out = std::process::Command::new("ps")
            .args(["-o", "comm=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (!name.is_empty()).then_some(name)
    }

    pub fn chain(_args: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let mut pid = std::os::unix::process::parent_id();
        for _ in 0..4 {
            // PID 1 or a subreaper took the helper over: its browser is gone or unknown.
            if pid <= 1 {
                break;
            }
            let Some(path) = program(pid) else { break };
            out.push(path);
            let Some(next) = parent_of(pid) else { break };
            pid = next;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(chain: &[&str]) -> Option<&'static str> {
        pick(chain).map(|b| b.key)
    }

    #[test]
    fn passes_over_the_shell_chrome_starts_it_through() {
        assert_eq!(
            key(&[
                r"C:\Windows\System32\cmd.exe",
                r"C:\Program Files\Google\Chrome\Application\chrome.exe"
            ]),
            Some("chrome")
        );
        assert_eq!(key(&["/bin/sh", "/usr/lib/firefox/firefox"]), Some("firefox"));
    }

    #[test]
    fn the_first_other_program_decides() {
        assert_eq!(
            key(&["/usr/libexec/xdg-desktop-portal", "/usr/lib/firefox/firefox"]),
            None
        );
        assert_eq!(
            key(&[r"C:\Program Files\Mozilla Firefox\firefox.exe", "explorer.exe"]),
            Some("firefox")
        );
        assert_eq!(key(&[]), None);
    }
}
