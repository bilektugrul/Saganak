//! The sidebar's torrent filters.

use std::collections::{BTreeMap, HashMap};

use saganak_domain::download::{Download, DownloadId, ErrorKind, Status};
use saganak_domain::torrent::SeedStop;
use saganak_service::torrent::{LiveMap, TorrentLive};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TorrentFilter {
    Torrents,
    Sharing,
    StalledDownloading,
    StalledSharing,
    Checking,
    Moving,
    Inactive,
    Errored,
    MissingFiles,
    Trackerless,
    Tracker(String),
}

/// The filters by state, in the order they are shown, with the name each goes by.
pub const STATES: [(&str, TorrentFilter); 9] = [
    ("all", TorrentFilter::Torrents),
    ("sharing", TorrentFilter::Sharing),
    ("stalled-down", TorrentFilter::StalledDownloading),
    ("stalled-up", TorrentFilter::StalledSharing),
    ("checking", TorrentFilter::Checking),
    ("moving", TorrentFilter::Moving),
    ("inactive", TorrentFilter::Inactive),
    ("errored", TorrentFilter::Errored),
    ("missing", TorrentFilter::MissingFiles),
];
const TRACKERLESS: &str = "trackerless";
const HOST: &str = "host:";

/// Each torrent's tracker hosts; one that isn't in it hasn't been read yet.
pub type Hosts = HashMap<DownloadId, Vec<String>>;

impl TorrentFilter {
    pub fn from_key(key: &str) -> Option<Self> {
        if key == TRACKERLESS {
            return Some(Self::Trackerless);
        }
        if let Some(host) = key.strip_prefix(HOST) {
            return Some(Self::Tracker(host.to_owned()));
        }
        STATES.iter().find(|(k, _)| *k == key).map(|(_, f)| f.clone())
    }

    pub fn key(&self) -> String {
        match self {
            Self::Trackerless => TRACKERLESS.into(),
            Self::Tracker(host) => format!("{HOST}{host}"),
            state => STATES
                .iter()
                .find(|(_, f)| f == state)
                .map_or("", |(k, _)| *k)
                .to_owned(),
        }
    }
}

pub fn matches(filter: &TorrentFilter, d: &Download, live: Option<&TorrentLive>, hosts: Option<&Vec<String>>) -> bool {
    let Some(spec) = &d.torrent else { return false };
    let failed = |kind| d.status == Status::Failed && d.failure.as_ref().is_some_and(|f| f.kind == kind);
    let still = live.is_some_and(|l| l.up == 0 && l.down == 0);
    match filter {
        TorrentFilter::Torrents => true,
        TorrentFilter::Sharing => d.status == Status::Seeding,
        TorrentFilter::StalledDownloading => d.status == Status::Downloading && live.is_some_and(|l| l.stalled),
        TorrentFilter::StalledSharing => d.status == Status::Seeding && still,
        TorrentFilter::Checking => d.status == Status::Checking || live.is_some_and(|l| l.checking.is_some()),
        TorrentFilter::Moving => d.status == Status::Moving,
        TorrentFilter::Inactive => matches!(d.status, Status::Downloading | Status::Seeding) && still,
        TorrentFilter::Errored => d.status == Status::Failed,
        TorrentFilter::MissingFiles => {
            failed(ErrorKind::MissingFiles) || spec.seed_stop == Some(SeedStop::FilesChanged)
        }
        TorrentFilter::Trackerless => hosts.is_some_and(Vec::is_empty),
        TorrentFilter::Tracker(host) => hosts.is_some_and(|h| h.contains(host)),
    }
}

pub type Counted = Vec<(TorrentFilter, usize)>;

/// How many torrents each filter shows: by state, then by tracker host in alphabetical order. Ones that show none are
/// left out, except the chosen one.
pub fn counts(items: &[Download], live: &LiveMap, hosts: &Hosts, chosen: Option<&TorrentFilter>) -> (Counted, Counted) {
    let torrents: Vec<&Download> = items.iter().filter(|d| d.torrent.is_some()).collect();
    let count = |f: &TorrentFilter| {
        torrents
            .iter()
            .filter(|d| matches(f, d, live.get(&d.id).map(AsRef::as_ref), hosts.get(&d.id)))
            .count()
    };
    let shown = |(f, n): &(TorrentFilter, usize)| *n > 0 || Some(f) == chosen;
    let states = STATES
        .iter()
        .map(|(_, f)| (f.clone(), count(f)))
        .filter(shown)
        .collect();
    let mut by_host: BTreeMap<&str, usize> = BTreeMap::new();
    for host in torrents.iter().filter_map(|d| hosts.get(&d.id)).flatten() {
        *by_host.entry(host).or_default() += 1;
    }
    if let Some(TorrentFilter::Tracker(host)) = chosen {
        by_host.entry(host).or_default();
    }
    let none = TorrentFilter::Trackerless;
    let trackers = std::iter::once((none.clone(), count(&none)))
        .filter(shown)
        .chain(
            by_host
                .into_iter()
                .map(|(host, n)| (TorrentFilter::Tracker(host.to_owned()), n)),
        )
        .collect();
    (states, trackers)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use saganak_domain::download::Failure;
    use saganak_domain::torrent::TorrentSpec;

    use super::*;

    fn torrent(id: i64, status: Status) -> Download {
        let mut d = Download::new("magnet:?", "x", 0);
        d.id = DownloadId(id);
        d.status = status;
        d.torrent = Some(TorrentSpec::default());
        d
    }

    fn live(down: u64, up: u64, stalled: bool) -> TorrentLive {
        TorrentLive {
            down,
            up,
            stalled,
            ..TorrentLive::default()
        }
    }

    #[test]
    fn keys_name_their_filter() {
        for (key, filter) in &STATES {
            assert_eq!(TorrentFilter::from_key(key).as_ref(), Some(filter));
            assert_eq!(filter.key(), *key);
        }
        for filter in [TorrentFilter::Trackerless, TorrentFilter::Tracker("t.example".into())] {
            assert_eq!(TorrentFilter::from_key(&filter.key()), Some(filter));
        }
        assert_eq!(TorrentFilter::from_key(""), None);
    }

    #[test]
    fn each_state_has_its_filters() {
        let mut missing = torrent(1, Status::Failed);
        missing.failure = Some(Failure {
            kind: ErrorKind::MissingFiles,
            message: None,
        });
        let mut changed = torrent(1, Status::Completed);
        changed.torrent.as_mut().unwrap().seed_stop = Some(SeedStop::FilesChanged);
        let table: [(Download, Option<TorrentLive>, &[&str]); 10] = [
            (torrent(1, Status::Paused), None, &["all"]),
            (torrent(1, Status::Downloading), Some(live(9, 0, false)), &["all"]),
            (
                torrent(1, Status::Downloading),
                Some(live(0, 0, true)),
                &["all", "stalled-down", "inactive"],
            ),
            (
                torrent(1, Status::Seeding),
                Some(live(0, 5, false)),
                &["all", "sharing"],
            ),
            (
                torrent(1, Status::Seeding),
                Some(live(0, 0, false)),
                &["all", "sharing", "stalled-up", "inactive"],
            ),
            (torrent(1, Status::Checking), None, &["all", "checking"]),
            (torrent(1, Status::Moving), None, &["all", "moving"]),
            (torrent(1, Status::Failed), None, &["all", "errored"]),
            (missing, None, &["all", "errored", "missing"]),
            (changed, None, &["all", "missing"]),
        ];
        for (d, live, expected) in table {
            let got: Vec<&str> = STATES
                .iter()
                .filter(|(_, f)| matches(f, &d, live.as_ref(), None))
                .map(|(k, _)| *k)
                .collect();
            assert_eq!(got, expected, "{:?}", d.status);
        }
        assert!(!matches(
            &TorrentFilter::Torrents,
            &Download::new("https://x", "x", 0),
            None,
            None
        ));
    }

    #[test]
    fn only_filters_with_torrents_are_counted() {
        let items = [
            torrent(1, Status::Seeding),
            torrent(2, Status::Paused),
            torrent(3, Status::Paused),
        ];
        let map: LiveMap = [(DownloadId(1), Arc::new(live(0, 7, false)))].into();
        let hosts: Hosts = [
            (DownloadId(1), vec!["b.example".into(), "a.example".into()]),
            (DownloadId(2), vec!["a.example".into()]),
            (DownloadId(3), Vec::new()),
        ]
        .into();
        let chosen = TorrentFilter::Moving;
        let (states, trackers) = counts(&items, &map, &hosts, Some(&chosen));
        let named = |list: Vec<(TorrentFilter, usize)>| list.into_iter().map(|(f, n)| (f.key(), n)).collect::<Vec<_>>();
        assert_eq!(
            named(states),
            [("all".into(), 3), ("sharing".into(), 1), ("moving".into(), 0)]
        );
        assert_eq!(
            named(trackers),
            [
                ("trackerless".into(), 1),
                ("host:a.example".into(), 2),
                ("host:b.example".into(), 1)
            ]
        );
    }
}
