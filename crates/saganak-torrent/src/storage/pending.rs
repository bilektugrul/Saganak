//! The pieces being downloaded: which of their blocks were written, though the piece isn't checked yet.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use bitvec::vec::BitVec;

const BLOCK: u64 = 16 * 1024;

/// Where the files lie in the torrent, to find the piece a write belongs to.
pub(crate) struct Geometry {
    offsets: Box<[u64]>,
    piece: u64,
    total: u64,
}

impl Geometry {
    pub(crate) fn new(offsets: Box<[u64]>, piece: u64, total: u64) -> Self {
        Self {
            offsets,
            piece: piece.max(1),
            total,
        }
    }

    /// The place in the whole torrent.
    pub(crate) fn at(&self, file: usize, offset: u64) -> Option<u64> {
        self.offsets.get(file).map(|start| start + offset)
    }

    /// The last piece may be shorter.
    fn piece_len(&self, piece: u32) -> u64 {
        self.total.saturating_sub(u64::from(piece) * self.piece).min(self.piece)
    }

    fn blocks(&self, piece: u32) -> usize {
        usize::try_from(self.piece_len(piece).div_ceil(BLOCK)).unwrap_or(0)
    }

    /// Adds the bytes from `at` to `end` to the files they are in.
    fn spread(&self, mut at: u64, end: u64, files: &mut [u64]) {
        let first = self.offsets.partition_point(|start| *start <= at).saturating_sub(1);
        for (i, bytes) in files.iter_mut().enumerate().skip(first) {
            if at >= end {
                break;
            }
            let stop = self.offsets.get(i + 1).copied().unwrap_or(self.total).min(end);
            *bytes += stop.saturating_sub(at);
            at = at.max(stop);
        }
    }
}

#[derive(Default)]
pub(crate) struct Pending(Mutex<HashMap<u32, BitVec>>);

impl Pending {
    fn lock(&self) -> MutexGuard<'_, HashMap<u32, BitVec>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A block may come in two writes, so only the one with its start counts.
    pub(crate) fn wrote(&self, g: &Geometry, at: u64) {
        let within = at % g.piece;
        if !within.is_multiple_of(BLOCK) {
            return;
        }
        let (Ok(piece), Ok(block)) = (u32::try_from(at / g.piece), usize::try_from(within / BLOCK)) else {
            return;
        };
        let mut pieces = self.lock();
        let bits = pieces
            .entry(piece)
            .or_insert_with(|| BitVec::repeat(false, g.blocks(piece)));
        // Every block came, yet more is written: the piece was damaged and starts over.
        if bits.all() {
            bits.fill(false);
        }
        if let Some(mut bit) = bits.get_mut(block) {
            *bit = true;
        }
    }

    pub(crate) fn done(&self, piece: u32) {
        self.lock().remove(&piece);
    }

    pub(crate) fn clear(&self) {
        self.lock().clear();
    }

    /// The unfinished pieces in order, and the bytes they hold.
    pub(crate) fn look(&self, g: &Geometry) -> (Vec<u32>, u64) {
        let pieces = self.lock();
        let mut arriving: Vec<u32> = pieces.keys().copied().collect();
        let mut bytes = 0;
        for (piece, bits) in pieces.iter() {
            bytes += bits.count_ones() as u64 * BLOCK;
            if bits.last().is_some_and(|last| *last) {
                bytes -= (bits.len() as u64 * BLOCK).saturating_sub(g.piece_len(*piece));
            }
        }
        drop(pieces);
        arriving.sort_unstable();
        (arriving, bytes)
    }

    /// The bytes the unfinished pieces hold of each file.
    pub(crate) fn by_file(&self, g: &Geometry) -> Vec<u64> {
        let mut files = vec![0; g.offsets.len()];
        for (piece, bits) in self.lock().iter() {
            let start = u64::from(*piece) * g.piece;
            for block in bits.iter_ones() {
                let at = start + block as u64 * BLOCK;
                g.spread(at, (at + BLOCK).min(start + g.piece_len(*piece)), &mut files);
            }
        }
        files
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIECE: u64 = 4 * BLOCK;
    const TOTAL: u64 = 2 * PIECE + BLOCK + 2_000;

    /// Three files, the second of them empty.
    fn geometry() -> Geometry {
        Geometry::new([0, 100_000, 100_000].into(), PIECE, TOTAL)
    }

    #[test]
    fn blocks_fill_their_pieces_until_those_are_done() {
        let (g, p) = (geometry(), Pending::default());
        p.wrote(&g, 0);
        p.wrote(&g, BLOCK);
        p.wrote(&g, g.at(2, 2 * PIECE - 100_000).unwrap());
        assert_eq!(p.look(&g), (vec![0, 2], 3 * BLOCK));
        p.done(0);
        assert_eq!(p.look(&g), (vec![2], BLOCK));
        p.clear();
        assert_eq!(p.look(&g), (vec![], 0));
        assert_eq!(g.at(3, 0), None);
    }

    #[test]
    fn a_block_in_two_writes_counts_once() {
        let (g, p) = (geometry(), Pending::default());
        p.wrote(&g, BLOCK);
        p.wrote(&g, BLOCK + 10_000);
        assert_eq!(p.look(&g), (vec![0], BLOCK));
    }

    #[test]
    fn the_last_block_counts_with_its_own_size() {
        let (g, p) = (geometry(), Pending::default());
        p.wrote(&g, 2 * PIECE + BLOCK);
        assert_eq!(p.look(&g), (vec![2], 2_000));
    }

    #[test]
    fn a_block_belongs_to_every_file_it_reaches() {
        let (g, p) = (geometry(), Pending::default());
        assert_eq!(p.by_file(&g), [0, 0, 0]);
        p.wrote(&g, 0);
        p.wrote(&g, 2 * PIECE + BLOCK);
        assert_eq!(p.by_file(&g), [BLOCK, 0, 2_000]);
        // From 98,304 to 114,688, over the end of the first file.
        p.wrote(&g, PIECE + 2 * BLOCK);
        assert_eq!(p.by_file(&g), [BLOCK + 1_696, 0, 2_000 + 14_688]);
        assert_eq!(p.by_file(&g).iter().sum::<u64>(), p.look(&g).1);
    }

    #[test]
    fn a_damaged_piece_starts_over() {
        let (g, p) = (geometry(), Pending::default());
        for block in 0..4 {
            p.wrote(&g, block * BLOCK);
        }
        assert_eq!(p.look(&g), (vec![0], PIECE));
        p.wrote(&g, 2 * BLOCK);
        assert_eq!(p.look(&g), (vec![0], BLOCK));
    }
}
