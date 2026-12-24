//! What went wrong, read from yt-dlp's error output.

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExtractError {
    #[error("yt-dlp doesn't know this site")]
    Unsupported,
    #[error("the site wants you signed in")]
    LoginRequired,
    #[error("the video is private")]
    Private,
    #[error("the video is not available")]
    Unavailable,
    #[error("the video is not available in your country")]
    GeoBlocked,
    #[error("the video is age-restricted")]
    AgeRestricted,
    #[error("the site is refusing too many requests")]
    RateLimited,
    #[error("the video is copy-protected")]
    Drm,
    #[error("the live stream hasn't started yet")]
    NotStarted,
    /// The site changed and yt-dlp needs an update.
    #[error("yt-dlp could not read the page; an update may fix it")]
    Outdated(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("yt-dlp didn't answer in time")]
    Timeout,
    /// The system ended a yt-dlp that an interpreter runs, most likely for memory.
    #[error("the system stopped yt-dlp")]
    Stopped,
    #[error("yt-dlp is missing or won't start: {0}")]
    Program(String),
    #[error("{0}")]
    Other(String),
}

impl ExtractError {
    /// Whether signing in in the browser (and sending the cookies) may help.
    pub const fn wants_cookies(&self) -> bool {
        matches!(
            self,
            Self::LoginRequired | Self::Private | Self::AgeRestricted | Self::RateLimited
        )
    }
}

/// The last `ERROR:` line yt-dlp printed, without its prefix, else the last line.
fn error_line(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let line = lines
        .iter()
        .rev()
        .find(|l| l.starts_with("ERROR:"))
        .or_else(|| lines.last())
        .copied()
        .unwrap_or_default();
    line.trim_start_matches("ERROR:").trim().to_owned()
}

/// The error yt-dlp's output describes.
pub fn classify(stderr: &str) -> ExtractError {
    let line = error_line(stderr);
    let lower = line.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&["unsupported url", "no suitable infoextractor"]) {
        ExtractError::Unsupported
    } else if has(&["drm protected", "this video is drm", "has_drm"]) {
        ExtractError::Drm
    } else if has(&[
        "sign in to confirm your age",
        "age-restricted",
        "age restricted",
        "inappropriate for some users",
    ]) {
        ExtractError::AgeRestricted
    } else if has(&[
        "not a bot",
        "http error 429",
        "too many requests",
        "rate-limit",
        "rate limit",
    ]) {
        ExtractError::RateLimited
    } else if has(&["private video", "this video is private", "is private"]) {
        ExtractError::Private
    } else if has(&[
        "login required",
        "logged-in",
        "log in",
        "sign in",
        "--cookies",
        "account credentials",
        "members-only",
        "join this channel",
    ]) {
        ExtractError::LoginRequired
    } else if has(&[
        "not available in your country",
        "available in your country",
        "geo restrict",
        "geo-restrict",
        "blocked it in your country",
    ]) {
        ExtractError::GeoBlocked
    } else if has(&[
        "premieres in",
        "live event will begin",
        "this live event",
        "is_upcoming",
    ]) {
        ExtractError::NotStarted
    } else if has(&[
        "video unavailable",
        "has been removed",
        "no longer available",
        "does not exist",
        "http error 404",
        "404: not found",
    ]) {
        ExtractError::Unavailable
    } else if has(&[
        "unable to extract",
        "unable to download api page",
        "please report this issue",
        "yt-dlp -u",
        "update to the latest",
        "nsig extraction failed",
        "signature extraction failed",
        "requested format is not available",
    ]) {
        ExtractError::Outdated(line)
    } else if has(&[
        "timed out",
        "getaddrinfo failed",
        "name or service not known",
        "connection refused",
        "connection reset",
        "unable to connect",
        "ssl",
        "network is unreachable",
        "urlopen error",
    ]) {
        ExtractError::Network(line)
    } else if line.is_empty() {
        ExtractError::Other("yt-dlp stopped without saying why".into())
    } else {
        ExtractError::Other(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_common_errors() {
        let e = |s: &str| classify(&format!("WARNING: something\nERROR: {s}\n"));
        assert_eq!(e("Unsupported URL: https://example.com/"), ExtractError::Unsupported);
        assert_eq!(
            e("[vimeo] 76979871: The web client only works when logged-in. Use --cookies"),
            ExtractError::LoginRequired
        );
        assert_eq!(
            e("[youtube] x: Private video. Sign in if you've been granted access"),
            ExtractError::Private
        );
        assert_eq!(
            e("[youtube] x: Sign in to confirm your age."),
            ExtractError::AgeRestricted
        );
        assert_eq!(
            e("[youtube] x: Sign in to confirm you're not a bot."),
            ExtractError::RateLimited
        );
        assert_eq!(e("[youtube] x: Video unavailable"), ExtractError::Unavailable);
        assert_eq!(
            e("[youtube] x: The uploader has not made this video available in your country"),
            ExtractError::GeoBlocked
        );
        assert!(matches!(
            e("[foo] x: Unable to extract title; please report this issue"),
            ExtractError::Outdated(_)
        ));
        assert!(matches!(
            e("Unable to download webpage: <urlopen error timed out>"),
            ExtractError::Network(_)
        ));
        assert_eq!(e("[x] y: This video is DRM protected"), ExtractError::Drm);
        assert!(e("[youtube] x: Sign in to confirm your age.").wants_cookies());
    }
}
