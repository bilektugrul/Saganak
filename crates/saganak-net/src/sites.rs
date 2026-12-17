//! Site handlers: share and preview links of well-known file hosts turned into the address of the file itself.

use url::Url;

/// The site whose handler rewrote a link, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    GoogleDrive,
    Dropbox,
    GitHub,
    GitLab,
    Pixeldrain,
    OneDrive,
}

impl Site {
    pub const fn name(self) -> &'static str {
        match self {
            Self::GoogleDrive => "Google Drive",
            Self::Dropbox => "Dropbox",
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Pixeldrain => "Pixeldrain",
            Self::OneDrive => "OneDrive",
        }
    }
}

/// The file's own address when `link` is a share or preview page of a known host; `None` otherwise.
pub fn direct_link(link: &str) -> Option<(String, Site)> {
    let url = Url::parse(link.trim()).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let segments: Vec<&str> = url.path_segments().map_or_default(Iterator::collect);
    let query = |key: &str| url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    match host {
        "drive.google.com" | "docs.google.com" => {
            let id = match segments.as_slice() {
                ["file", "d", id, ..] => Some((*id).to_owned()),
                ["open" | "uc", ..] => query("id"),
                _ => None,
            }?;
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return None;
            }
            Some((
                format!("https://drive.usercontent.google.com/download?id={id}&export=download&confirm=t"),
                Site::GoogleDrive,
            ))
        }
        "dropbox.com" => {
            if !matches!(segments.first(), Some(&("s" | "scl"))) || query("dl").as_deref() == Some("1") {
                return None;
            }
            let mut out = url.clone();
            let pairs: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(k, _)| k != "dl" && k != "raw")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            out.query_pairs_mut().clear().extend_pairs(pairs).append_pair("dl", "1");
            Some((out.to_string(), Site::Dropbox))
        }
        "github.com" => match segments.as_slice() {
            [user, repo, "blob" | "raw", rest @ ..] if !rest.is_empty() => Some((
                format!("https://raw.githubusercontent.com/{user}/{repo}/{}", rest.join("/")),
                Site::GitHub,
            )),
            _ => None,
        },
        "gitlab.com" => {
            let at = segments.windows(2).position(|w| w == ["-", "blob"])?;
            let mut parts = segments.clone();
            parts[at + 1] = "raw";
            Some((format!("https://gitlab.com/{}", parts.join("/")), Site::GitLab))
        }
        "pixeldrain.com" => match segments.as_slice() {
            ["u", id] if !id.is_empty() => Some((
                format!("https://pixeldrain.com/api/file/{id}?download"),
                Site::Pixeldrain,
            )),
            _ => None,
        },
        "onedrive.live.com" if query("download").is_none() && segments.first() == Some(&"download") => {
            let mut out = url.clone();
            out.query_pairs_mut().append_pair("download", "1");
            Some((out.to_string(), Site::OneDrive))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(link: &str) -> Option<String> {
        direct_link(link).map(|(u, _)| u)
    }

    #[test]
    fn rewrites_share_links() {
        assert_eq!(
            direct("https://drive.google.com/file/d/1AbC-d_9/view?usp=sharing").as_deref(),
            Some("https://drive.usercontent.google.com/download?id=1AbC-d_9&export=download&confirm=t")
        );
        assert_eq!(
            direct("https://drive.google.com/open?id=XyZ").as_deref(),
            Some("https://drive.usercontent.google.com/download?id=XyZ&export=download&confirm=t")
        );
        assert_eq!(
            direct("https://www.dropbox.com/scl/fi/abc/file.zip?rlkey=k&dl=0").as_deref(),
            Some("https://www.dropbox.com/scl/fi/abc/file.zip?rlkey=k&dl=1")
        );
        assert_eq!(
            direct("https://github.com/u/r/blob/main/dir/a.bin").as_deref(),
            Some("https://raw.githubusercontent.com/u/r/main/dir/a.bin")
        );
        assert_eq!(
            direct("https://gitlab.com/g/p/-/blob/main/a.txt").as_deref(),
            Some("https://gitlab.com/g/p/-/raw/main/a.txt")
        );
        assert_eq!(
            direct("https://pixeldrain.com/u/aBc123").as_deref(),
            Some("https://pixeldrain.com/api/file/aBc123?download")
        );
    }

    #[test]
    fn leaves_other_links_alone() {
        assert_eq!(direct("https://example.com/file.zip"), None);
        assert_eq!(direct("https://www.dropbox.com/scl/fi/abc/file.zip?dl=1"), None);
        assert_eq!(direct("https://github.com/u/r/releases/download/v1/a.zip"), None);
        assert_eq!(direct("https://drive.google.com/drive/folders/abc"), None);
        assert_eq!(direct("https://drive.usercontent.google.com/download?id=a"), None);
    }
}
