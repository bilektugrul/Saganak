//! From the app's values to libtorrent's and back.

use std::collections::BTreeSet;
use std::num::NonZeroU32;

use saganak_domain::torrent::{FilePriority, PieceOrder};
use saganak_lt::{LtAdd, LtLimits, LtPart, LtPeer, LtUnfinished};

use super::known::{Shape, Wish};
use super::resume::Remembered;
use super::settings::limit;
use crate::details::PeerRow;
use crate::meta::ReadLimits;

const NORMAL: u8 = 4;
/// Asked for before everything else.
pub(super) const FIRST: u8 = 7;

/// libtorrent's number for a priority.
pub const fn level(priority: FilePriority) -> u8 {
    match priority {
        FilePriority::Skip => 0,
        FilePriority::Normal => NORMAL,
        FilePriority::High => 6,
        FilePriority::Maximum => FIRST,
    }
}

/// One for each file; those wanted without a priority of their own get the normal one.
pub(super) fn levels(files: usize, wanted: &BTreeSet<u32>, priorities: &[u8]) -> Vec<u8> {
    let mut levels = vec![0; files];
    for &file in wanted {
        if let Some(level) = levels.get_mut(file as usize) {
            let own = priorities.get(file as usize).copied().unwrap_or(NORMAL);
            *level = own.clamp(1, FIRST);
        }
    }
    levels
}

pub(super) fn per_second(bytes: Option<NonZeroU32>) -> i32 {
    limit(bytes.map_or(0, |b| b.get().into()))
}

/// A torrent as libtorrent is given it. `waits` keeps it from being checked yet.
pub(super) fn session_torrent(
    id: u32,
    wish: &Wish,
    shape: &Shape,
    remembered: Remembered,
    waits: bool,
    connections: i32,
) -> LtAdd {
    let unfinished = remembered.unfinished.into_iter().map(|u| LtUnfinished {
        piece: u.piece,
        blocks: u.blocks,
        count: u.count,
    });
    LtAdd {
        id,
        torrent: wish.terms.bytes.to_vec(),
        // The app has read it with the user's own limits already.
        limits: LtLimits {
            bytes: ReadLimits::KNOWN.max_bytes as u64,
            pieces: shape.pieces,
            depth: ReadLimits::KNOWN.max_depth,
            tokens: ReadLimits::KNOWN.max_tokens,
        },
        priorities: wish.levels.clone(),
        pieces: shape.pieces,
        have: remembered.have,
        unfinished: unfinished.collect(),
        paused: waits,
        private_torrent: shape.private,
        sequential: wish.order != PieceOrder::Default,
        // A check only runs while the torrent isn't paused.
        stop_when_ready: wish.paused,
        down: per_second(wish.terms.down_bps),
        up: per_second(wish.terms.up_bps),
        connections,
        ..LtAdd::default()
    }
}

/// The first and the last piece of every wanted file.
pub(super) fn edges(shape: &Shape, levels: &[u8]) -> Vec<u32> {
    let size = u64::from(shape.piece_len.max(1));
    let mut out = BTreeSet::new();
    let mut start = 0;
    for (length, level) in shape.sizes.iter().zip(levels) {
        if *length > 0 && *level > 0 {
            let piece = |at: u64| u32::try_from(at / size).unwrap_or(u32::MAX);
            out.extend([piece(start), piece(start + length - 1)]);
        }
        start += length;
    }
    out.into_iter().collect()
}

/// The bytes of each file in pieces that aren't complete; where in a piece its blocks are isn't told, so they count
/// from its start.
pub(super) fn by_file(shape: &Shape, parts: &[LtPart]) -> Vec<u64> {
    let mut out = vec![0; shape.sizes.len()];
    let starts: Vec<u64> = shape
        .sizes
        .iter()
        .scan(0_u64, |next, size| {
            let start = *next;
            *next += size;
            Some(start)
        })
        .collect();
    for part in parts {
        let from = u64::from(part.piece) * u64::from(shape.piece_len);
        let to = from + u64::from(part.bytes);
        let first = starts.partition_point(|s| *s <= from).saturating_sub(1);
        for (i, start) in starts.iter().enumerate().skip(first) {
            if *start >= to {
                break;
            }
            let end = (start + shape.sizes[i]).min(to);
            out[i] += end.saturating_sub(from.max(*start));
        }
    }
    out
}

pub(super) fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub(super) fn small(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

/// The connected peers, the busiest first.
pub(super) fn rows(peers: Vec<LtPeer>, piece_len: u32) -> Vec<PeerRow> {
    let mut rows: Vec<PeerRow> = peers
        .into_iter()
        .filter(|p| !p.connecting)
        .map(|p| PeerRow {
            addr: p.addr.addr().to_string(),
            client: Some(p.client).filter(|c| !c.is_empty()),
            kind: Some(if p.utp { "µTP" } else { "TCP" }.into()),
            encrypted: p.encrypted,
            incoming: p.incoming,
            downloaded: count(p.down),
            uploaded: count(p.up),
            down_bps: count(p.down_rate.into()),
            up_bps: count(p.up_rate.into()),
            pieces: u32::try_from(count(p.down) / u64::from(piece_len.max(1))).unwrap_or(u32::MAX),
            errors: small(p.errors),
            country: None,
        })
        .collect();
    rows.sort_by(|a, b| (b.down_bps + b.up_bps, &a.addr).cmp(&(a.down_bps + a.up_bps, &b.addr)));
    rows
}
