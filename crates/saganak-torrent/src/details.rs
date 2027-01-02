//! What the details of one torrent show, asked for only while they are open.

use std::sync::Arc;

use saganak_net::countries::Country;

/// Which pieces are there, one bit each from the highest down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PieceMap {
    pub have: Arc<[u8]>,
    pub total: u32,
    /// The pieces that began to come but aren't checked yet.
    pub arriving: Arc<[u32]>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerRow {
    pub addr: String,
    pub client: Option<String>,
    /// `TCP` or `µTP`.
    pub kind: Option<String>,
    pub encrypted: bool,
    pub incoming: bool,
    pub downloaded: u64,
    pub uploaded: u64,
    pub down_bps: u64,
    pub up_bps: u64,
    pub pieces: u32,
    pub errors: u32,
    /// Not known to the engine; the service fills it in.
    pub country: Option<Country>,
}

/// How many copies of the torrent the connected peers have together, in hundredths; `counts` tells how many of them
/// have each piece. The rest over the rarest pieces is the share of those more peers have.
pub fn copies(counts: &[i32]) -> Option<u32> {
    let least = *counts.iter().min()?;
    let more = counts.iter().filter(|n| **n > least).count() * 100 / counts.len();
    let whole = u32::try_from(least).ok()?;
    Some(whole.saturating_mul(100).saturating_add(u32::try_from(more).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_count_the_rarest_piece_and_the_share_of_the_others() {
        assert_eq!(copies(&[3, 4, 3, 5]), Some(350));
        assert_eq!(copies(&[0, 0, 1]), Some(33));
        assert_eq!(copies(&[2, 2]), Some(200));
        assert_eq!(copies(&[]), None, "a whole torrent isn't counted");
    }
}
