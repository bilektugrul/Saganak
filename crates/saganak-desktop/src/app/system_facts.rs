//! What the settings show of the system itself: adapters, starting at sign-in, the browser helper and what opens
//! torrents. Reading it takes a while, so the last answer is kept and renewed in the background.

use std::cell::{Cell, RefCell};
use std::net::IpAddr;

use super::{Presenter, later};

#[derive(Clone, PartialEq, Eq)]
pub struct Facts {
    /// The connected adapters with an address of each.
    pub adapters: Vec<(String, IpAddr)>,
    pub adapter_names: Vec<String>,
    pub autostart: bool,
    pub firefox_linked: bool,
    /// Explorer's right-click menu sends files.
    #[cfg(windows)]
    pub explorer_entry: bool,
}

/// Whether torrents and magnet links open with Sağanak, and whether another app was picked in Windows.
#[cfg(feature = "torrent")]
pub type Links = (bool, bool);

thread_local! {
    static FACTS: RefCell<Option<Facts>> = const { RefCell::new(None) };
    #[cfg(feature = "torrent")]
    static LINKS: Cell<Option<Links>> = const { Cell::new(None) };
    /// Goes up with each change made here, so an older answer isn't taken over.
    static TURN: Cell<u32> = const { Cell::new(0) };
}

fn read() -> Facts {
    Facts {
        adapters: crate::os::proxy::adapters()
            .into_iter()
            .map(|a| (a.name, a.address))
            .collect(),
        adapter_names: crate::os::proxy::adapter_names(),
        autostart: crate::os::autostart::enabled(),
        firefox_linked: crate::os::firefox::registered(&saganak_ipc::data_dir()),
        #[cfg(windows)]
        explorer_entry: crate::os::explorer::shown(),
    }
}

#[cfg(feature = "torrent")]
fn read_links() -> Links {
    let ours = crate::os::associations::enabled();
    (ours, ours && crate::os::associations::taken())
}

/// The last answer; the first one is read right away.
pub fn known() -> Facts {
    if let Some(facts) = FACTS.with_borrow(Clone::clone) {
        return facts;
    }
    let facts = read();
    FACTS.set(Some(facts.clone()));
    facts
}

#[cfg(feature = "torrent")]
pub fn links() -> Links {
    LINKS.get().unwrap_or_else(|| {
        let links = read_links();
        LINKS.set(Some(links));
        links
    })
}

/// After a change made here, which has to show at once.
pub fn read_again() {
    TURN.set(TURN.get().wrapping_add(1));
    FACTS.set(Some(read()));
}

#[cfg(feature = "torrent")]
pub fn read_links_again() -> Links {
    TURN.set(TURN.get().wrapping_add(1));
    LINKS.take();
    links()
}

impl Presenter {
    /// Reads them again in the background and shows what changed.
    pub(super) fn renew_system_facts(&self) {
        if self.settings_window().is_none() {
            return;
        }
        let turn = TURN.get();
        self.rt.spawn_blocking(move || {
            let facts = read();
            #[cfg(feature = "torrent")]
            let links = read_links();
            later(move |p| {
                if TURN.get() != turn {
                    return;
                }
                if FACTS.with_borrow(|known| known.as_ref() != Some(&facts)) {
                    FACTS.set(Some(facts));
                    p.show_settings();
                }
                #[cfg(feature = "torrent")]
                if LINKS.replace(Some(links)) != Some(links) {
                    p.refresh_torrent_status();
                }
            });
        });
    }
}
