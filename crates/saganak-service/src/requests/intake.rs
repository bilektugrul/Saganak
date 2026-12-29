//! Turns what a sender sent into requests: leaves out what may not be fetched, splits off what needs an answer of its
//! own and sums each one up for the list.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use saganak_domain::files::{self, FileCategory};
use saganak_domain::requests::{RequestKind, local_host};
use saganak_ipc::{AddMessage, Item, web_link};
use sha2::{Digest, Sha256};

use super::RequestPayload;

const MAX_ITEMS: usize = 1000;
const MAX_TORRENT_BYTES: usize = 10 * 1024 * 1024;
const MAX_TITLE: usize = 200;
const MAX_HOSTS: usize = 3;

#[derive(Clone, Copy)]
pub(super) struct Rules {
    /// Torrents are built in and turned on.
    pub torrents: bool,
    /// Links to torrent files are downloaded as files.
    pub as_files: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Summary {
    pub kind: RequestKind,
    pub title: String,
    pub hosts: String,
    pub items: u32,
    pub cookies: bool,
    pub choose: bool,
}

fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}

fn nonblank(text: Option<&String>) -> Option<&str> {
    text.map(|t| t.trim()).filter(|t| !t.is_empty())
}

fn is_magnet(url: &str) -> bool {
    url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("magnet:?"))
}

fn is_torrent(item: &Item, rules: Rules) -> bool {
    let lower = item.url.to_ascii_lowercase();
    let path = lower.split(['?', '#']).next().unwrap_or_default();
    item.torrent.is_some()
        || is_magnet(&item.url)
        || (rules.torrents && !rules.as_files && lower.starts_with("http") && path.ends_with(".torrent"))
}

fn names_a_file(name: &str) -> bool {
    !matches!(files::extension_of(name).as_str(), "html" | "htm")
        && files::category_of(name, None) != FileCategory::Other
}

/// A page to read with yt-dlp whose quality isn't chosen; a video site's own files are plain links.
fn is_video_page(item: &Item) -> bool {
    item.page.is_none()
        && saganak_ytdlp::is_video_site(&item.url)
        && !files::from_url(&item.url).is_some_and(|n| names_a_file(&n))
        && !nonblank(item.file_name.as_ref()).is_some_and(names_a_file)
}

fn clean_item(mut item: Item, rules: Rules) -> Option<Item> {
    let link = item.link().to_owned();
    if link != item.url.trim() {
        item.file_name = None;
        item.stream = None;
    }
    item.url = link;
    if !web_link(&item.url) || (!rules.torrents && (is_magnet(&item.url) || item.torrent.is_some())) {
        return None;
    }
    if let Some(file) = &item.torrent
        && !STANDARD.decode(file).is_ok_and(|b| b.len() <= MAX_TORRENT_BYTES)
    {
        return None;
    }
    item.mirrors.retain(|m| web_link(m) && !is_magnet(m));
    if let Some(stream) = &mut item.stream {
        stream.video = stream.video.take().filter(|v| web_link(v));
        stream.subtitles.retain(|s| web_link(&s.url));
    }
    item.thumbnail = item.thumbnail.filter(|t| web_link(t));
    if let Some(output) = &mut item.output {
        output.cover_url = output.cover_url.take().filter(|c| web_link(c));
    }
    Some(item)
}

/// The requests a sent message becomes: one per torrent and per video page, and one for the other links; none when
/// nothing in it may be fetched.
pub(super) fn parts(mut payload: RequestPayload, rules: Rules) -> Vec<RequestPayload> {
    if payload.offer.is_some() {
        return vec![payload];
    }
    let mut items: Vec<Item> = Vec::new();
    for item in std::mem::take(&mut payload.add.items) {
        let swapped = item.link() != item.url.trim();
        if let Some(item) = clean_item(item, rules)
            && !(swapped && items.iter().any(|i| i.url == item.url))
        {
            items.push(item);
        }
    }
    if let Some(page) = &payload.page {
        if !web_link(page) || is_magnet(page) {
            return Vec::new();
        }
        payload.add.items = items;
        return vec![payload];
    }
    let (alone, rest): (Vec<Item>, Vec<Item>) = items
        .into_iter()
        .partition(|i| is_torrent(i, rules) || is_video_page(i));
    let mut groups: Vec<Vec<Item>> = alone.into_iter().map(|i| vec![i]).collect();
    let several = groups.len() + usize::from(!rest.is_empty()) > 1;
    let apart = groups.len();
    groups.extend(rest.chunks(MAX_ITEMS).map(<[Item]>::to_vec));
    groups
        .into_iter()
        .enumerate()
        .map(|(n, items)| {
            let mut add = AddMessage {
                items,
                ..payload.add.clone()
            };
            if several && n < apart {
                add.title = None;
            }
            RequestPayload {
                add,
                page: None,
                clip: false,
                offer: None,
            }
        })
        .collect()
}

/// `text` on one line without characters that hide or reorder it.
pub(crate) fn clean_text(text: &str, max: usize) -> String {
    let shown: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(
            |c| !matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'),
        )
        .collect();
    shown.trim().chars().take(max).collect()
}

fn magnet_name(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let value = |key: &str| url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    value("dn")
        .filter(|n| !n.trim().is_empty())
        .or_else(|| value("xt").and_then(|x| x.rsplit(':').next().map(str::to_owned)))
}

fn name_of(item: &Item) -> Option<String> {
    nonblank(item.file_name.as_ref()).map(str::to_owned).or_else(|| {
        if is_magnet(&item.url) {
            magnet_name(&item.url)
        } else if is_video_page(item) {
            None
        } else {
            files::from_url(&item.url)
        }
    })
}

/// What a link among others is called.
pub(super) fn shown_name(item: &Item) -> String {
    name_of(item)
        .map(|n| clean_text(&n, MAX_TITLE))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| clean_text(&item.url, MAX_TITLE))
}

fn title(payload: &RequestPayload) -> String {
    let add = &payload.add;
    let message = nonblank(add.title.as_ref()).map(str::to_owned);
    let first = add.items.first();
    let name = first.and_then(name_of);
    let found = if payload.page.is_some() || add.items.len() > 1 {
        message.or(name)
    } else {
        name.or(message)
    };
    let address = payload.page.as_deref().or(first.map(|i| i.url.as_str()));
    let found = found
        .map(|t| clean_text(&t, MAX_TITLE))
        .filter(|t| !t.is_empty())
        .or_else(|| address.and_then(host));
    found.unwrap_or_else(|| "download".to_owned())
}

/// Every address accepting the item may connect to.
fn addresses(item: &Item) -> impl Iterator<Item = &str> {
    let stream = item.stream.iter();
    std::iter::once(item.url.as_str())
        .chain(item.mirrors.iter().map(String::as_str))
        .chain(stream.clone().filter_map(|s| s.video.as_deref()))
        .chain(stream.flat_map(|s| s.subtitles.iter().map(|t| t.url.as_str())))
        .chain(item.output.iter().filter_map(|o| o.cover_url.as_deref()))
}

/// Local addresses first, as those are the ones to notice.
fn hosts(payload: &RequestPayload) -> String {
    let links = payload
        .page
        .as_deref()
        .into_iter()
        .chain(payload.add.items.iter().map(|i| i.url.as_str()));
    let local = links
        .clone()
        .chain(payload.add.items.iter().flat_map(addresses))
        .filter_map(host)
        .filter(|h| local_host(h));
    let mut out: Vec<String> = Vec::new();
    for h in local.chain(links.filter_map(host)) {
        if !out.contains(&h) {
            out.push(h);
        }
        if out.len() == MAX_HOSTS {
            break;
        }
    }
    out.join(", ")
}

pub(super) fn has_cookies(add: &AddMessage) -> bool {
    add.items
        .iter()
        .any(|i| nonblank(i.cookies.as_ref()).is_some() || nonblank(i.basic_auth.as_ref()).is_some())
}

pub(super) fn summary(payload: &RequestPayload, rules: Rules) -> Summary {
    if let Some(offer) = &payload.offer {
        return Summary {
            kind: RequestKind::Files,
            title: offer.files.first().map(|f| f.name.clone()).unwrap_or_default(),
            hosts: String::new(),
            items: u32::try_from(offer.files.len()).unwrap_or(u32::MAX),
            cookies: false,
            choose: false,
        };
    }
    let items = &payload.add.items;
    let unchosen = payload.page.is_some() || items.iter().any(is_video_page);
    let kind = if items.iter().any(|i| is_torrent(i, rules)) && payload.page.is_none() {
        RequestKind::Torrent
    } else if unchosen || items.iter().any(|i| i.page.is_some()) {
        RequestKind::Page
    } else if items.iter().any(|i| i.stream.is_some()) {
        RequestKind::Stream
    } else {
        RequestKind::Links
    };
    Summary {
        kind,
        title: title(payload),
        hosts: hosts(payload),
        items: u32::try_from(items.len().max(1)).unwrap_or(u32::MAX),
        cookies: has_cookies(&payload.add),
        choose: kind == RequestKind::Torrent || unchosen,
    }
}

/// Forgets the sign-in details.
pub(super) fn strip(payload: &mut RequestPayload) {
    for item in &mut payload.add.items {
        item.cookies = None;
        item.basic_auth = None;
        item.headers.clear();
    }
}

/// What makes two sends the same: the links and everything chosen for them, but not how they are requested.
pub(super) fn link_key(payload: &RequestPayload) -> String {
    let mut same = payload.clone();
    strip(&mut same);
    for item in &mut same.add.items {
        item.user_agent = None;
        item.referer = None;
        item.thumbnail = None;
        item.duration_ms = None;
    }
    same.add = AddMessage {
        items: same.add.items,
        ..AddMessage::default()
    };
    STANDARD.encode(Sha256::digest(serde_json::to_vec(&same).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use saganak_domain::request::PageSource;
    use saganak_ipc::message::{ItemStream, ItemSubtitle};

    use super::*;

    const RULES: Rules = Rules {
        torrents: true,
        as_files: false,
    };

    fn sent(urls: &[&str]) -> RequestPayload {
        RequestPayload {
            add: AddMessage::of_urls(urls.iter().map(|u| (*u).to_owned())),
            ..RequestPayload::default()
        }
    }

    fn one(url: &str, change: impl FnOnce(&mut Item)) -> RequestPayload {
        let mut p = sent(&[url]);
        change(&mut p.add.items[0]);
        p
    }

    fn sum(payload: RequestPayload) -> Summary {
        let parts = parts(payload, RULES);
        assert_eq!(parts.len(), 1);
        summary(&parts[0], RULES)
    }

    #[test]
    fn only_web_addresses_are_kept() {
        let mut p = one("https://example.com/v.m3u8", |i| {
            i.mirrors = vec!["file:///C:/a".into(), "https://mirror.example/v".into()];
            i.thumbnail = Some(r"\\host\share\a.png".into());
            i.stream = Some(ItemStream {
                video: Some("file:///C:/b".into()),
                subtitles: vec![ItemSubtitle {
                    url: "C:/c.srt".into(),
                    ..ItemSubtitle::default()
                }],
                ..ItemStream::default()
            });
        });
        p.add.items.push(Item {
            url: r"\\host\x.torrent".into(),
            ..Item::default()
        });
        let parts = parts(p, RULES);
        let items = &parts[0].add.items;
        assert_eq!((parts.len(), items.len()), (1, 1));
        assert_eq!(items[0].mirrors, ["https://mirror.example/v"]);
        assert_eq!(items[0].thumbnail, None);
        let stream = items[0].stream.as_ref().unwrap();
        assert_eq!((stream.video.as_deref(), stream.subtitles.len()), (None, 0));
        assert_eq!(super::parts(sent(&["file:///C:/a.torrent"]), RULES).len(), 0);
    }

    #[test]
    fn torrents_and_video_pages_are_answered_apart() {
        let p = sent(&[
            "magnet:?xt=urn:btih:aaaa&dn=First",
            "https://example.com/a.zip",
            "https://example.com/x.torrent",
            "https://www.youtube.com/watch?v=1",
            "https://example.com/b.zip",
        ]);
        let all = parts(p.clone(), RULES);
        let sizes: Vec<usize> = all.iter().map(|p| p.add.items.len()).collect();
        assert_eq!(sizes, [1, 1, 1, 2]);
        let first = summary(&all[0], RULES);
        assert_eq!((first.kind, first.choose), (RequestKind::Torrent, true));
        assert_eq!((first.title.as_str(), first.hosts.as_str()), ("First", ""));

        let as_files = Rules {
            as_files: true,
            ..RULES
        };
        assert_eq!(parts(p.clone(), as_files).last().unwrap().add.items.len(), 3);
        let off = Rules {
            torrents: false,
            as_files: false,
        };
        assert_eq!(parts(p, off).len(), 2);
        assert_eq!(parts(sent(&["magnet:?xt=urn:btih:aaaa"]), off).len(), 0);
    }

    #[test]
    fn a_long_list_is_several_requests() {
        let urls: Vec<String> = (0..1500).map(|n| format!("https://example.com/{n}.jpg")).collect();
        let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
        let sizes: Vec<usize> = parts(sent(&urls), RULES).iter().map(|p| p.add.items.len()).collect();
        assert_eq!(sizes, [1000, 500]);
    }

    #[test]
    fn a_video_sites_files_need_no_choice() {
        let file = sum(sent(&["https://archive.org/download/x/x.zip"]));
        assert_eq!((file.kind, file.choose), (RequestKind::Links, false));
        assert_eq!(file.title, "x.zip");
        let named = sum(one("https://www.dropbox.com/s/1", |i| {
            i.file_name = Some("a.pdf".into());
        }));
        assert!(!named.choose);
        let page = sum(sent(&["https://www.youtube.com/watch?v=1"]));
        assert_eq!((page.kind, page.choose), (RequestKind::Page, true));
        assert_eq!(page.title, "www.youtube.com");
        let chosen = sum(one("https://www.youtube.com/watch?v=1", |i| {
            i.page = Some(PageSource::default());
        }));
        assert_eq!((chosen.kind, chosen.choose), (RequestKind::Page, false));
    }

    #[test]
    fn a_media_link_becomes_its_page_once() {
        let mut p = sent(&[
            "https://r1.googlevideo.com/a?itag=1",
            "https://r1.googlevideo.com/a?itag=2",
        ]);
        for item in &mut p.add.items {
            item.referer = Some("https://www.youtube.com/watch?v=1".into());
            item.file_name = Some("Video.mp4".into());
        }
        let s = sum(p);
        assert_eq!((s.kind, s.choose, s.items), (RequestKind::Page, true, 1));
    }

    #[test]
    fn a_page_request_stays_whole() {
        let mut p = sent(&["https://cdn.example.com/v.m3u8", "magnet:?xt=urn:btih:aaaa"]);
        p.page = Some("https://example.com/watch".into());
        p.add.title = Some("Film".into());
        let s = sum(p.clone());
        assert_eq!((s.kind, s.choose, s.title.as_str()), (RequestKind::Page, true, "Film"));
        p.page = Some("file:///C:/a.html".into());
        assert_eq!(parts(p, RULES).len(), 0);
    }

    #[test]
    fn the_key_follows_the_choice_and_not_the_sign_in() {
        let quality = |bandwidth, cookies: &str| {
            link_key(&one("https://example.com/v.m3u8", |i| {
                i.cookies = Some(cookies.into());
                i.stream = Some(ItemStream {
                    bandwidth,
                    ..ItemStream::default()
                });
            }))
        };
        assert_eq!(quality(1, "a=1"), quality(1, "a=2"));
        assert_ne!(quality(1, "a=1"), quality(2, "a=1"));
    }

    #[test]
    fn names_are_shown_plainly_and_local_addresses_first() {
        let s = sum(one("https://example.com/a?token=secret", |i| {
            i.file_name = Some(format!("\u{202E}gpj\n{}", "x".repeat(500)));
            i.mirrors = vec!["http://192.168.1.1/a".into()];
            i.cookies = Some("a=1".into());
        }));
        assert!(s.title.starts_with("gpj x") && s.title.chars().count() == MAX_TITLE);
        assert_eq!(s.hosts, "192.168.1.1, example.com");
        assert!(s.cookies);
        assert!(
            !sum(sent(&["https://example.com/?token=secret"]))
                .title
                .contains("secret")
        );
    }
}
