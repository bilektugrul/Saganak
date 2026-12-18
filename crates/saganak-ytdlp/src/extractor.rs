//! Asking yt-dlp what a page holds.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use saganak_helpers::process::{self, RunError};

use crate::error::{ExtractError, classify};
use crate::model::{Page, parse};

const CACHE_FOR: Duration = Duration::from_mins(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProbeOptions {
    /// List a playlist or channel's entries instead of the one video the address also names.
    pub playlist: bool,
    /// The largest number of list entries to read.
    pub playlist_limit: Option<u32>,
    pub proxy: Option<String>,
    pub user_agent: Option<String>,
    /// A Netscape cookie file for the site.
    pub cookies: Option<PathBuf>,
    /// Node.js for sites that hide their addresses behind scripts.
    pub js_runtime: Option<PathBuf>,
    /// Let yt-dlp read the user's own config files.
    pub use_config: bool,
    pub extra_args: Vec<String>,
}

/// The arguments for reading `url`.
pub fn probe_args(url: &str, options: &ProbeOptions) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-J",
        "--encoding",
        "utf-8",
        "--no-progress",
        "--color",
        "never",
        "--no-plugin-dirs",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if !options.use_config {
        args.push("--ignore-config".into());
    }
    if options.playlist {
        args.extend(["--flat-playlist", "--lazy-playlist"].map(OsString::from));
        if let Some(n) = options.playlist_limit {
            args.extend(["--playlist-items".into(), format!("1:{n}").into()]);
        }
    } else {
        args.push("--no-playlist".into());
    }
    if let Some(proxy) = &options.proxy {
        args.extend(["--proxy".into(), proxy.into()]);
    }
    if let Some(ua) = &options.user_agent {
        args.extend(["--user-agent".into(), ua.into()]);
    }
    if let Some(cookies) = &options.cookies {
        args.push("--cookies".into());
        args.push(cookies.into());
    }
    if let Some(node) = &options.js_runtime {
        let mut value = OsString::from("node:");
        value.push(node);
        args.push("--js-runtimes".into());
        args.push(value);
    }
    args.extend(options.extra_args.iter().map(OsString::from));
    args.push("--".into());
    args.push(url.into());
    args
}

/// Reads pages with one yt-dlp program, remembering answers for ten minutes.
pub struct Extractor {
    program: PathBuf,
    cache: Mutex<HashMap<(String, bool), (Instant, Page)>>,
}

impl Extractor {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    fn cached(&self, key: &(String, bool)) -> Option<Page> {
        let mut cache = self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.retain(|_, (at, _)| at.elapsed() < CACHE_FOR);
        cache.get(key).map(|(_, page)| page.clone())
    }

    /// Forgets the answer for `url`, so the next read asks yt-dlp again (for fresh, unexpired addresses).
    pub fn forget(&self, url: &str) {
        let mut cache = self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.retain(|(u, _), _| u != url);
    }

    /// What `url` holds.
    pub async fn probe(&self, url: &str, options: &ProbeOptions) -> Result<Page, ExtractError> {
        let key = (url.to_owned(), options.playlist);
        if let Some(page) = self.cached(&key) {
            return Ok(page);
        }
        let out = process::run(&self.program, probe_args(url, options), PROBE_TIMEOUT)
            .await
            .map_err(|e| match e {
                RunError::Timeout(..) => ExtractError::Timeout,
                RunError::Start(_, e) => ExtractError::Program(e.to_string()),
                RunError::Io(e) => ExtractError::Other(e.to_string()),
            })?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let page = match parse(stdout.trim()) {
            Ok(page) if out.success() || !stdout.trim().is_empty() => page,
            _ => return Err(classify(&out.stderr_text())),
        };
        if let Page::Video(v) = &page
            && !v.formats.is_empty()
            && v.formats.iter().all(|f| f.drm)
        {
            return Err(ExtractError::Drm);
        }
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, (Instant::now(), page.clone()));
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_arguments() {
        let args = probe_args(
            "https://x/-y",
            &ProbeOptions {
                playlist: true,
                playlist_limit: Some(50),
                cookies: Some("c.txt".into()),
                js_runtime: Some("n/node".into()),
                ..ProbeOptions::default()
            },
        );
        let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.contains(&"--ignore-config".into()));
        assert!(args.contains(&"--flat-playlist".into()));
        assert!(args.windows(2).any(|w| w == ["--playlist-items", "1:50"]));
        assert!(args.windows(2).any(|w| w == ["--js-runtimes", "node:n/node"]));
        assert_eq!(&args[args.len() - 2..], ["--", "https://x/-y"]);
    }

    fn fake(dir: &Path, stdout_file: &Path, stderr: &str, code: i32) -> PathBuf {
        if cfg!(windows) {
            let p = dir.join("fake.cmd");
            std::fs::write(
                &p,
                format!(
                    "@echo off\r\ntype \"{}\"\r\necho {stderr} 1>&2\r\nexit /b {code}\r\n",
                    stdout_file.display()
                ),
            )
            .unwrap();
            p
        } else {
            let p = dir.join("fake.sh");
            std::fs::write(
                &p,
                format!(
                    "#!/bin/sh\ncat '{}'\necho '{stderr}' >&2\nexit {code}\n",
                    stdout_file.display()
                ),
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            p
        }
    }

    #[tokio::test]
    async fn reads_a_page_and_remembers_it() {
        let dir = tempfile::tempdir().unwrap();
        let json = dir.path().join("out.json");
        std::fs::write(&json, include_str!("../tests/data/youtube.json")).unwrap();
        let program = fake(dir.path(), &json, "", 0);
        let ex = Extractor::new(&program);
        let Page::Video(v) = ex.probe("https://y/1", &ProbeOptions::default()).await.unwrap() else {
            panic!()
        };
        assert_eq!(v.title, "Me at the zoo");
        std::fs::remove_file(&json).unwrap();
        assert!(
            ex.probe("https://y/1", &ProbeOptions::default()).await.is_ok(),
            "from the cache"
        );
        ex.forget("https://y/1");
        assert!(ex.probe("https://y/1", &ProbeOptions::default()).await.is_err());
    }

    #[tokio::test]
    async fn reports_what_went_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let json = dir.path().join("empty.json");
        std::fs::write(&json, "").unwrap();
        let program = fake(dir.path(), &json, "ERROR: [youtube] x: Video unavailable", 1);
        let res = Extractor::new(&program)
            .probe("https://y/2", &ProbeOptions::default())
            .await;
        assert_eq!(res, Err(ExtractError::Unavailable));
        let res = Extractor::new(dir.path().join("missing.exe"))
            .probe("https://y/3", &ProbeOptions::default())
            .await;
        assert!(matches!(res, Err(ExtractError::Program(_))));
    }
}
