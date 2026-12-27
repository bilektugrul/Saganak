use std::borrow::Cow;
use std::sync::LazyLock;

use percent_encoding::percent_decode_str;
use regex::Regex;

text_enum! {
    pub enum FileCategory {
        Video = "VIDEO",
        Music = "MUSIC",
        Document = "DOCUMENT",
        Archive = "ARCHIVE",
        App = "APP",
        Image = "IMAGE",
        Other = "OTHER",
    }
}

/// Longest name in UTF-8 bytes; leaves room under the 255-byte limit of most file systems.
pub const MAX_NAME_BYTES: usize = 200;

static INVALID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[\\/:*?"<>|\x00-\x1F]"#).expect("valid regex"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s{2,}").expect("valid regex"));

const MIME_TO_EXT: &[(&str, &str)] = &[
    ("application/pdf", "pdf"),
    ("application/zip", "zip"),
    ("application/x-zip-compressed", "zip"),
    ("application/x-rar-compressed", "rar"),
    ("application/vnd.rar", "rar"),
    ("application/x-7z-compressed", "7z"),
    ("application/gzip", "gz"),
    ("application/x-tar", "tar"),
    ("application/vnd.android.package-archive", "apk"),
    ("application/json", "json"),
    ("application/xml", "xml"),
    ("application/msword", "doc"),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "docx",
    ),
    ("application/vnd.ms-excel", "xls"),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    ),
    ("application/vnd.ms-powerpoint", "ppt"),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "pptx",
    ),
    ("application/epub+zip", "epub"),
    ("application/x-iso9660-image", "iso"),
    ("application/x-bittorrent", "torrent"),
    ("text/plain", "txt"),
    ("text/html", "html"),
    ("text/csv", "csv"),
    ("image/jpeg", "jpg"),
    ("image/png", "png"),
    ("image/gif", "gif"),
    ("image/webp", "webp"),
    ("image/avif", "avif"),
    ("image/svg+xml", "svg"),
    ("image/heic", "heic"),
    ("video/mp4", "mp4"),
    ("video/webm", "webm"),
    ("video/x-matroska", "mkv"),
    ("video/quicktime", "mov"),
    ("video/x-msvideo", "avi"),
    ("video/3gpp", "3gp"),
    ("audio/mpeg", "mp3"),
    ("audio/mp4", "m4a"),
    ("audio/aac", "aac"),
    ("audio/ogg", "ogg"),
    ("audio/opus", "opus"),
    ("audio/flac", "flac"),
    ("audio/wav", "wav"),
    ("audio/x-wav", "wav"),
];

const CATEGORY_EXTENSIONS: &[(FileCategory, &[&str])] = &[
    (
        FileCategory::Video,
        &[
            "mp4", "mkv", "webm", "avi", "mov", "wmv", "flv", "m4v", "3gp", "ts", "mpg", "mpeg", "m3u8",
        ],
    ),
    (
        FileCategory::Music,
        &[
            "mp3", "m4a", "aac", "ogg", "opus", "flac", "wav", "wma", "amr", "mid", "midi",
        ],
    ),
    (
        FileCategory::Document,
        &[
            "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "rtf", "odt", "ods", "odp", "epub", "mobi",
            "csv", "md", "json", "xml", "html", "htm",
        ],
    ),
    (
        FileCategory::Archive,
        &[
            "zip", "rar", "7z", "gz", "tar", "tgz", "bz2", "xz", "zst", "iso", "img", "dmg", "cab", "lz", "lzma",
        ],
    ),
    (
        FileCategory::App,
        &[
            "apk", "apks", "xapk", "apkm", "aab", "exe", "msi", "deb", "rpm", "appimage", "jar",
        ],
    ),
    (
        FileCategory::Image,
        &[
            "jpg", "jpeg", "png", "gif", "webp", "bmp", "svg", "heic", "heif", "avif", "tiff", "tif", "ico", "raw",
        ],
    ),
];

/// Lower-case extension without the dot; empty for none (also for ".hidden" and "name.").
pub fn extension_of(name: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => name[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn base_name_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

pub fn extension_for_mime(mime: &str) -> Option<&'static str> {
    let essence = mime.split(';').next().unwrap_or_default().trim().to_lowercase();
    MIME_TO_EXT.iter().find(|(m, _)| *m == essence).map(|(_, ext)| *ext)
}

pub fn category_of(name: &str, mime: Option<&str>) -> FileCategory {
    let ext = extension_of(name);
    if let Some((category, _)) = CATEGORY_EXTENSIONS
        .iter()
        .find(|(_, exts)| exts.contains(&ext.as_str()))
    {
        return *category;
    }
    let mime = mime.unwrap_or_default().to_lowercase();
    if mime.starts_with("video/") {
        FileCategory::Video
    } else if mime.starts_with("audio/") {
        FileCategory::Music
    } else if mime.starts_with("image/") {
        FileCategory::Image
    } else if mime.starts_with("text/") {
        FileCategory::Document
    } else if mime == "application/vnd.android.package-archive" {
        FileCategory::App
    } else {
        FileCategory::Other
    }
}

/// The category of the largest of several files, given as names and sizes.
pub fn category_of_largest<'a>(files: impl Iterator<Item = (&'a str, u64)>) -> Option<FileCategory> {
    files
        .max_by_key(|(_, size)| *size)
        .map(|(name, _)| category_of(name, None))
}

/// A name valid on FAT, exFAT, NTFS and ext4 alike, at most [`MAX_NAME_BYTES`] long with its extension kept.
pub fn sanitize(raw: &str, fallback: &str) -> String {
    let replaced = INVALID.replace_all(raw, "_");
    let trimmed = replaced.trim().trim_matches('.').trim();
    let mut name = SPACES.replace_all(trimmed, " ").into_owned();
    if name.is_empty() {
        fallback.clone_into(&mut name);
    }
    if name.len() > MAX_NAME_BYTES {
        let ext = extension_of(&name);
        let ext_part = if ext.is_empty() {
            String::new()
        } else {
            format!(".{ext}")
        };
        let mut base = base_name_of(&name).to_owned();
        while base.len() + ext_part.len() > MAX_NAME_BYTES && !base.is_empty() {
            base.pop();
        }
        name = base + &ext_part;
    }
    name
}

/// The file name in a `Content-Disposition` header (RFC 6266, RFC 5987). The header's raw bytes are read as UTF-8
/// when valid, else as ISO-8859-1.
pub fn from_content_disposition(raw: &[u8]) -> Option<String> {
    let header = match std::str::from_utf8(raw) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => Cow::Owned(raw.iter().map(|&b| char::from(b)).collect()),
    };
    let params = parse_params(&header);
    if let Some(name) = find_param(&params, "filename*").and_then(decode_extended) {
        return Some(name);
    }
    let name = find_param(&params, "filename").filter(|n| !n.trim().is_empty())?;
    if name.contains('%') {
        return Some(percent_decode(name).unwrap_or_else(|| name.to_owned()));
    }
    Some(name.to_owned())
}

fn find_param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// `charset'lang'value`.
fn decode_extended(value: &str) -> Option<String> {
    let mut parts = value.splitn(3, '\'');
    let charset = parts.next()?;
    let _lang = parts.next()?;
    let encoded = parts.next()?;
    let bytes: Vec<u8> = percent_decode_str(&encoded.replace('+', "%2B")).collect();
    let label = if charset.trim().is_empty() {
        "utf-8"
    } else {
        charset.trim()
    };
    let encoding = encoding_rs::Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::UTF_8);
    let (text, _, had_errors) = encoding.decode(&bytes);
    (!had_errors && !text.trim().is_empty()).then(|| text.into_owned())
}

fn percent_decode(text: &str) -> Option<String> {
    percent_decode_str(&text.replace('+', "%2B"))
        .decode_utf8()
        .ok()
        .map(Cow::into_owned)
}

/// The `key=value` parameters after the first `;`, keys lower-cased, first occurrence kept.
fn parse_params(header: &str) -> Vec<(String, String)> {
    let mut result: Vec<(String, String)> = Vec::new();
    let Some(first) = header.find(';') else { return result };
    let chars: Vec<char> = header[first + 1..].chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && (chars[i] == ' ' || chars[i] == ';') {
            i += 1;
        }
        let key_start = i;
        while i < chars.len() && chars[i] != '=' && chars[i] != ';' {
            i += 1;
        }
        let key: String = chars[key_start..i].iter().collect::<String>().trim().to_lowercase();
        if i >= chars.len() || chars[i] == ';' {
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i] == ' ' {
            i += 1;
        }
        let value = if i < chars.len() && chars[i] == '"' {
            i += 1;
            let mut value = String::new();
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                }
                value.push(chars[i]);
                i += 1;
            }
            i += 1;
            value
        } else {
            let start = i;
            while i < chars.len() && chars[i] != ';' {
                i += 1;
            }
            chars[start..i].iter().collect::<String>().trim().to_owned()
        };
        if !key.is_empty() && !result.iter().any(|(k, _)| *k == key) {
            result.push((key, value));
        }
    }
    result
}

/// The last path segment of a URL, percent-decoded.
pub fn from_url(url: &str) -> Option<String> {
    let path = if let Ok(parsed) = url::Url::parse(url) {
        parsed.path().to_owned()
    } else {
        let without_query = url.split(['?', '#']).next().unwrap_or_default();
        let after_scheme = without_query.split_once("://").map_or(without_query, |(_, rest)| rest);
        after_scheme
            .split_once('/')
            .map_or_else(String::new, |(_, path)| path.to_owned())
    };
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    if last.trim().is_empty() {
        return None;
    }
    Some(percent_decode(last).unwrap_or_else(|| last.to_owned()))
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()?
        .host_str()
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
}

/// The best name from the header, the URL and the MIME type.
pub fn resolve(content_disposition: Option<&[u8]>, url: &str, mime: Option<&str>) -> String {
    let candidate = content_disposition
        .and_then(from_content_disposition)
        .or_else(|| from_url(url));
    let host = host_of(url).unwrap_or_else(|| "download".to_owned());
    let mut name = sanitize(candidate.as_deref().unwrap_or(&host), &host);
    if let Some(mime_ext) = mime.and_then(extension_for_mime) {
        let ext = extension_of(&name);
        if ext.is_empty() || ext.chars().count() > 6 || !ext.chars().all(char::is_alphanumeric) {
            name = format!("{name}.{mime_ext}");
        }
    }
    name
}

/// `name.ext`, else `name (1).ext`, `name (2).ext`, …
pub fn unique_name(desired: &str, exists: impl Fn(&str) -> bool) -> String {
    if !exists(desired) {
        return desired.to_owned();
    }
    let ext = extension_of(desired);
    let base = base_name_of(desired);
    let suffix = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    (1..=u64::MAX)
        .map(|n| format!("{base} ({n}){suffix}"))
        .find(|candidate| !exists(candidate))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_and_categories() {
        assert_eq!(extension_of("Film.MKV"), "mkv");
        assert_eq!(extension_of(".hidden"), "");
        assert_eq!(extension_of("name."), "");
        assert_eq!(base_name_of("a.tar.gz"), "a.tar");
        assert_eq!(category_of("x.apk", None), FileCategory::App);
        assert_eq!(category_of("noext", Some("audio/flac")), FileCategory::Music);
        assert_eq!(extension_for_mime("text/html; charset=utf-8"), Some("html"));
    }

    #[test]
    fn sanitize_replaces_trims_and_shortens_keeping_the_extension() {
        assert_eq!(sanitize("  a:b*c?.mp4 ", "x"), "a_b_c_.mp4");
        assert_eq!(sanitize("...", "fallback"), "fallback");
        assert_eq!(sanitize("a    b.txt", "x"), "a b.txt");
        let long = format!("{}.mkv", "ğ".repeat(150));
        let short = sanitize(&long, "x");
        assert!(short.len() <= MAX_NAME_BYTES);
        assert_eq!(extension_of(&short), "mkv");
    }

    #[test]
    fn content_disposition_forms() {
        let ext = b"attachment; filename=\"fallback.zip\"; filename*=UTF-8''%C3%87ay%20Bah%C3%A7esi.zip";
        assert_eq!(from_content_disposition(ext).as_deref(), Some("Çay Bahçesi.zip"));
        assert_eq!(
            from_content_disposition(b"inline; filename=\"a \\\"b\\\".pdf\"").as_deref(),
            Some("a \"b\".pdf")
        );
        assert_eq!(
            from_content_disposition(b"attachment; filename=plain.txt").as_deref(),
            Some("plain.txt")
        );
        assert_eq!(
            from_content_disposition("attachment; filename=\"Şarkı.mp3\"".as_bytes()).as_deref(),
            Some("Şarkı.mp3")
        );
        assert_eq!(
            from_content_disposition(&[b'x', b';', b'f', b'i', b'l', b'e', b'n', b'a', b'm', b'e', b'=', 0xE9])
                .as_deref(),
            Some("é")
        );
        assert_eq!(from_content_disposition(b"attachment"), None);
        assert_eq!(
            from_content_disposition(b"attachment; filename*=ISO-8859-1''caf%E9.txt").as_deref(),
            Some("café.txt")
        );
    }

    #[test]
    fn names_from_urls_and_resolution() {
        assert_eq!(
            from_url("https://x.com/dir/My%20File.zip?x=1").as_deref(),
            Some("My File.zip")
        );
        assert_eq!(from_url("https://x.com/"), None);
        assert_eq!(resolve(None, "https://x.com/watch", Some("video/mp4")), "watch.mp4");
        assert_eq!(resolve(None, "https://x.com/", None), "x.com");
        assert_eq!(
            resolve(
                Some(b"attachment; filename=r.pdf"),
                "https://x.com/a",
                Some("application/pdf")
            ),
            "r.pdf"
        );
    }

    #[test]
    fn the_largest_file_gives_the_category() {
        let files = [("show/info.nfo", 10), ("show/e1.mkv", 900), ("show/e1.srt", 20)];
        assert_eq!(category_of_largest(files.into_iter()), Some(FileCategory::Video));
        assert_eq!(category_of_largest(std::iter::empty()), None);
    }

    #[test]
    fn unique_names_count_up() {
        let taken = ["a.txt", "a (1).txt"];
        assert_eq!(unique_name("a.txt", |n| taken.contains(&n)), "a (2).txt");
        assert_eq!(unique_name("b", |_| false), "b");
    }
}
