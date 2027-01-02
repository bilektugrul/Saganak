//! Video pages read with yt-dlp: finding the program, reading a page, and turning a saved choice back into a
//! stream each time the download starts (the format addresses expire).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use saganak_domain::download::Download;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::request::{PageSource, RequestOptions};
use saganak_domain::settings::ProxyMode;
use saganak_engine::now_ms;
use saganak_helpers::{Found, Helper, Program, Source, install, locate};
use saganak_net::DownloadError;
use saganak_net::tunnel::Tunnel;
use saganak_stream::{Stream, Subtitle};
use saganak_ytdlp::choose::{Preference, Selection, find_again};
use saganak_ytdlp::{ExtractError, Extractor, JsRuntime, Page, ProbeOptions, VideoInfo};

use crate::ports::HelperKind;
use crate::service::{DownloadService, Inner, lock, proxy_for};

/// How long a page read before adding stays good for starting the download.
const FRESH_MS: i64 = 10 * 60 * 1000;

/// The saved choice for `selection`, with the subtitle languages to fetch.
pub fn page_source(selection: &Selection<'_>, subtitles: Vec<String>) -> PageSource {
    PageSource {
        video: selection.main.id.clone(),
        audio: selection.audio.iter().map(|a| a.id.clone()).collect(),
        subtitles,
        height: selection.main.height,
        vcodec: selection.main.vcodec.clone(),
    }
}

/// Sites whose video servers refuse connections that don't look like a browser's (`TikTok`).
fn needs_browser_tls(url: &str) -> bool {
    let host = url
        .split_once("://")
        .map_or(url, |(_, r)| r)
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or_default();
    let host = host.to_ascii_lowercase();
    ["tiktok.com"]
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// Removes the cookie file yt-dlp read once the read is over. Windows refuses while a yt-dlp that was just ended
/// still has it open, so it is tried again for a while.
pub(crate) struct CookieFile(pub(crate) PathBuf);

impl Drop for CookieFile {
    fn drop(&mut self) {
        if is_removed(&self.0) {
            return;
        }
        let file = std::mem::take(&mut self.0);
        let _ = std::thread::Builder::new().spawn(move || {
            for _ in 0..50 {
                std::thread::sleep(Duration::from_millis(100));
                if is_removed(&file) {
                    return;
                }
            }
        });
    }
}

fn is_removed(file: &Path) -> bool {
    match std::fs::remove_file(file) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

fn is_cookie_file(name: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    name.strip_prefix("cookies-")
        .and_then(|n| n.strip_suffix(".txt"))
        .and_then(|n| n.split_once('-'))
        .is_some_and(|(at, n)| number(at) && number(n))
}

/// Removes the cookie files left in `cache` by runs that ended while yt-dlp was reading. No page may be being read
/// with it.
pub fn clear_old_cookies(cache: &Path) {
    for entry in std::fs::read_dir(cache.join("ytdlp")).into_iter().flatten().flatten() {
        if is_cookie_file(&entry.file_name().to_string_lossy()) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The cookies of a `Cookie` header in the Netscape file yt-dlp reads, for `url`'s site.
pub fn cookie_file_text(url: &str, cookies: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#', ':']).next()?.to_ascii_lowercase();
    let site = host.strip_prefix("www.").unwrap_or(&host);
    if site.is_empty() {
        return None;
    }
    let secure = if url.starts_with("https://") { "TRUE" } else { "FALSE" };
    let mut text = String::from("# Netscape HTTP Cookie File\n");
    for pair in cookies.split(';') {
        let Some((name, value)) = pair.trim().split_once('=') else {
            continue;
        };
        if name.is_empty() || name.contains(['\t', '\n']) || value.contains(['\t', '\n']) {
            continue;
        }
        let _ = writeln!(text, ".{site}\tTRUE\t/\t{secure}\t0\t{name}\t{value}");
    }
    Some(text)
}

pub(crate) fn write_cookie_file(cache: &Path, url: &str, cookies: &str) -> Option<CookieFile> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let text = cookie_file_text(url, cookies)?;
    let dir = cache.join("ytdlp");
    std::fs::create_dir_all(&dir).ok()?;
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = CookieFile(dir.join(format!("cookies-{}-{n}.txt", now_ms())));
    std::fs::write(&file.0, text).ok()?;
    Some(file)
}

fn to_download_error(e: ExtractError) -> DownloadError {
    match e {
        ExtractError::Network(_) | ExtractError::Timeout | ExtractError::Stopped | ExtractError::RateLimited => {
            DownloadError::network(e.to_string(), saganak_net::NetCause::Other)
        }
        other => DownloadError::Http {
            code: 0,
            message: other.to_string(),
        },
    }
}

impl Inner {
    pub(crate) fn helpers_dir(&self) -> PathBuf {
        self.platform
            .helpers_dir()
            .unwrap_or_else(|| self.platform.cache_dir().join("helpers"))
    }

    pub(crate) fn find_helper(&self, helper: Helper) -> Option<Found> {
        match self.platform.helper_kind() {
            HelperKind::Program => {}
            HelperKind::Script if helper == Helper::YtDlp => {
                return install::current(&self.helpers_dir(), helper).map(|path| Found {
                    path,
                    source: Source::Own,
                });
            }
            HelperKind::Script | HelperKind::Unsupported => return None,
        }
        let settings = self.settings();
        let chosen = match helper {
            Helper::YtDlp => settings.ytdlp_path.clone(),
            Helper::Node => settings.node_path.clone(),
        };
        locate::find(helper, chosen.as_deref().map(Path::new), &self.helpers_dir())
    }

    fn ytdlp_program(&self, file: PathBuf) -> Result<Program, ExtractError> {
        match self.platform.helper_kind() {
            HelperKind::Program => Ok(file.into()),
            HelperKind::Script => self
                .platform
                .script_runner()
                .map(|r| Program::run_by(r.python, file))
                .map_err(ExtractError::Program),
            HelperKind::Unsupported => Err(ExtractError::Program("this build can't run yt-dlp".into())),
        }
    }

    /// The version the user stays on. It can't be chosen where helpers run as scripts, so one from another
    /// computer's backup doesn't count there.
    pub(crate) fn ytdlp_pinned(&self) -> Option<String> {
        match self.platform.helper_kind() {
            HelperKind::Script => None,
            HelperKind::Program | HelperKind::Unsupported => self.settings().ytdlp_pinned.clone(),
        }
    }

    pub(crate) fn extractor(&self) -> Result<Arc<Extractor>, ExtractError> {
        let found = self
            .find_helper(Helper::YtDlp)
            .ok_or_else(|| ExtractError::Program("yt-dlp is not installed".into()))?;
        let cache_for = Duration::from_secs(u64::from(self.settings().ytdlp_cache_minutes) * 60);
        let program = self.ytdlp_program(found.path)?;
        let mut slot = lock(&self.extractor);
        match slot.as_ref() {
            Some(e) if *e.program() == program && e.cache_for() == cache_for => Ok(Arc::clone(e)),
            _ => {
                let e = Arc::new(Extractor::new(program).caching_for(cache_for));
                *slot = Some(Arc::clone(&e));
                Ok(e)
            }
        }
    }

    /// The options for reading `url`, and the local proxy they point to while it lives.
    pub(crate) async fn probe_options(&self, url: &str, playlist: bool) -> (ProbeOptions, Option<Tunnel>) {
        let settings = self.settings();
        let mut options = ProbeOptions {
            playlist,
            playlist_limit: playlist.then_some(1000),
            js_runtime: self.find_helper(Helper::Node).map(|n| JsRuntime::Node(n.path)),
            use_config: settings.ytdlp_use_config,
            extra_args: saganak_ytdlp::extra_args(&settings.ytdlp_extra_args).unwrap_or_default(),
            timeout: Some(Duration::from_secs(u64::from(
                settings.ytdlp_timeout_secs.clamp(30, 300),
            ))),
            ..ProbeOptions::default()
        };
        if self.platform.helper_kind() == HelperKind::Script {
            options.js_runtime = self
                .platform
                .script_runner()
                .ok()
                .map(|r| JsRuntime::QuickJs(r.quickjs));
            options.use_config = false;
            options.extra_args.clear();
        }
        let user_proxy = match settings.proxy_mode {
            ProxyMode::Direct => None,
            _ => match proxy_for(&settings, self.platform.as_ref()) {
                saganak_net::ProxyChoice::Fixed(p) => Some(p),
                saganak_net::ProxyChoice::Lookup(f) => f(url),
                _ => None,
            },
        };
        if let Some(proxy) = user_proxy {
            options.proxy = Some(proxy);
            return (options, None);
        }
        let client = self.client();
        match Tunnel::start(client.resolver(), client.config().local_address).await {
            Ok(tunnel) => {
                options.proxy = Some(tunnel.proxy_url());
                (options, Some(tunnel))
            }
            Err(_) => (options, None),
        }
    }

    /// Reads the page; the browser's `cookies` are sent only when it can't be read without them, since some sites
    /// (`YouTube`) offer fewer formats to a signed-in reader.
    pub(crate) async fn probe_page(
        &self,
        url: &str,
        playlist: bool,
        fresh: bool,
        cookies: Option<&str>,
    ) -> Result<Page, ExtractError> {
        let plain = self.read_page(url, playlist, fresh, None).await;
        let cookies = cookies.filter(|c| !c.trim().is_empty());
        match (plain, cookies) {
            (Err(e), Some(c))
                if !matches!(
                    e,
                    ExtractError::Timeout | ExtractError::Stopped | ExtractError::Network(_)
                ) =>
            {
                self.read_page(url, playlist, true, Some(c)).await
            }
            (Ok(Page::Video(info)), Some(c)) if !info.formats.iter().any(saganak_ytdlp::choose::usable) => {
                self.read_page(url, playlist, true, Some(c)).await
            }
            (plain, _) => plain,
        }
    }

    async fn read_page(
        &self,
        url: &str,
        playlist: bool,
        fresh: bool,
        cookies: Option<&str>,
    ) -> Result<Page, ExtractError> {
        let _slot = self.page_slots.acquire().await;
        let extractor = self.extractor()?;
        if fresh {
            extractor.forget(url);
        }
        let (mut options, _tunnel) = self.probe_options(url, playlist).await;
        let cookie_file = write_cookie_file(&self.platform.cache_dir(), url, cookies.unwrap_or_default());
        options.cookies = cookie_file.as_ref().map(|f| f.0.clone());
        match self.timed_probe(&extractor, url, &options).await {
            Err(ExtractError::Outdated(why)) if self.may_update_ytdlp() => {
                if matches!(self.update_ytdlp().await, Ok(Some(_))) {
                    let extractor = self.extractor()?;
                    self.timed_probe(&extractor, url, &options).await
                } else {
                    Err(ExtractError::Outdated(why))
                }
            }
            other => other,
        }
    }

    /// Reads the page and notes what it took, where yt-dlp's runner reports it (Android).
    async fn timed_probe(
        &self,
        extractor: &Extractor,
        url: &str,
        options: &ProbeOptions,
    ) -> Result<Page, ExtractError> {
        let started = Instant::now();
        let page = extractor.probe(url, options).await;
        if let Some(usage) = extractor.take_usage(url) {
            let host = url::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            self.log.log(
                LogLevel::Info,
                LogCategory::Probe,
                None,
                &format!(
                    "yt-dlp read a page of {host} in {:.1} s ({usage})",
                    started.elapsed().as_secs_f64()
                ),
                None,
            );
        }
        page
    }

    /// Whether Sağanak may update its own yt-dlp now: it is the one in use, updates are on and the connection
    /// isn't metered.
    pub(crate) fn may_update_ytdlp(&self) -> bool {
        let settings = self.settings();
        settings.ytdlp_update_on_failure
            && self.ytdlp_pinned().is_none()
            && (self.network.borrow().unmetered || settings.ytdlp_check_metered)
            && self.find_helper(Helper::YtDlp).is_some_and(|f| f.source == Source::Own)
    }

    /// What to pick for a list entry whose formats weren't read when it was added: `source.height` caps the height,
    /// a `vcodec` of "audio" asks for sound alone.
    fn list_preference(&self, source: &PageSource) -> Preference {
        let settings = self.settings();
        let audio_only = source.vcodec.as_deref() == Some("audio");
        Preference {
            max_height: source.height.filter(|h| *h > 0),
            compatible: settings.video_compatible,
            audio_language: Some(settings.video_audio_language.trim().to_owned()).filter(|l| !l.is_empty()),
            can_mux: self.platform.ffmpeg().is_some(),
            audio_only,
        }
    }

    /// The stream for a download made from a video page, read anew, and the request options its formats need.
    pub(crate) async fn page_stream(&self, d: &Download) -> Result<(Stream, RequestOptions), DownloadError> {
        let source = d
            .page
            .as_ref()
            .ok_or_else(|| DownloadError::Unknown("not a video page".into()))?;
        let fresh = d.failure.is_some() || now_ms() - d.created_at > FRESH_MS;
        let page = self
            .probe_page(&d.url, false, fresh, d.options.cookies.as_deref())
            .await
            .map_err(to_download_error)?;
        let Page::Video(info) = page else {
            return Err(DownloadError::Unknown("the page is a list, not a video".into()));
        };
        let unavailable = || DownloadError::Http {
            code: 0,
            message: "the chosen format is no longer offered".into(),
        };
        let (video, audio) = if source.video.is_empty() {
            let pref = self.list_preference(source);
            let picked = saganak_ytdlp::choose::choose(&info, &pref).ok_or_else(unavailable)?;
            (picked.main, picked.audio)
        } else {
            let video =
                find_again(&info, &source.video, source.height, source.vcodec.as_deref()).ok_or_else(unavailable)?;
            let audio = source
                .audio
                .iter()
                .map(|id| find_again(&info, id, None, None).ok_or_else(unavailable))
                .collect::<Result<Vec<_>, _>>()?;
            (video, audio)
        };
        let mut headers: BTreeMap<String, String> = BTreeMap::new();
        for f in std::iter::once(video).chain(audio.iter().copied()) {
            headers.extend(f.headers.clone());
        }
        let mut request = d.options.clone();
        let site_cookies: Vec<&str> = std::iter::once(video)
            .chain(audio.iter().copied())
            .filter_map(|f| f.cookies.as_deref())
            .collect();
        if let Some(first) = site_cookies.first() {
            request.cookies = Some(merge_cookies(request.cookies.as_deref().unwrap_or_default(), first));
        }
        if let Some(ua) = headers.remove("User-Agent") {
            request.user_agent = Some(ua);
        }
        request.headers.extend(headers);
        if needs_browser_tls(&d.url) {
            request.browser_tls = true;
        }
        let subtitles = subtitles_for(&info, &source.subtitles);
        let can_mux = self.platform.ffmpeg().is_some();
        let mut stream = saganak_ytdlp::stream::build(
            &self.client(),
            video,
            &audio,
            subtitles,
            info.duration,
            &request,
            can_mux,
        )
        .await?;
        if can_mux {
            stream.chapters = saganak_ytdlp::stream::chapters(&info);
        }
        Ok((stream, request))
    }
}

fn subtitles_for(info: &VideoInfo, languages: &[String]) -> Vec<Subtitle> {
    languages
        .iter()
        .filter_map(|lang| {
            let track = info
                .subtitles
                .iter()
                .filter(|t| &t.language == lang)
                .min_by_key(|t| t.automatic)?;
            Some(Subtitle {
                url: track.best()?.url.clone(),
                label: track.name.clone(),
                language: Some(lang.clone()),
                is_default: false,
            })
        })
        .collect()
}

impl DownloadService {
    /// The yt-dlp in use, if there is one.
    pub fn ytdlp(&self) -> Option<Found> {
        self.inner.find_helper(Helper::YtDlp)
    }

    /// The Node.js yt-dlp runs site scripts with, if there is one.
    pub fn node(&self) -> Option<Found> {
        self.inner.find_helper(Helper::Node)
    }

    /// Where Sağanak keeps its own copies of yt-dlp and Node.js.
    pub fn helpers_dir(&self) -> PathBuf {
        self.inner.helpers_dir()
    }

    /// What to pick from a video page by default, by the settings.
    pub fn video_preference(&self, audio_only: bool) -> Preference {
        let settings = self.inner.settings();
        Preference {
            max_height: (settings.video_max_height > 0).then_some(settings.video_max_height),
            compatible: settings.video_compatible,
            audio_language: Some(settings.video_audio_language.trim().to_owned()).filter(|l| !l.is_empty()),
            can_mux: self.inner.platform.ffmpeg().is_some(),
            audio_only,
        }
    }

    /// Installs the newest yt-dlp as Sağanak's own copy when it isn't already; the new version, or `None` when it
    /// was the newest.
    pub async fn update_ytdlp(&self) -> Result<Option<String>, crate::HelperError> {
        self.inner.update_ytdlp().await
    }

    /// Makes the yt-dlp used before the last update the one in use again; its version.
    pub fn roll_back_ytdlp(&self) -> std::io::Result<Option<String>> {
        let dir = self.inner.helpers_dir();
        let back = install::roll_back(&dir, Helper::YtDlp)?;
        *lock(&self.inner.extractor) = None;
        Ok(back)
    }

    /// Installs the newest long-term-support Node.js as Sağanak's own copy.
    pub async fn install_own_node(&self, progress: impl Fn(u64, u64)) -> Result<PathBuf, crate::HelperError> {
        let release = self.latest_node().await?;
        self.install_node(&release, &self.inner.helpers_dir(), progress).await
    }

    /// Installs the newest yt-dlp as Sağanak's own copy.
    pub async fn install_own_ytdlp(&self, progress: impl Fn(u64, u64)) -> Result<PathBuf, crate::HelperError> {
        let release = self.latest_ytdlp().await?;
        let path = self
            .install_ytdlp(&release, &self.inner.helpers_dir(), progress)
            .await?;
        *lock(&self.inner.extractor) = None;
        Ok(path)
    }

    /// What `url` holds: one video with its formats, or (with `playlist`) a list of videos.
    pub async fn probe_page(&self, url: &str, playlist: bool) -> Result<Page, ExtractError> {
        self.inner.probe_page(url, playlist, false, None).await
    }

    /// Like [`Self::probe_page`], sending the browser's `cookies` ("a=1; b=2") for sites that need a sign-in.
    pub async fn probe_page_with_cookies(&self, url: &str, cookies: &str) -> Result<Page, ExtractError> {
        self.inner.probe_page(url, false, false, Some(cookies)).await
    }
}

/// The browser's cookies with yt-dlp's: a cookie yt-dlp ended with replaces the browser's of the same name, since the
/// file addresses it read are tied to its values.
fn merge_cookies(browser: &str, ytdlp: &str) -> String {
    let name = |pair: &str| pair.split_once('=').map_or(pair, |(n, _)| n).trim().to_owned();
    let theirs: Vec<&str> = ytdlp.split(';').map(str::trim).filter(|p| !p.is_empty()).collect();
    let taken: std::collections::HashSet<String> = theirs.iter().map(|p| name(p)).collect();
    let mut seen = std::collections::HashSet::new();
    browser
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty() && !taken.contains(&name(p)) && seen.insert(name(p)))
        .chain(theirs)
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn ytdlps_cookies_replace_the_browsers_of_the_same_name() {
        assert_eq!(
            super::merge_cookies("ttwid=old; theme=dark; ttwid=older", "ttwid=new; tt_chain_token=t"),
            "theme=dark; ttwid=new; tt_chain_token=t"
        );
        assert_eq!(super::merge_cookies("", "a=1"), "a=1");
    }

    use super::*;

    #[test]
    fn writes_browser_cookies_for_ytdlp() {
        let text = cookie_file_text("https://www.youtube.com/watch?v=x", "SID=abc; PREF=f6=8; bad").unwrap();
        assert_eq!(
            text,
            "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tabc\n.youtube.com\tTRUE\t/\tTRUE\t0\tPREF\tf6=8\n"
        );
        assert!(cookie_file_text("nope", "a=b").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn a_cookie_file_still_open_goes_once_it_is_closed() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = saganak_tempdir::tempdir().unwrap();
        let cookies = write_cookie_file(dir.path(), "https://y.test/1", "SID=abc").unwrap();
        let file = cookies.0.clone();
        // Shared for reading and writing but not for deleting, as Python opens files.
        let held = std::fs::OpenOptions::new()
            .write(true)
            .share_mode(3)
            .open(&file)
            .unwrap();
        drop(cookies);
        assert!(file.exists());
        drop(held);
        for _ in 0..200 {
            if !file.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{} is still there", file.display());
    }
}
