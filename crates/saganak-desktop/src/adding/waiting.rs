//! Requests waiting for the add form. Several torrents offered at once are shown one by one, or the rest is taken
//! with the same settings.

use slint::ComponentHandle;

use super::{AddView, Request};
use crate::{AddState, AddWindow};

/// What pasted text offers: torrents with its links, or its links alone.
pub fn pasted(text: &str) -> String {
    #[cfg(feature = "torrent")]
    if has_torrent(text) {
        return text.to_owned();
    }
    crate::add::links(text).join("\n")
}

/// Whether a request brings something to a form that is already open: not when the form is only asked for again, or
/// for a link that it shows or that waits.
pub(super) fn is_new(request: &Request, known: &[String]) -> bool {
    if request.incoming.is_some() || request.choice.is_some() {
        return true;
    }
    let text = request.text.trim();
    !text.is_empty() && known.iter().all(|k| k.trim() != text)
}

impl AddView {
    /// "2 / 4" and how many of the waiting requests are torrents.
    pub(super) fn show_waiting(&self, w: &AddWindow) {
        let waiting = self.waiting.borrow();
        let a = w.global::<AddState>();
        a.set_waiting(i32::try_from(waiting.len()).unwrap_or(i32::MAX));
        let place = self.taken.get() + 1;
        a.set_queue_place(if waiting.is_empty() && place == 1 {
            slint::SharedString::new()
        } else {
            format!("{place} / {}", place + waiting.len()).into()
        });
        #[cfg(feature = "torrent")]
        {
            let torrents = waiting.iter().filter(|(r, _)| is_torrent(r)).count();
            a.set_waiting_torrents(i32::try_from(torrents).unwrap_or(i32::MAX));
        }
    }

    /// The next waiting request, once the form closed.
    pub(super) fn next_waiting(&self) -> Option<(Request, char)> {
        let next = self.waiting.borrow_mut().pop_front();
        self.taken.set(if next.is_some() { self.taken.get() + 1 } else { 0 });
        next
    }

    /// Puts requests before the ones already waiting.
    pub(super) fn wait_first(&self, requests: Vec<Request>, decimal: char) {
        let mut waiting = self.waiting.borrow_mut();
        for request in requests.into_iter().rev() {
            waiting.push_front((request, decimal));
        }
    }

    #[cfg(not(feature = "torrent"))]
    #[allow(clippy::unused_self)]
    pub(super) fn split_request(&self, request: Request) -> Vec<Request> {
        vec![request]
    }
}

#[cfg(feature = "torrent")]
fn is_torrent(r: &Request) -> bool {
    super::torrent::source_of(&r.text).is_some()
}

#[cfg(feature = "torrent")]
pub use torrents::{Same, has_torrent};

#[cfg(feature = "torrent")]
mod torrents {
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Arc;

    use saganak_domain::download::StorageTarget;
    use saganak_domain::request::RequestOptions;
    use saganak_domain::settings::Settings;
    use saganak_domain::torrent::{ContentLayout, StopCondition, TorrentOrigin};
    use saganak_service::DownloadService;
    use saganak_service::torrent::{AddTorrent, TorrentAddError, TorrentSource};
    use slint::ComponentHandle;

    use super::super::torrent::{Detected, source_of};
    use super::super::{AddView, Request};
    use super::is_torrent;
    use crate::app::later;
    use crate::{AddState, AddWindow};

    /// The torrents among the text's lines, each once, and the other links in it; `None` without a torrent.
    fn split(text: &str) -> Option<(Vec<String>, Vec<String>)> {
        let mut torrents: Vec<String> = Vec::new();
        let mut rest = String::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if source_of(line).is_none() {
                rest.push_str(line);
                rest.push('\n');
            } else if !torrents.iter().any(|t| t == line) {
                torrents.push(line.to_owned());
            }
        }
        (!torrents.is_empty()).then(|| (torrents, crate::add::links(&rest)))
    }

    pub fn has_torrent(text: &str) -> bool {
        text.lines().any(|l| source_of(l).is_some())
    }

    /// The first torrent alone, then the others and the remaining links together.
    fn parts(text: &str) -> Option<Vec<String>> {
        let (mut parts, links) = split(text)?;
        if !links.is_empty() {
            parts.push(links.join("\n"));
        }
        Some(parts)
    }

    /// What waiting torrents take over from the one added before them.
    #[derive(Clone)]
    pub struct Same {
        layout: ContentLayout,
        storage: StorageTarget,
        queue: Option<String>,
        start: bool,
        incomplete_dir: Option<String>,
        scheduled_at: Option<i64>,
        stop_after: StopCondition,
    }

    impl Same {
        pub fn of(add: &AddTorrent) -> Self {
            Self {
                layout: add.layout,
                storage: add.storage.clone(),
                incomplete_dir: add.incomplete_dir.clone(),
                queue: add.queue.clone(),
                start: add.start,
                scheduled_at: add.scheduled_at,
                stop_after: add.stop_after,
            }
        }

        fn add(self, bytes: Vec<u8>, origin: TorrentOrigin) -> AddTorrent {
            AddTorrent {
                source: TorrentSource::File(bytes),
                priorities: Vec::new(),
                renamed: BTreeMap::new(),
                root_name: None,
                layout: self.layout,
                storage: self.storage,
                incomplete_dir: self.incomplete_dir,
                queue: self.queue,
                start: self.start,
                top_of_queue: false,
                use_existing: false,
                create_folder: true,
                scheduled_at: self.scheduled_at,
                origin,
                stop_after: self.stop_after,
            }
        }
    }

    async fn read(
        service: &DownloadService,
        detected: Detected,
        options: &RequestOptions,
    ) -> Result<(Arc<Vec<u8>>, TorrentOrigin), TorrentAddError> {
        let magnet = match detected {
            Detected::Path(path) => {
                let bytes = std::fs::read(path).map_err(|e| TorrentAddError::Fetch(e.to_string()))?;
                return Ok((Arc::new(bytes), TorrentOrigin::File));
            }
            Detected::Url(url) => {
                let bytes = service.fetch_torrent(&url, options).await?;
                return Ok((Arc::new(bytes), TorrentOrigin::Url));
            }
            Detected::Magnet(magnet) => magnet,
            Detected::Hash(hash) => format!("magnet:?xt=urn:btih:{hash}"),
        };
        let bytes = service
            .torrent_lookup(&magnet)?
            .result
            .await
            .map_err(|_| TorrentAddError::Lookup("cancelled".into()))??;
        Ok((bytes, TorrentOrigin::Magnet))
    }

    impl AddView {
        /// One request per torrent, and one for the other links.
        pub(in crate::adding) fn split_request(&self, mut request: Request) -> Vec<Request> {
            let parts = self.settings().torrent_enabled.then(|| parts(&request.text)).flatten();
            let Some(parts) = parts.filter(|p| p.len() > 1) else {
                return vec![request];
            };
            let mut parts = parts.into_iter();
            request.text = parts.next().unwrap_or_default();
            let (source, options) = (request.source.clone(), request.options.clone());
            let others = parts.map(|text| Request {
                text,
                source: source.clone(),
                options: options.clone(),
                ..Request::default()
            });
            std::iter::once(request).chain(others).collect()
        }

        /// The form's text; of several torrents pasted into it only the first stays, the rest waits.
        pub(in crate::adding) fn first_torrent(&self, w: &AddWindow, settings: &Settings, decimal: char) -> String {
            let a = w.global::<AddState>();
            let text = a.get_text().to_string();
            if !settings.torrent_enabled || !text.trim().contains('\n') || !has_torrent(&text) {
                return text;
            }
            let mut requests = self
                .split_request(Request {
                    text,
                    ..Request::default()
                })
                .into_iter();
            let first = requests.next().map_or_else(String::new, |r| r.text);
            self.wait_first(requests.collect(), decimal);
            a.set_text(first.as_str().into());
            self.show_waiting(w);
            first
        }

        /// Adds the waiting torrents. One that can't be added comes back in the form, which says why.
        pub(in crate::adding) fn add_waiting(&self, same: &Same) {
            let waiting = self.waiting.take();
            let (torrents, others): (VecDeque<(Request, char)>, _) =
                waiting.into_iter().partition(|(r, _)| is_torrent(r));
            self.waiting.replace(others);
            for (request, decimal) in torrents {
                let Some(detected) = source_of(&request.text) else {
                    continue;
                };
                let service = self.service.clone();
                let same = same.clone();
                self.rt.spawn(async move {
                    let added = match read(&service, detected, &request.options).await {
                        Ok((bytes, origin)) => service.add_torrent(same.add(bytes.to_vec(), origin)).await.map(|_| ()),
                        Err(e) => Err(e),
                    };
                    if added.is_err() {
                        later(move |p| p.adding().open(request, decimal));
                    } else if let Some(id) = request.incoming {
                        service.finish_request(id);
                    }
                });
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const HASH: &str = "c12fe1c06bba254a9dc9f519b335aa7c1367a88a";

        #[test]
        fn torrents_come_one_by_one_and_links_together() {
            let magnet = format!("magnet:?xt=urn:btih:{HASH}");
            let text = format!(
                "https://x.org/a.zip\n{magnet}\r\n\nC:\\dl\\b.torrent\n{magnet}\nhttps://x.org/c.zip\nplain words"
            );
            assert_eq!(
                parts(&text),
                Some(vec![
                    magnet.clone(),
                    r"C:\dl\b.torrent".to_owned(),
                    "https://x.org/a.zip\nhttps://x.org/c.zip".to_owned(),
                ])
            );
            assert_eq!(parts(&magnet), Some(vec![magnet.clone()]));
            assert_eq!(parts("https://x.org/a.zip\nhttps://x.org/c.zip"), None);
            assert!(has_torrent(&text));
            assert!(!has_torrent("https://x.org/a.zip"));
        }
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::requests::RequestId;

    use super::*;

    #[test]
    fn asking_for_the_open_form_again_adds_nothing_to_it() {
        let known = ["https://x.org/a.zip".to_owned(), "https://x.org/b.zip".to_owned()];
        let of = |text: &str| Request {
            text: text.to_owned(),
            ..Request::default()
        };
        for text in ["", " \n", "https://x.org/a.zip", "https://x.org/b.zip\n"] {
            assert!(!is_new(&of(text), &known), "{text:?}");
        }
        assert!(is_new(&of("https://x.org/c.zip"), &known));
        let offered = Request {
            incoming: Some(RequestId(7)),
            ..of("https://x.org/a.zip")
        };
        assert!(is_new(&offered, &known), "it waits for its own answer");
    }
}
