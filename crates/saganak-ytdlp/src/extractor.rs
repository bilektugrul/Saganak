//! Asking yt-dlp what a page holds.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use saganak_helpers::Program;
use saganak_helpers::process::{self, RunError};

use crate::error::{ExtractError, classify};
use crate::model::{Page, PlaylistEntry, VideoInfo, parse, playlist_entry};

const CACHE_FOR: Duration = Duration::from_mins(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a list read may go without a new entry, and longer while yt-dlp skips to a later first entry.
const LIST_IDLE: Duration = Duration::from_secs(60);
const LIST_SKIP_IDLE: Duration = Duration::from_secs(300);
/// List options that clash with reading a list in order, lazily.
const LIST_CLASHES: &[&str] = &[
    "-I",
    "--playlist-items",
    "--playlist-reverse",
    "--playlist-random",
    "--playlist-start",
    "--playlist-end",
];

/// Options that would make yt-dlp write, run or read files of its own choosing, or update itself.
const REFUSED: &[&str] = &[
    "--exec",
    "--exec-before-download",
    "-o",
    "--output",
    "-P",
    "--paths",
    "--config-locations",
    "--config-location",
    "-a",
    "--batch-file",
    "--load-info-json",
    "--plugin-dirs",
    "-U",
    "--update",
    "--update-to",
    "--cookies-from-browser",
    "--print-to-file",
    "--write-info-json",
    "--download-archive",
    "--alias",
    "--netrc-cmd",
];

/// Allowed options that are also the beginning of a refused one.
const NOT_REFUSED: &[&str] = &["--cookies", "--netrc", "--print"];

/// yt-dlp also takes long options cut short (`--exe`) and values written right after short ones (`-Pfolder`).
fn is_refused(name: &str) -> bool {
    if name.starts_with("--") {
        name.len() > 2 && !NOT_REFUSED.contains(&name) && REFUSED.iter().any(|r| r.starts_with(name))
    } else {
        REFUSED.iter().any(|r| !r.starts_with("--") && name.starts_with(r))
    }
}

/// Splits the user's extra options into words, refusing the ones in [`REFUSED`]; the refused lines are returned
/// as errors with the option that caused them.
pub fn extra_args(text: &str) -> Result<Vec<String>, Vec<String>> {
    let mut words = Vec::new();
    let mut refused = Vec::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let line_words = split_words(line);
        match line_words.iter().find(|w| is_refused(w.split('=').next().unwrap_or(w))) {
            Some(bad) => refused.push(bad.split('=').next().unwrap_or(bad).to_owned()),
            None => words.extend(line_words),
        }
    }
    if refused.is_empty() { Ok(words) } else { Err(refused) }
}

fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                started = false;
            }
            (_, c) => word.push(c),
        }
    }
    if started || !word.is_empty() {
        words.push(word);
    }
    words
}

/// What the Android runner's line about the time and memory yt-dlp took starts with.
const USAGE: &str = "saganak-usage: ";

/// yt-dlp's error output without the line the Android runner adds about the time and memory it took, and that line.
pub fn without_usage(stderr: &str) -> (String, Option<String>) {
    let usage = stderr
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix(USAGE))
        .map(str::to_owned);
    let rest = stderr
        .lines()
        .filter(|l| !l.starts_with(USAGE))
        .collect::<Vec<_>>()
        .join("\n");
    (rest, usage)
}

/// The program yt-dlp runs site scripts with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsRuntime {
    Node(PathBuf),
    QuickJs(PathBuf),
}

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
    /// For sites that hide their addresses behind scripts.
    pub js_runtime: Option<JsRuntime>,
    /// Let yt-dlp read the user's own config files.
    pub use_config: bool,
    pub extra_args: Vec<String>,
    /// How long yt-dlp may take; two minutes when not set.
    pub timeout: Option<Duration>,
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
    if let Some(runtime) = &options.js_runtime {
        let (name, path) = match runtime {
            JsRuntime::Node(path) => ("node:", path),
            JsRuntime::QuickJs(path) => {
                args.push("--no-js-runtimes".into());
                ("quickjs:", path)
            }
        };
        let mut value = OsString::from(name);
        value.push(path);
        args.push("--js-runtimes".into());
        args.push(value);
    }
    args.extend(options.extra_args.iter().map(OsString::from));
    args.push("--".into());
    args.push(url.into());
    args
}

/// The arguments for reading the entries `first..=last` (1 based) of the list at `url`, one JSON line each.
pub fn list_args(url: &str, options: &ProbeOptions, first: u64, last: u64) -> Vec<OsString> {
    let mut plain = options.clone();
    plain.playlist = true;
    plain.playlist_limit = None;
    plain.extra_args = without_clashes(&options.extra_args);
    let mut args = probe_args(url, &plain);
    args[0] = "-j".into();
    let at = args.iter().position(|a| a == "--").unwrap_or(args.len());
    args.splice(at..at, ["-I".into(), format!("{first}:{last}").into()]);
    args
}

fn without_clashes(extra: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip_value = false;
    for a in extra {
        if std::mem::take(&mut skip_value) {
            continue;
        }
        let name = a.split('=').next().unwrap_or(a);
        if LIST_CLASHES.contains(&name) {
            skip_value = !a.contains('=') && !matches!(name, "--playlist-reverse" | "--playlist-random");
            continue;
        }
        out.push(a.clone());
    }
    out
}

/// What a list read gives, in order: the list's own details first, then its entries; or, when the address turns
/// out to be a single video, that video alone.
#[derive(Clone, Debug, PartialEq)]
pub enum ListEvent {
    List {
        title: String,
        channel: Option<String>,
        count: Option<u64>,
    },
    Entry(PlaylistEntry),
    Video(Box<VideoInfo>),
}

/// A list being read by a running yt-dlp. Dropping it ends yt-dlp.
pub struct ListStream {
    lines: process::Lines,
    run_by: bool,
    started: bool,
    pending: Option<PlaylistEntry>,
    entries: u64,
}

impl ListStream {
    /// The next event; `None` once the list ended.
    pub async fn next(&mut self) -> Result<Option<ListEvent>, ExtractError> {
        if let Some(entry) = self.pending.take() {
            return Ok(Some(ListEvent::Entry(entry)));
        }
        loop {
            let Some(line) = self.lines.next_line().await.map_err(run_error)? else {
                return Ok(None);
            };
            let line = line.trim();
            if !line.starts_with('{') {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let is_entry = v.get("playlist_index").is_some() || v.get("_type").and_then(|t| t.as_str()) == Some("url");
            if !is_entry {
                if let Ok(Page::Video(video)) = parse(line) {
                    return Ok(Some(ListEvent::Video(video)));
                }
                continue;
            }
            let Some(entry) = playlist_entry(&v) else { continue };
            self.entries += 1;
            if !std::mem::replace(&mut self.started, true) {
                self.lines.set_idle(LIST_IDLE);
                let text = |k: &str| {
                    v.get(k)
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                };
                self.pending = Some(entry);
                return Ok(Some(ListEvent::List {
                    title: text("playlist_title").or_else(|| text("playlist")).unwrap_or_default(),
                    channel: text("playlist_channel").or_else(|| text("playlist_uploader")),
                    count: v.get("playlist_count").and_then(serde_json::Value::as_u64),
                }));
            }
            return Ok(Some(ListEvent::Entry(entry)));
        }
    }

    /// How many entries came so far.
    pub fn entries(&self) -> u64 {
        self.entries
    }

    /// Waits for yt-dlp to end; an error when it failed before giving anything.
    pub async fn finish(self) -> Result<(), ExtractError> {
        let (read_anything, run_by) = (self.started, self.run_by);
        let out = self.lines.finish().await.map_err(run_error)?;
        if out.success() || read_anything {
            Ok(())
        } else {
            Err(failure(&out, run_by, &without_usage(&out.stderr_text()).0))
        }
    }

    /// The end of yt-dlp's error output so far.
    pub fn stderr_tail(&self) -> String {
        self.lines.stderr_tail()
    }
}

fn run_error(e: RunError) -> ExtractError {
    match e {
        RunError::Timeout(..) => ExtractError::Timeout,
        RunError::Start(_, e) => ExtractError::Program(e.to_string()),
        RunError::Io(e) => ExtractError::Other(e.to_string()),
    }
}

/// Why yt-dlp gave nothing; `stderr` is its error output without the usage line.
fn failure(out: &process::Output, run_by: bool, stderr: &str) -> ExtractError {
    if run_by && out.code.is_none() {
        ExtractError::Stopped
    } else {
        classify(stderr)
    }
}

/// Reads pages with one yt-dlp program, remembering answers for ten minutes.
pub struct Extractor {
    program: Program,
    cache_for: Duration,
    cache: Mutex<HashMap<(String, bool), (Instant, Page)>>,
    usage: Mutex<HashMap<String, String>>,
}

impl Extractor {
    pub fn new(program: impl Into<Program>) -> Self {
        Self {
            program: program.into(),
            cache_for: CACHE_FOR,
            cache: Mutex::new(HashMap::new()),
            usage: Mutex::new(HashMap::new()),
        }
    }

    /// Remembers answers for `cache_for` instead of ten minutes; zero remembers nothing.
    #[must_use]
    pub fn caching_for(mut self, cache_for: Duration) -> Self {
        self.cache_for = cache_for;
        self
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    pub fn cache_for(&self) -> Duration {
        self.cache_for
    }

    fn cached(&self, key: &(String, bool)) -> Option<Page> {
        let mut cache = self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.retain(|_, (at, _)| at.elapsed() < self.cache_for);
        cache.get(key).map(|(_, page)| page.clone())
    }

    /// Forgets the answer for `url`, so the next read asks yt-dlp again (for fresh, unexpired addresses).
    pub fn forget(&self, url: &str) {
        let mut cache = self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.retain(|(u, _), _| u != url);
    }

    /// The time and memory the last read of `url` took, when the program's runner reports them.
    pub fn take_usage(&self, url: &str) -> Option<String> {
        self.usage
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(url)
    }

    /// What `url` holds.
    pub async fn probe(&self, url: &str, options: &ProbeOptions) -> Result<Page, ExtractError> {
        let key = (url.to_owned(), options.playlist);
        if let Some(page) = self.cached(&key) {
            return Ok(page);
        }
        let out = process::run_program(
            &self.program,
            probe_args(url, options),
            options.timeout.unwrap_or(PROBE_TIMEOUT),
        )
        .await
        .map_err(run_error)?;
        let (stderr, usage) = without_usage(&out.stderr_text());
        if let Some(usage) = usage {
            self.usage
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(url.to_owned(), usage);
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut page = match parse(stdout.trim()) {
            Ok(page) if out.success() || !stdout.trim().is_empty() => page,
            _ => return Err(failure(&out, self.program.is_run_by(), &stderr)),
        };
        if let (Page::Video(v), Some(jar)) = (&mut page, &options.cookies)
            && let Ok(text) = std::fs::read_to_string(jar)
        {
            for f in &mut v.formats {
                let address = f.url.as_deref().or(f.manifest_url.as_deref()).unwrap_or_default();
                if let Some(cookies) = jar_cookies(&text, address) {
                    f.cookies = Some(cookies);
                }
            }
        }
        if let Page::Video(v) = &page
            && !v.formats.is_empty()
            && v.formats.iter().all(|f| f.drm)
        {
            return Err(ExtractError::Drm);
        }
        if self.cache_for.is_zero() {
            return Ok(page);
        }
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, (Instant::now(), page.clone()));
        Ok(page)
    }
}

impl Extractor {
    /// Starts reading the entries `first..=last` of the list at `url`, entry by entry as yt-dlp finds them. Doesn't
    /// use or fill the answer cache.
    pub fn stream_list(
        &self,
        url: &str,
        options: &ProbeOptions,
        first: u64,
        last: u64,
    ) -> Result<ListStream, ExtractError> {
        let idle = if first > 1 {
            LIST_SKIP_IDLE
        } else {
            options.timeout.unwrap_or(LIST_IDLE)
        };
        let lines = process::spawn_lines(
            &self.program,
            list_args(url, options, first, last),
            &[("PYTHONUNBUFFERED", "1")],
            idle,
        )
        .map_err(run_error)?;
        Ok(ListStream {
            lines,
            run_by: self.program.is_run_by(),
            started: false,
            pending: None,
            entries: 0,
        })
    }
}

/// The cookies of yt-dlp's cookie file (Netscape format) that go with `url`, as a `Cookie` header. yt-dlp writes the
/// file when it ends, so it holds the values a site changed while the page was read, which the JSON's own `cookies`
/// field may not (`TikTok` replaces `tt_chain_token` after its challenge).
pub fn jar_cookies(text: &str, url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#', ':']).next()?.to_ascii_lowercase();
    let mut pairs: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [domain, _, _, _, _, name, value] = fields[..] else {
            continue;
        };
        let domain = domain.trim_start_matches('.').to_ascii_lowercase();
        if !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}"))) {
            pairs.retain(|p| p.split('=').next() != Some(name));
            pairs.push(format!("{name}={value}"));
        }
    }
    (!pairs.is_empty()).then(|| pairs.join("; "))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn list_arguments_read_one_line_per_entry_in_order() {
        let options = ProbeOptions {
            playlist_limit: Some(5),
            extra_args: vec![
                "--playlist-reverse".into(),
                "-I".into(),
                "3:4".into(),
                "--playlist-items=9".into(),
                "--geo-bypass".into(),
            ],
            ..ProbeOptions::default()
        };
        let args: Vec<String> = list_args("https://x/list", &options, 51, 100)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        assert_eq!(args[0], "-j");
        assert!(args.contains(&"--flat-playlist".into()) && args.contains(&"--lazy-playlist".into()));
        assert!(args.windows(2).any(|w| w == ["-I", "51:100"]));
        assert!(
            !args
                .iter()
                .any(|a| a.contains("reverse") || a == "3:4" || a.starts_with("--playlist-items"))
        );
        assert!(args.contains(&"--geo-bypass".into()));
        assert_eq!(&args[args.len() - 2..], ["--", "https://x/list"]);
    }

    /// A stand-in yt-dlp printing `first`, waiting a second, printing `rest`, then exiting with `code` (and an
    /// error line).
    fn fake_list(dir: &Path, first: &str, rest: &str, code: i32) -> PathBuf {
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, first).unwrap();
        std::fs::write(&b, rest).unwrap();
        let secs = if rest.is_empty() { 0 } else { 3 };
        let (path, script) = if cfg!(windows) {
            (
                dir.join("yt-dlp.cmd"),
                format!(
                    "@echo off\r\ntype \"{}\"\r\nping -n {} 127.0.0.1 >NUL\r\ntype \"{}\"\r\necho ERROR: broke 1>&2\r\nexit /b {code}\r\n",
                    a.display(),
                    secs + 1,
                    b.display()
                ),
            )
        } else {
            (
                dir.join("yt-dlp.sh"),
                format!(
                    "#!/bin/sh\ncat '{}'\nsleep {secs}\ncat '{}'\necho 'ERROR: broke' >&2\nexit {code}\n",
                    a.display(),
                    b.display()
                ),
            )
        };
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    fn line(n: u64) -> String {
        format!(
            "{{\"_type\":\"url\",\"id\":\"v{n}\",\"url\":\"https://y/v{n}\",\"title\":\"Video {n}\",\"playlist_index\":{n},\"playlist_title\":\"Uploads\",\"playlist_channel\":\"Chan\",\"playlist_count\":null}}\n"
        )
    }

    #[tokio::test]
    async fn streams_list_entries_as_they_come() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let first = format!("{}{}", line(1), line(2));
        let program = fake_list(dir.path(), &first, &line(3), 0);
        let extractor = Extractor::new(&program);
        let mut stream = extractor
            .stream_list("https://y/list", &ProbeOptions::default(), 1, 1000)
            .unwrap();
        let started = Instant::now();
        assert_eq!(
            stream.next().await.unwrap(),
            Some(ListEvent::List {
                title: "Uploads".into(),
                channel: Some("Chan".into()),
                count: None
            })
        );
        let Some(ListEvent::Entry(e)) = stream.next().await.unwrap() else {
            panic!("an entry")
        };
        assert_eq!((e.number, e.id.as_str()), (Some(1), "v1"));
        assert!(
            started.elapsed() < Duration::from_millis(2500),
            "the first entries waited for the rest"
        );
        assert!(matches!(stream.next().await.unwrap(), Some(ListEvent::Entry(_))));
        assert!(matches!(stream.next().await.unwrap(), Some(ListEvent::Entry(e)) if e.number == Some(3)));
        assert_eq!(stream.next().await.unwrap(), None);
        assert_eq!(stream.entries(), 3);
        stream.finish().await.unwrap();
    }

    #[tokio::test]
    async fn an_empty_list_is_no_error_and_a_failure_is_classified() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let ok = Extractor::new(fake_list(dir.path(), "", "", 0));
        let mut stream = ok
            .stream_list("https://y/list", &ProbeOptions::default(), 1, 10)
            .unwrap();
        assert_eq!(stream.next().await.unwrap(), None);
        stream.finish().await.unwrap();

        let dir = saganak_tempdir::tempdir().unwrap();
        let bad = Extractor::new(fake_list(dir.path(), "", "", 1));
        let mut stream = bad
            .stream_list("https://y/list", &ProbeOptions::default(), 1, 10)
            .unwrap();
        assert_eq!(stream.next().await.unwrap(), None);
        assert!(stream.finish().await.is_err());
    }

    #[tokio::test]
    async fn a_single_video_comes_whole() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let video = "{\"id\":\"abc\",\"title\":\"One\",\"formats\":[]}\n";
        let extractor = Extractor::new(fake_list(dir.path(), video, "", 0));
        let mut stream = extractor
            .stream_list("https://y/watch", &ProbeOptions::default(), 1, 10)
            .unwrap();
        let Some(ListEvent::Video(v)) = stream.next().await.unwrap() else {
            panic!("a video")
        };
        assert_eq!(v.title, "One");
    }

    #[test]
    fn takes_the_cookie_file_values_for_the_host() {
        let jar = "# Netscape HTTP Cookie File\n.tiktok.com\tTRUE\t/\tTRUE\t0\tttwid\ta\n\
                   #HttpOnly_.tiktok.com\tTRUE\t/\tTRUE\t0\ttt_chain_token\tnew\n\
                   .example.com\tTRUE\t/\tFALSE\t0\tother\tx\n";
        assert_eq!(
            jar_cookies(jar, "https://v16-webapp-prime.tiktok.com/video/1").as_deref(),
            Some("ttwid=a; tt_chain_token=new")
        );
        assert_eq!(jar_cookies(jar, "https://youtube.com/x"), None);
    }
    #[test]
    fn refuses_extra_options_that_touch_files() {
        assert_eq!(
            extra_args("--extractor-args \"youtube:player_client=web\"\n# note\n--geo-bypass"),
            Ok(vec![
                "--extractor-args".to_owned(),
                "youtube:player_client=web".to_owned(),
                "--geo-bypass".to_owned()
            ])
        );
        assert_eq!(
            extra_args("--exec rm\n-o x.mp4\n--output=y\n-otemplate\n--sleep-requests 1"),
            Err(vec![
                "--exec".into(),
                "-o".into(),
                "--output".into(),
                "-otemplate".into()
            ])
        );
        assert_eq!(
            extra_args("--netrc-cmd x\n--exe rm\n-Pout\n--cookies-from b"),
            Err(vec![
                "--netrc-cmd".into(),
                "--exe".into(),
                "-Pout".into(),
                "--cookies-from".into()
            ])
        );
        assert!(extra_args("--cookies c.txt\n--netrc\n--print title\n-4").is_ok());
    }

    #[test]
    fn builds_the_arguments() {
        let args = probe_args(
            "https://x/-y",
            &ProbeOptions {
                playlist: true,
                playlist_limit: Some(50),
                cookies: Some("c.txt".into()),
                js_runtime: Some(JsRuntime::Node("n/node".into())),
                ..ProbeOptions::default()
            },
        );
        let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.contains(&"--ignore-config".into()));
        assert!(args.contains(&"--flat-playlist".into()));
        assert!(args.windows(2).any(|w| w == ["--playlist-items", "1:50"]));
        assert!(args.windows(2).any(|w| w == ["--js-runtimes", "node:n/node"]));
        assert!(!args.contains(&"--no-js-runtimes".into()));
        assert_eq!(&args[args.len() - 2..], ["--", "https://x/-y"]);
    }

    #[test]
    fn quickjs_replaces_the_default_runtimes() {
        let options = ProbeOptions {
            js_runtime: Some(JsRuntime::QuickJs("lib/qjs".into())),
            ..ProbeOptions::default()
        };
        let args: Vec<String> = probe_args("https://x/y", &options)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        assert!(
            args.windows(3)
                .any(|w| w == ["--no-js-runtimes", "--js-runtimes", "quickjs:lib/qjs"])
        );
    }

    #[tokio::test]
    async fn the_usage_line_is_not_an_error() {
        let usage = "python 4.1 s 95 MB, js 5.0 s 140 MB";
        let text = format!("ERROR: [youtube] x: Video unavailable\n{USAGE}{usage}\n");
        assert_eq!(
            without_usage(&text),
            ("ERROR: [youtube] x: Video unavailable".into(), Some(usage.into()))
        );
        assert_eq!(without_usage("one\ntwo"), ("one\ntwo".into(), None));

        let dir = saganak_tempdir::tempdir().unwrap();
        let json = dir.path().join("empty.json");
        std::fs::write(&json, "").unwrap();
        let ex = Extractor::new(fake(dir.path(), &json, &format!("{USAGE}{usage}"), 1));
        let res = ex.probe("https://y/4", &ProbeOptions::default()).await;
        assert_eq!(
            res,
            Err(ExtractError::Other("yt-dlp stopped without saying why".into()))
        );
        assert_eq!(ex.take_usage("https://y/4").as_deref().map(str::trim), Some(usage));
        assert_eq!(ex.take_usage("https://y/4"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_killed_run_helper_was_stopped() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let file = dir.path().join("yt-dlp");
        std::fs::write(&file, "kill -9 $$\n").unwrap();
        let runner = saganak_helpers::Runner {
            exe: "/bin/sh".into(),
            args: Vec::new(),
            env: Vec::new(),
        };
        let ex = Extractor::new(Program::run_by(runner, file));
        let options = ProbeOptions::default();
        assert_eq!(ex.probe("https://y/5", &options).await, Err(ExtractError::Stopped));
        let mut stream = ex.stream_list("https://y/list", &options, 1, 10).unwrap();
        assert_eq!(stream.next().await.unwrap(), None);
        assert_eq!(stream.finish().await, Err(ExtractError::Stopped));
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
        let dir = saganak_tempdir::tempdir().unwrap();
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
        let dir = saganak_tempdir::tempdir().unwrap();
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
