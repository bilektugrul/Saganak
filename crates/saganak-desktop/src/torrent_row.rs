//! A torrent's extra list card facts: peers, upload speed, why it waits, checking progress and its piece strip.

use std::fmt::Write as _;

use saganak_domain::download::{Download, Status};
use saganak_domain::format;
use saganak_domain::torrent::{LimitHit, SeedStop, WaitReason};
use saganak_service::torrent::TorrentLive;

use crate::DownloadRow;
use crate::list::Formats;

pub fn wait_index(w: WaitReason) -> i32 {
    match w {
        WaitReason::Network => 0,
        WaitReason::BindUnsupported => 1,
        WaitReason::ProxyUnsupported => 2,
        WaitReason::ProxyMissing => 3,
        WaitReason::AdapterGone => 4,
        WaitReason::PortBusy => 5,
        WaitReason::DiskAlmostFull => 6,
        WaitReason::DiskGone => 7,
        WaitReason::NoFilesSelected => 8,
        WaitReason::ForeignFiles => 9,
        WaitReason::NeedsCertificate => 10,
        WaitReason::I2pMissing => 11,
    }
}

/// The strip's paths: one full-height rectangle per run of done buckets, and one per run of partly done ones.
pub fn pieces_paths(buckets: &[u8]) -> (String, String) {
    let (mut done, mut part) = (String::new(), String::new());
    let kind = |v: u8| match v {
        0 => 0,
        255 => 2,
        _ => 1,
    };
    let mut i = 0;
    while i < buckets.len() {
        let k = kind(buckets[i]);
        let mut j = i + 1;
        while j < buckets.len() && kind(buckets[j]) == k {
            j += 1;
        }
        let out = match k {
            2 => Some(&mut done),
            1 => Some(&mut part),
            _ => None,
        };
        if let Some(out) = out {
            let _ = write!(out, "M {i} 0 L {j} 0 L {j} 1 L {i} 1 Z ");
        }
        i = j;
    }
    (done.trim_end().to_owned(), part.trim_end().to_owned())
}

/// Why a finished torrent isn't shared, as `Labels.share-stop` numbers it; -1 when that doesn't matter.
pub fn stop_index(d: &Download) -> i32 {
    let stop = d.torrent.as_ref().and_then(|t| t.seed_stop);
    match stop.filter(|_| d.status == Status::Completed) {
        None | Some(SeedStop::Declined) => -1,
        Some(SeedStop::AwaitingConsent) => 0,
        Some(SeedStop::User | SeedStop::PauseAll) => 1,
        Some(SeedStop::Limit(LimitHit::Ratio)) => 2,
        Some(SeedStop::Limit(LimitHit::SeedingTime)) => 3,
        Some(SeedStop::Limit(LimitHit::Inactive)) => 4,
        Some(SeedStop::Limit(LimitHit::OtherSeeds)) => 5,
        Some(SeedStop::Metered) => 6,
        Some(SeedStop::Background) => 7,
        Some(SeedStop::Waiting) => 8,
        Some(SeedStop::FilesChanged) => 9,
    }
}

pub fn fill(row: &mut DownloadRow, d: &Download, live: Option<&TorrentLive>, f: &Formats<'_>) {
    row.single = false;
    row.no_resume = false;
    let Some(l) = live else { return };
    if matches!(d.status, Status::Downloading | Status::Seeding) {
        row.speed = if l.down > 0 {
            format::speed(l.down, f.bits, f.decimal).into()
        } else {
            "".into()
        };
        row.up_speed = if l.up > 0 {
            format::speed(l.up, f.bits, f.decimal).into()
        } else {
            "".into()
        };
    }
    row.peers = i32::try_from(l.peers).unwrap_or(i32::MAX);
    row.seeds = i32::try_from(l.seeds).unwrap_or(i32::MAX);
    row.stalled = l.stalled;
    row.wait = l.waiting.map_or(-1, wait_index);
    row.checking = l.checking.map_or(-1, i32::from);
    if let Some(c) = l.checking {
        row.progress = f32::from(c) / 1000.0;
        row.indeterminate = false;
    }
    if let Some(buckets) = l
        .buckets
        .as_deref()
        .filter(|_| l.checking.is_none() && d.status != Status::Metadata)
    {
        let (done, part) = pieces_paths(buckets);
        row.pieces = if done.is_empty() && !part.is_empty() {
            "M 0 0 Z".to_owned()
        } else {
            done
        }
        .into();
        row.pieces_part = part.into();
    }
    row.ratio = format!("{}.{:02}", l.ratio_percent / 100, l.ratio_percent % 100)
        .replace('.', &f.decimal.to_string())
        .into();
}

#[cfg(test)]
mod tests {
    use super::pieces_paths;

    #[test]
    fn equal_buckets_share_one_rectangle() {
        assert_eq!(pieces_paths(&[0, 0]), (String::new(), String::new()));
        assert_eq!(
            pieces_paths(&[255, 255, 0, 51, 40]),
            (
                "M 0 0 L 2 0 L 2 1 L 0 1 Z".to_owned(),
                "M 3 0 L 5 0 L 5 1 L 3 1 Z".to_owned()
            )
        );
    }
}
