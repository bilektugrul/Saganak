//! What the details of one torrent show, asked for only while they are open.

use std::collections::HashMap;
use std::sync::Arc;

use saganak_net::countries::Country;
use tokio::time::Instant;

use crate::TorrentError;
use crate::engine::{Actor, id};
use crate::status::HashKey;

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
    /// TCP or uTP.
    pub kind: Option<String>,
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

/// The totals of the last look at the peers, for their speeds.
#[derive(Default)]
pub(crate) struct PeerMarks {
    at: Option<Instant>,
    totals: HashMap<String, (u64, u64)>,
}

impl PeerMarks {
    fn speeds(&mut self, rows: &mut [PeerRow], now: Instant) {
        let gap = self
            .at
            .and_then(|at| u64::try_from(now.duration_since(at).as_millis()).ok())
            .filter(|ms| *ms > 0);
        if let Some(gap) = gap {
            for row in rows.iter_mut() {
                if let Some((down, up)) = self.totals.get(&row.addr) {
                    row.down_bps = row.downloaded.saturating_sub(*down) * 1000 / gap;
                    row.up_bps = row.uploaded.saturating_sub(*up) * 1000 / gap;
                }
            }
        }
        self.at = Some(now);
        self.totals = rows
            .iter()
            .map(|r| (r.addr.clone(), (r.downloaded, r.uploaded)))
            .collect();
    }
}

impl Actor {
    pub(crate) fn pieces(&self, key: HashKey) -> Result<PieceMap, TorrentError> {
        let (session, _) = self.handle_of(key)?;
        let api = librqbit::api::Api::new(Arc::clone(session), None);
        let (have, total) = api
            .api_dump_haves(id(key))
            .map_err(|e| TorrentError::Engine(e.to_string()))?;
        Ok(PieceMap {
            have: have.as_raw_slice().into(),
            total,
            arriving: self.registry.arriving(&key).0.into(),
        })
    }

    /// The connected peers, the busiest first.
    // The filter type librqbit takes here isn't exported, so it can't be named.
    #[allow(clippy::default_trait_access)]
    pub(crate) fn peers(&mut self, key: HashKey) -> Result<Vec<PeerRow>, TorrentError> {
        let (_, handle) = self.handle_of(key)?;
        let Some(live) = handle.live() else {
            return Ok(Vec::new());
        };
        let mut rows: Vec<PeerRow> = live
            .per_peer_stats_snapshot(Default::default())
            .peers
            .into_iter()
            .map(|(addr, peer)| PeerRow {
                addr,
                client: peer.client_name,
                kind: peer.conn_kind.map(|k| k.to_string()),
                incoming: peer.counters.incoming_connections > 0,
                downloaded: peer.counters.fetched_bytes,
                uploaded: peer.counters.uploaded_bytes,
                pieces: peer.counters.downloaded_and_checked_pieces,
                errors: peer.counters.errors,
                ..PeerRow::default()
            })
            .collect();
        if let Some(known) = self.torrents.get_mut(&key) {
            known.peer_marks.speeds(&mut rows, Instant::now());
        }
        rows.sort_by(|a, b| (b.down_bps + b.up_bps, &a.addr).cmp(&(a.down_bps + a.up_bps, &b.addr)));
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn peer_speeds_come_from_two_looks() {
        let row = |downloaded, uploaded| PeerRow {
            addr: "a".into(),
            downloaded,
            uploaded,
            ..PeerRow::default()
        };
        let start = Instant::now();
        let mut marks = PeerMarks::default();
        let mut first = [row(1000, 0)];
        marks.speeds(&mut first, start);
        assert_eq!((first[0].down_bps, first[0].up_bps), (0, 0));
        let mut second = [row(3000, 500)];
        marks.speeds(&mut second, start + Duration::from_millis(500));
        assert_eq!((second[0].down_bps, second[0].up_bps), (4000, 1000));
        let mut again = [row(10, 0)];
        marks.speeds(&mut again, start + Duration::from_secs(1));
        assert_eq!(again[0].down_bps, 0, "it reconnected");
    }
}
