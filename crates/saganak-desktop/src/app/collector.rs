//! The link collector: reads a page, lists the files it links to and hands the picked ones to the add window.

use std::cell::RefCell;

use saganak_domain::files::FileCategory;
use saganak_domain::request::RequestOptions;
use saganak_i18n::texts;
use saganak_service::PageLink;
use slint::{ComponentHandle, SharedString};

use super::{Presenter, keep_rows, later};
use crate::add_window::Shape;
use crate::{CollectorState, TickRow};

const CATEGORIES: [FileCategory; 6] = [
    FileCategory::Video,
    FileCategory::Music,
    FileCategory::Document,
    FileCategory::Archive,
    FileCategory::App,
    FileCategory::Image,
];

#[derive(Default)]
struct Found {
    page: String,
    links: Vec<PageLink>,
    on: Vec<bool>,
    category: Option<FileCategory>,
    filter: String,
    /// Indices into `links` of the rows shown now.
    shown: Vec<usize>,
    /// The row ticked last, where a Shift range starts.
    anchor: Option<usize>,
}

thread_local! {
    static FOUND: RefCell<Found> = RefCell::default();
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or_default().to_owned()
}

impl Found {
    fn matches(&self, link: &PageLink) -> bool {
        let filter = self.filter.trim().to_lowercase();
        self.category.is_none_or(|c| c == link.category)
            && (filter.is_empty()
                || link.name.to_lowercase().contains(&filter)
                || link.text.as_deref().is_some_and(|t| t.to_lowercase().contains(&filter)))
    }
}

impl Presenter {
    pub(super) fn open_collector(&self, page: Option<String>) {
        let Some(w) = self.adding.ready_window() else { return };
        let c = w.global::<CollectorState>();
        c.set_open(true);
        if let Some(page) = page {
            c.set_page(page.into());
            self.collect_links();
        }
        self.show_add_window(&w, Shape::List);
    }

    pub(super) fn collect_links(&self) {
        let Some(w) = self.adding.window() else { return };
        let c = w.global::<CollectorState>();
        let page = c.get_page().trim().to_owned();
        if page.is_empty() {
            return;
        }
        c.set_state(1);
        let service = self.service.clone();
        self.rt.spawn(async move {
            let found = service.collect_links(&page, &RequestOptions::default()).await;
            later(move |p| p.links_collected(page, found));
        });
    }

    fn links_collected(&self, page: String, found: Result<Vec<PageLink>, saganak_net::DownloadError>) {
        let Some(w) = self.adding.window() else { return };
        let c = w.global::<CollectorState>();
        match found {
            Ok(links) if links.is_empty() => {
                c.set_state(3);
                c.set_note(texts().get("collector_none", &[]).into());
            }
            Ok(links) => {
                FOUND.with_borrow_mut(|f| {
                    *f = Found {
                        page,
                        on: vec![false; links.len()],
                        links,
                        ..Found::default()
                    };
                });
                c.set_filter(SharedString::new());
                c.set_category(-1);
                c.set_state(2);
                self.show_collected();
            }
            Err(e) => {
                c.set_state(3);
                c.set_note(saganak_service::mask(&e.to_string()).into());
            }
        }
    }

    fn show_collected(&self) {
        let Some(w) = self.adding.window() else { return };
        let c = w.global::<CollectorState>();
        FOUND.with_borrow_mut(|f| {
            f.shown = (0..f.links.len()).filter(|i| f.matches(&f.links[*i])).collect();
            let rows: Vec<TickRow> = f
                .shown
                .iter()
                .enumerate()
                .map(|(row, i)| {
                    let link = &f.links[*i];
                    let host = host_of(&link.url);
                    let from = match &link.text {
                        Some(t) => format!("{t} · {host}"),
                        None => host,
                    };
                    TickRow {
                        index: i32::try_from(row).unwrap_or(i32::MAX),
                        label: format!("{}, {from}", link.name).into(),
                        text: link.name.as_str().into(),
                        second: from.into(),
                        available: true,
                        checked: f.on[*i],
                        ..TickRow::default()
                    }
                })
                .collect();
            keep_rows(&c.get_links(), rows, |m| c.set_links(m));
            let mut counts = vec![i32::try_from(f.links.len()).unwrap_or(i32::MAX)];
            counts.extend(
                CATEGORIES.iter().map(|cat| {
                    i32::try_from(f.links.iter().filter(|l| l.category == *cat).count()).unwrap_or(i32::MAX)
                }),
            );
            keep_rows(&c.get_counts(), counts, |m| c.set_counts(m));
            let picked = f.on.iter().filter(|o| **o).count();
            c.set_picked(i32::try_from(picked).unwrap_or(i32::MAX));
            c.set_note(
                texts()
                    .get("collector_found", &[&f.links.len(), &f.shown.len(), &picked])
                    .into(),
            );
        });
    }

    pub(super) fn collector_toggle(&self, row: usize, on: bool, shift: bool) {
        FOUND.with_borrow_mut(|f| {
            let from = f.anchor.filter(|_| shift).unwrap_or(row);
            for r in from.min(row)..=from.max(row) {
                if let Some(i) = f.shown.get(r).copied() {
                    f.on[i] = on;
                }
            }
            f.anchor = Some(row);
        });
        self.show_collected();
    }

    /// Checks or clears every row shown now.
    pub(super) fn collector_all(&self, on: bool) {
        FOUND.with_borrow_mut(|f| {
            for i in f.shown.clone() {
                f.on[i] = on;
            }
        });
        self.show_collected();
    }

    pub(super) fn collector_category(&self, index: i32) {
        FOUND.with_borrow_mut(|f| {
            f.category = usize::try_from(index).ok().and_then(|i| CATEGORIES.get(i).copied());
        });
        if let Some(w) = self.adding.window() {
            w.global::<CollectorState>().set_category(index);
        }
        self.show_collected();
    }

    pub(super) fn collector_filter(&self, text: &str) {
        FOUND.with_borrow_mut(|f| text.clone_into(&mut f.filter));
        self.show_collected();
    }

    /// Opens the add window with the picked links, the page as their Referer.
    pub(super) fn collector_add(&self) {
        let (links, page) = FOUND.with_borrow(|f| {
            let links: Vec<String> = f
                .links
                .iter()
                .zip(&f.on)
                .filter(|(_, on)| **on)
                .map(|(l, _)| l.url.clone())
                .collect();
            (links, f.page.clone())
        });
        if links.is_empty() {
            return;
        }
        if let Some(w) = self.adding.window() {
            w.global::<CollectorState>().set_open(false);
        }
        let request = crate::adding::Request {
            text: links.join("\n"),
            options: RequestOptions {
                referer: Some(page),
                ..RequestOptions::default()
            },
            ..crate::adding::Request::default()
        };
        self.adding.open(request, self.decimal());
    }
}
