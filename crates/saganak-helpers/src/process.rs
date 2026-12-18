//! Running a helper: no console window, both outputs read at once, and on Windows every process it starts ends
//! with it (a `PyInstaller` yt-dlp is a launcher with a child).

use std::ffi::OsStr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("could not start {0}: {1}")]
    Start(String, std::io::Error),
    #[error("{0} took longer than {1} s")]
    Timeout(String, u64),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Default)]
pub struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Runs `program` with `args` and waits for it, at most `timeout`; it is killed (with what it started) when the
/// time runs out or the future is dropped.
pub async fn run<I, S>(program: &Path, args: I, timeout: Duration) -> Result<Output, RunError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let name = program
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command.spawn().map_err(|e| RunError::Start(name.clone(), e))?;
    #[cfg(windows)]
    let _job = child.raw_handle().map(job::Job::holding);
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let work = async {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let read_out = async {
            if let Some(o) = out.as_mut() {
                o.read_to_end(&mut stdout).await?;
            }
            Ok::<_, std::io::Error>(())
        };
        let read_err = async {
            if let Some(e) = err.as_mut() {
                e.read_to_end(&mut stderr).await?;
            }
            Ok::<_, std::io::Error>(())
        };
        tokio::try_join!(read_out, read_err)?;
        let status = child.wait().await?;
        Ok::<_, std::io::Error>(Output {
            code: status.code(),
            stdout,
            stderr,
        })
    };
    match tokio::time::timeout(timeout, work).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(RunError::Timeout(name, timeout.as_secs())),
    }
}

/// The program's `--version` output, first line.
pub async fn version(program: &Path) -> Option<String> {
    let out = run(program, ["--version"], Duration::from_secs(15)).await.ok()?;
    if !out.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod job {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    /// A job object the process is in; closing it ends the process and every process it started.
    pub struct Job(HANDLE);

    impl Job {
        pub fn holding(process: std::os::windows::io::RawHandle) -> Option<Self> {
            // SAFETY: plain Win32 calls on a fresh job handle and a live process handle owned by the child.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let size = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(0);
                let ok =
                    SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size)
                        != 0
                        && AssignProcessToJobObject(job, process.cast()) != 0;
                if ok {
                    Some(Self(job))
                } else {
                    CloseHandle(job);
                    None
                }
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateJobObjectW and is closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    // SAFETY: a job handle can be used and closed from any thread.
    unsafe impl Send for Job {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_both_outputs_and_the_exit_code() {
        let (shell, args): (&str, Vec<&str>) = if cfg!(windows) {
            ("cmd", vec!["/C", "echo out & echo err 1>&2 & exit 3"])
        } else {
            ("sh", vec!["-c", "echo out; echo err >&2; exit 3"])
        };
        let path = which(shell);
        let out = run(&path, args, Duration::from_secs(10)).await.unwrap();
        assert_eq!(out.code, Some(3));
        assert!(String::from_utf8_lossy(&out.stdout).contains("out"));
        assert!(out.stderr_text().contains("err"));
    }

    #[tokio::test]
    async fn stops_a_program_that_runs_too_long() {
        let (shell, args): (&str, Vec<&str>) = if cfg!(windows) {
            ("cmd", vec!["/C", "ping -n 30 127.0.0.1 >NUL"])
        } else {
            ("sh", vec!["-c", "sleep 30"])
        };
        let started = std::time::Instant::now();
        let res = run(&which(shell), args, Duration::from_millis(500)).await;
        assert!(matches!(res, Err(RunError::Timeout(..))));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    fn which(name: &str) -> std::path::PathBuf {
        crate::locate::on_path(name).unwrap_or_else(|| name.into())
    }
}
