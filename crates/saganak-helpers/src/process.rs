//! Running a helper: no console window, both outputs read at once, and on Windows every process it starts ends
//! with it (a `PyInstaller` yt-dlp is a launcher with a child).

use std::ffi::OsStr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::task::JoinHandle;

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

/// How much of a running program's error output [`Lines`] keeps (its end).
const STDERR_TAIL: usize = 16 * 1024;

/// A running program read line by line: the standard output as it comes, the end of the error output on the side.
/// Dropping it ends the program and, on Windows, everything it started.
pub struct Lines {
    name: String,
    child: Child,
    #[cfg(windows)]
    _job: Option<job::Job>,
    out: tokio::io::Lines<BufReader<ChildStdout>>,
    stderr: Arc<Mutex<VecDeque<u8>>>,
    err_task: JoinHandle<()>,
    idle: Duration,
}

/// Starts `program` with `args` and the extra environment `env`, to be read line by line; a line that doesn't come
/// within `idle` ends the read with [`RunError::Timeout`].
pub fn spawn_lines<I, S>(program: &Path, args: I, env: &[(&str, &str)], idle: Duration) -> Result<Lines, RunError>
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
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command.spawn().map_err(|e| RunError::Start(name.clone(), e))?;
    #[cfg(windows)]
    let job = child.raw_handle().and_then(job::Job::holding);
    let out = child
        .stdout
        .take()
        .ok_or_else(|| RunError::Io(std::io::Error::other("no standard output")))?;
    let stderr = Arc::new(Mutex::new(VecDeque::new()));
    let tail = stderr.clone();
    let mut err = child.stderr.take();
    let err_task = tokio::spawn(async move {
        let Some(err) = err.as_mut() else { return };
        let mut buf = [0u8; 4096];
        while let Ok(n) = err.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let mut t = tail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            t.extend(&buf[..n]);
            let extra = t.len().saturating_sub(STDERR_TAIL);
            t.drain(..extra);
        }
    });
    Ok(Lines {
        name,
        child,
        #[cfg(windows)]
        _job: job,
        out: BufReader::new(out).lines(),
        stderr,
        err_task,
        idle,
    })
}

impl Lines {
    /// The next line of standard output; `None` once the program closed it.
    pub async fn next_line(&mut self) -> Result<Option<String>, RunError> {
        match tokio::time::timeout(self.idle, self.out.next_line()).await {
            Ok(line) => Ok(line?),
            Err(_) => Err(RunError::Timeout(self.name.clone(), self.idle.as_secs())),
        }
    }

    /// Changes how long a line may take from now on.
    pub fn set_idle(&mut self, idle: Duration) {
        self.idle = idle;
    }

    /// The end of what the program wrote to its error output so far.
    pub fn stderr_tail(&self) -> String {
        let t = self.stderr.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        String::from_utf8_lossy(&t.iter().copied().collect::<Vec<u8>>()).into_owned()
    }

    /// Waits for the program to end (at most `idle`) and gives its exit code and the end of its error output.
    pub async fn finish(mut self) -> Result<Output, RunError> {
        let status = match tokio::time::timeout(self.idle, self.child.wait()).await {
            Ok(status) => status?,
            Err(_) => return Err(RunError::Timeout(self.name.clone(), self.idle.as_secs())),
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), &mut self.err_task).await;
        Ok(Output {
            code: status.code(),
            stdout: Vec::new(),
            stderr: self.stderr_tail().into_bytes(),
        })
    }
}

impl Drop for Lines {
    fn drop(&mut self) {
        self.err_task.abort();
        let _ = self.child.start_kill();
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

    #[tokio::test]
    async fn reads_lines_as_they_come_and_keeps_the_error_tail() {
        let (shell, args): (&str, Vec<&str>) = if cfg!(windows) {
            (
                "cmd",
                vec![
                    "/C",
                    "echo one & echo oops 1>&2 & ping -n 4 127.0.0.1 >NUL & echo two & exit 4",
                ],
            )
        } else {
            ("sh", vec!["-c", "echo one; echo oops >&2; sleep 3; echo two; exit 4"])
        };
        let mut lines = spawn_lines(&which(shell), args, &[("X", "1")], Duration::from_secs(10)).unwrap();
        let started = std::time::Instant::now();
        assert_eq!(lines.next_line().await.unwrap().unwrap().trim(), "one");
        assert!(
            started.elapsed() < Duration::from_millis(2500),
            "the first line waited for the rest"
        );
        assert_eq!(lines.next_line().await.unwrap().unwrap().trim(), "two");
        assert_eq!(lines.next_line().await.unwrap(), None);
        let out = lines.finish().await.unwrap();
        assert_eq!(out.code, Some(4));
        assert!(out.stderr_text().contains("oops"));
    }

    #[tokio::test]
    async fn keeps_only_the_end_of_a_long_error_output() {
        let (shell, args): (&str, Vec<&str>) = if cfg!(windows) {
            (
                "cmd",
                vec!["/V:ON", "/C", "for /L %i in (1,1,3000) do @echo line %i 1>&2"],
            )
        } else {
            ("sh", vec!["-c", "for i in $(seq 1 3000); do echo line $i >&2; done"])
        };
        let mut lines = spawn_lines(&which(shell), args, &[], Duration::from_secs(30)).unwrap();
        assert_eq!(lines.next_line().await.unwrap(), None);
        let out = lines.finish().await.unwrap();
        let text = out.stderr_text();
        assert!(text.len() <= STDERR_TAIL && text.contains("line 3000") && !text.contains("line 1\r"));
    }

    #[tokio::test]
    async fn a_quiet_program_runs_out_of_idle_time() {
        let (shell, args): (&str, Vec<&str>) = if cfg!(windows) {
            ("cmd", vec!["/C", "ping -n 30 127.0.0.1 >NUL"])
        } else {
            ("sh", vec!["-c", "sleep 30"])
        };
        let mut lines = spawn_lines(&which(shell), args, &[], Duration::from_millis(500)).unwrap();
        assert!(matches!(lines.next_line().await, Err(RunError::Timeout(..))));
    }

    fn which(name: &str) -> std::path::PathBuf {
        crate::locate::on_path(name).unwrap_or_else(|| name.into())
    }
}
