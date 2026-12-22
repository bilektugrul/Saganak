//! The compact list's extra columns, most of them for torrents. The five first ones are drawn by the list itself.

use saganak_domain::download::{Download, Status};
use saganak_domain::format;
use saganak_domain::settings::ListColumn;
use saganak_domain::torrent::share::effective_limits;
use saganak_domain::torrent::{InfoHash, ShareLimits};
use saganak_service::torrent::{SharingState, TorrentLive};
use saganak_torrent::bitv::hex_bytes;

use super::Formats;

/// The columns that can be added, in the order they appear, with the name of their title and their width.
pub const EXTRAS: [(ListColumn, &str, u16); 20] = [
    (ListColumn::Upload, "column_upload", 80),
    (ListColumn::Peers, "column_peers", 60),
    (ListColumn::Seeds, "column_seeds", 60),
    (ListColumn::Ratio, "column_ratio", 60),
    (ListColumn::RatioLimit, "column_ratio_limit", 80),
    (ListColumn::Popularity, "column_popularity", 80),
    (ListColumn::Uploaded, "column_uploaded", 80),
    (ListColumn::Downloaded, "column_downloaded", 80),
    (ListColumn::Remaining, "column_remaining", 80),
    (ListColumn::TimeActive, "column_time_active", 80),
    (ListColumn::SeedingTime, "column_seeding_time", 80),
    (ListColumn::DownLimit, "column_down_limit", 90),
    (ListColumn::UpLimit, "column_up_limit", 90),
    (ListColumn::QueuePos, "column_queue_pos", 50),
    (ListColumn::Completed, "column_completed", 90),
    (ListColumn::Tracker, "column_tracker", 150),
    (ListColumn::SavePath, "column_save_path", 180),
    (ListColumn::Private, "column_private", 60),
    (ListColumn::InfoHash, "column_info_hash", 280),
    (ListColumn::Comment, "column_comment", 180),
];
const GAP: u16 = 12;
const DAY_MS: u64 = 86_400_000;

/// The chosen extra columns in their order, each with the list width it needs to appear.
pub fn chosen(columns: &[ListColumn]) -> Vec<(ListColumn, &'static str, u16, u16)> {
    let fixed = [
        (ListColumn::Size, 120),
        (ListColumn::Speed, 80),
        (ListColumn::TimeLeft, 70),
        (ListColumn::Added, 90),
        (ListColumn::Site, 130),
    ];
    let mut taken: u16 = fixed
        .iter()
        .filter(|(c, _)| columns.contains(c))
        .map(|(_, w)| w + GAP)
        .sum::<u16>()
        + 270;
    EXTRAS
        .iter()
        .filter(|(c, ..)| columns.contains(c))
        .map(|&(c, title, width)| {
            taken += width + GAP;
            (c, title, width, taken)
        })
        .collect()
}

/// Whether the column needs the torrent's sharing counters.
pub fn needs_sharing(columns: &[ListColumn]) -> bool {
    columns.iter().any(|c| {
        matches!(
            c,
            ListColumn::Uploaded
                | ListColumn::Ratio
                | ListColumn::SeedingTime
                | ListColumn::TimeActive
                | ListColumn::Popularity
        )
    })
}

pub fn ratio(percent: u32, decimal: char) -> String {
    format!("{}{decimal}{:02}", percent / 100, percent % 100)
}

/// The ratio for each day a torrent was active; less than an hour tells nothing about a day.
pub fn popularity(ratio_percent: u32, active_ms: u64) -> Option<u32> {
    (active_ms >= DAY_MS / 24)
        .then(|| u128::from(ratio_percent) * u128::from(DAY_MS) / u128::from(active_ms))
        .and_then(|p| u32::try_from(p).ok())
}

/// What a row knows beside its download.
#[derive(Clone, Copy, Default)]
pub struct Facts<'a> {
    pub live: Option<&'a TorrentLive>,
    pub sharing: Option<&'a SharingState>,
    pub hosts: Option<&'a Vec<String>>,
    /// Its place in the line of waiting downloads, from 1.
    pub place: Option<usize>,
    pub limits: ShareLimits,
    /// "Yes", for a private torrent.
    pub yes: &'a str,
}

fn or_empty(value: Option<String>) -> String {
    value.unwrap_or_default()
}

/// The ratio a torrent's sharing stops at.
pub fn ratio_limit(d: &Download, limits: &ShareLimits) -> Option<u32> {
    effective_limits(&d.torrent.as_ref()?.share, limits)?.ratio_percent
}

fn info_hash(hash: InfoHash) -> String {
    hash.v1
        .map(|h| hex_bytes(&h))
        .or_else(|| hash.v2.map(|h| hex_bytes(&h)))
        .unwrap_or_default()
}

pub fn text(column: ListColumn, d: &Download, x: &Facts<'_>, f: &Formats<'_>) -> String {
    let bytes = |n: u64| format::bytes(n, f.decimal);
    let speed = |n: u64| (n > 0).then(|| format::speed(n, f.bits, f.decimal));
    let time = |ms: u64| (ms >= 1000).then(|| format::duration(ms / 1000, f.units));
    match column {
        ListColumn::Remaining => {
            let left = d.total_bytes.map(|t| t.saturating_sub(d.downloaded_bytes));
            return or_empty(left.filter(|l| *l > 0).map(bytes));
        }
        ListColumn::Downloaded => return bytes(d.downloaded_bytes),
        ListColumn::Completed => return or_empty(d.finished_at.map(super::added_date)),
        ListColumn::DownLimit => return or_empty(speed(d.speed_limit)),
        ListColumn::QueuePos => return or_empty(x.place.map(|p| p.to_string())),
        ListColumn::SavePath => return or_empty(d.storage.dir_ref.clone()),
        _ => {}
    }
    let Some(spec) = &d.torrent else {
        return String::new();
    };
    let moving = x
        .live
        .filter(|_| matches!(d.status, Status::Downloading | Status::Seeding));
    let active = x.sharing.map(|s| d.active_ms + s.seeding_ms);
    or_empty(match column {
        ListColumn::Upload => moving.and_then(|l| speed(l.up)),
        ListColumn::Peers => moving.map(|l| l.peers.to_string()),
        ListColumn::Seeds => moving.map(|l| l.seeds.to_string()),
        ListColumn::Ratio => x.sharing.map(|s| ratio(s.ratio_percent, f.decimal)),
        ListColumn::RatioLimit => ratio_limit(d, &x.limits).map(|r| ratio(r, f.decimal)),
        ListColumn::Popularity => x
            .sharing
            .and_then(|s| popularity(s.ratio_percent, active.unwrap_or(0)))
            .map(|p| ratio(p, f.decimal)),
        ListColumn::Uploaded => x.sharing.map(|s| bytes(s.uploaded)),
        ListColumn::TimeActive => active.and_then(time),
        ListColumn::SeedingTime => x.sharing.and_then(|s| time(s.seeding_ms)),
        ListColumn::UpLimit => speed(spec.upload_limit),
        ListColumn::Tracker => x.hosts.and_then(|h| h.first().cloned()),
        ListColumn::Private => spec.private.then(|| x.yes.to_owned()),
        ListColumn::InfoHash => spec.hash.map(info_hash),
        ListColumn::Comment => spec.comment.clone(),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use saganak_domain::format::DurationUnits;
    use saganak_domain::torrent::{ShareChoice, TorrentSpec};

    use super::*;

    const F: Formats<'_> = Formats {
        decimal: '.',
        bits: false,
        units: DurationUnits {
            day: "d",
            hour: "h",
            minute: "m",
            second: "s",
        },
    };

    #[test]
    fn columns_appear_one_after_another() {
        let shown = chosen(&[ListColumn::Peers, ListColumn::Size, ListColumn::Upload]);
        let wide: Vec<_> = shown.iter().map(|(c, _, _, from)| (*c, *from)).collect();
        assert_eq!(wide, [(ListColumn::Upload, 494), (ListColumn::Peers, 566)]);
    }

    #[test]
    fn a_torrent_fills_its_columns() {
        let mut d = Download::new("magnet:?", "Film", 0);
        d.status = Status::Seeding;
        d.active_ms = 3_600_000;
        d.downloaded_bytes = 1000;
        d.torrent = Some(TorrentSpec {
            private: true,
            share: ShareChoice::Own(ShareLimits {
                ratio_percent: Some(150),
                ..ShareLimits::default()
            }),
            ..TorrentSpec::default()
        });
        let live = TorrentLive {
            peers: 3,
            ..TorrentLive::default()
        };
        let sharing = SharingState {
            ratio_percent: 50,
            seeding_ms: 82_800_000,
            ..SharingState::default()
        };
        let hosts = vec!["t.example".to_owned()];
        let x = Facts {
            live: Some(&live),
            sharing: Some(&sharing),
            hosts: Some(&hosts),
            yes: "Yes",
            ..Facts::default()
        };
        for (column, expected) in [
            (ListColumn::Peers, "3"),
            (ListColumn::Upload, ""),
            (ListColumn::Ratio, "0.50"),
            (ListColumn::RatioLimit, "1.50"),
            (ListColumn::Popularity, "0.50"),
            (ListColumn::Tracker, "t.example"),
            (ListColumn::Private, "Yes"),
            (ListColumn::QueuePos, ""),
        ] {
            assert_eq!(text(column, &d, &x, &F), expected, "{column}");
        }
        d.torrent = None;
        assert_eq!(text(ListColumn::Peers, &d, &x, &F), "", "a file has no peers");
    }
}
