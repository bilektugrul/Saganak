//! What libtorrent says, and what comes of it.

use std::net::SocketAddr;
use std::sync::Arc;

use bitvec::order::Msb0;
use bitvec::slice::BitSlice;
use saganak_domain::torrent::PeerProtocol;
use saganak_lt::{LtBatch, LtEvent, LtEventKind, LtFiles, LtParts, LtResume, LtState};

use super::actor::Actor;
use super::convert::{count, rows};
use super::known::{Ask, Known, Stage, Turn};
use super::open::why_deaf;
use super::resume::{Remembered, Unfinished};
use super::settings::with_tries;
use super::snapshot::CHECKING_FILES;
use crate::details::PieceMap;
use crate::snapshot::BUCKETS;

impl Known {
    /// Answers questions about the pieces whose both halves are there.
    fn answer_pieces(&mut self) {
        let whole = |ask: &mut Ask| {
            matches!(
                ask,
                Ask::Pieces {
                    map: Some(_),
                    arriving: Some(_),
                    ..
                }
            )
        };
        for ask in self.asks.extract_if(.., whole) {
            if let Ask::Pieces {
                reply,
                map: Some((have, total)),
                arriving: Some(arriving),
            } = ask
            {
                let _ = reply.send(Ok(PieceMap { have, total, arriving }));
            }
        }
    }
}

impl Actor {
    pub(super) fn drain(&mut self) {
        let Ok(lt) = self.lt() else { return };
        if let Ok(batch) = lt.drain() {
            self.take_in(batch);
        }
    }

    fn take_in(&mut self, batch: LtBatch) {
        let news = batch.updated || !batch.files.is_empty();
        for event in batch.events {
            self.event(&event);
        }
        for state in batch.states {
            self.state(state);
        }
        for files in batch.files {
            self.files(files);
        }
        for parts in batch.parts {
            self.parts(parts);
        }
        for list in batch.peers {
            self.lookup_peers(list.id, &list.peers);
            let Some(known) = self.by_number(list.id) else {
                continue;
            };
            let rows = rows(list.peers, known.shape.piece_len);
            for ask in known.asks.extract_if(.., |a| matches!(a, Ask::Peers(_))) {
                if let Ask::Peers(reply) = ask {
                    let _ = reply.send(Ok(rows.clone()));
                }
            }
        }
        for list in batch.availability {
            let Some(known) = self.by_number(list.id) else {
                continue;
            };
            for ask in known.asks.extract_if(.., |a| matches!(a, Ask::Availability(_))) {
                if let Ask::Availability(reply) = ask {
                    let _ = reply.send(Ok(list.counts.clone()));
                }
            }
        }
        for resume in batch.resumes {
            self.resume_data(resume);
        }
        if !batch.counters.is_empty() {
            self.counters(&batch.counters);
        }
        self.let_check();
        if news {
            self.publish();
        }
    }

    pub(super) fn by_number(&mut self, id: u32) -> Option<&mut Known> {
        let key = self.by_id.get(&id)?;
        self.torrents.get_mut(key)
    }

    fn event(&mut self, event: &LtEvent) {
        let id = event.id;
        match event.kind {
            LtEventKind::Added => self.added(event),
            LtEventKind::Checked => self.checked(id),
            LtEventKind::Paused => {
                if let Some(known) = self.by_number(id)
                    && (known.stage == Stage::Pausing || known.paused_at.is_some())
                {
                    known.stage = Stage::Paused;
                }
            }
            LtEventKind::Finished => {
                if let Some(known) = self.by_number(id) {
                    known.dirty = true;
                }
            }
            LtEventKind::PrioritiesSet => self.ask_edges(id),
            LtEventKind::Metadata => {
                if let Ok(lt) = self.lt()
                    && self.lookups.iter().any(|l| l.id == id)
                {
                    // Who sent it is asked for the files first.
                    let _ = lt.post_peers(id);
                    let _ = lt.save_resume(id, true, false);
                }
            }
            LtEventKind::TorrentError | LtEventKind::FileError => self.broke(event),
            LtEventKind::ResumeFailed => {
                if let Some(known) = self.by_number(id) {
                    (known.saving, known.dirty) = (false, false);
                }
            }
            LtEventKind::Listening => {
                let utp_only = self.config.protocol == PeerProtocol::Utp;
                if let Some(open) = &mut self.open
                    && event.utp == utp_only
                {
                    open.listening.get_or_insert(event.endpoint.port);
                }
            }
            LtEventKind::ListenFailed => {
                if let Some(open) = &mut self.open {
                    open.deaf.get_or_insert_with(|| why_deaf(event));
                }
            }
            LtEventKind::ExternalIp => {
                let ip = event.endpoint.addr().ip();
                self.mail
                    .status
                    .send_if_modified(|s| s.external_ip.replace(ip) != Some(ip));
            }
            LtEventKind::PortMapped => self.mail.status.send_modify(|s| {
                s.port_mapped = Some(true);
                if !event.utp {
                    s.external_port = u16::try_from(event.number).ok();
                }
            }),
            LtEventKind::PortMapError => {
                let fails = |s: &mut crate::status::EngineStatus| {
                    let new = s.port_mapped.is_none();
                    s.port_mapped.get_or_insert(false);
                    new
                };
                self.mail.status.send_if_modified(fails);
            }
            LtEventKind::Blocked => self.mail.status.send_modify(|s| s.blocked += 1),
            LtEventKind::Dropped => self.ask_anew(),
            _ => {}
        }
    }

    fn added(&mut self, event: &LtEvent) {
        let id = event.id;
        if event.code == 0 {
            if let Some(known) = self.by_number(id) {
                known.stage = Stage::Running;
            } else if self.lookups.iter().any(|l| l.id == id) {
                self.lookup_added(id);
            } else if let Ok(lt) = self.lt() {
                // Given up before libtorrent had it.
                let _ = lt.remove(id);
            }
        } else if let Some(known) = self.by_number(id) {
            known.stage = Stage::Refused;
            known.trouble = Some(event.text.clone());
        } else if let Some(key) = self.lookups.iter().find(|l| l.id == id).map(|l| l.key) {
            self.looked(key, &Err(event.text.clone()));
        }
    }

    fn checked(&mut self, id: u32) {
        let lt = self.lt();
        let Some(known) = self.by_number(id) else { return };
        // A check that is still to come makes this one worthless.
        known.checked = known.turn != Turn::Recheck;
        known.reads_all = false;
        known.dirty = true;
        known.reconciled = None;
        if known.turn == Turn::Go {
            known.turn = Turn::None;
            known.stage = if known.paused_at.is_some() {
                Stage::Paused
            } else {
                let _ = lt.map(|lt| lt.resume_torrent(id));
                Stage::Running
            };
        }
        if known.stage == Stage::Running && known.checked {
            self.hurry();
        }
    }

    /// libtorrent only stops downloading over some errors and says nothing of it later, so the torrent is stopped here.
    fn broke(&mut self, event: &LtEvent) {
        let lt = self.lt();
        let Some(known) = self.by_number(event.id) else { return };
        let name = event.more.rsplit(['/', '\\']).next().filter(|n| !n.is_empty());
        let text = name.map_or_else(|| event.text.clone(), |n| format!("{n}: {}", event.text));
        known.trouble.get_or_insert(text);
        known.stage = Stage::Paused;
        let _ = lt.map(|lt| lt.pause_torrent(event.id));
    }

    fn state(&mut self, mut state: LtState) {
        self.lookup_state(&state);
        let lt = self.lt();
        let android = self.config.android;
        let usual = self.config.peer_limit;
        let Some(known) = self.by_number(state.id) else { return };
        if state.map_len > 0 {
            let map: Arc<[u8]> = std::mem::take(&mut state.map).into();
            let fill = crate::pieces::buckets(BitSlice::<u8, Msb0>::from_slice(&map), state.map_len, BUCKETS);
            known.buckets = Some((state.pieces, fill.into()));
            for ask in &mut known.asks {
                if let Ask::Pieces { map: waits, .. } = ask {
                    waits.get_or_insert_with(|| (Arc::clone(&map), state.map_len));
                }
            }
            known.answer_pieces();
        }
        known.dirty |= known.state.pieces != state.pieces || known.state.downloaded != state.downloaded;
        known.reads_all |= !known.checked && state.state == CHECKING_FILES;
        known.counts.take(&state);
        known.state = state;
        let Ok(lt) = lt else { return };

        // Addresses that don't answer take none of the places for peers. Fewer places close connections, so that waits
        // until there are really too many peers.
        let places = i32::from(if known.terms.peer_limit == 0 {
            usual
        } else {
            known.terms.peer_limit
        });
        let trying = known.state.connections - known.state.peers;
        let most = (places + trying.max(0)).min(with_tries(places, android));
        if (most > known.connections || most < known.connections && known.state.peers >= places)
            && lt.set_connections(known.id, most).is_ok()
        {
            known.connections = most;
        }
        let pieces = known.state.pieces;
        if known.checked && known.reconciled != Some(pieces) && known.asked_files.back() != Some(&pieces) {
            known.ask_files(&lt);
        }
    }

    fn files(&mut self, list: LtFiles) {
        let Some(key) = self.by_id.get(&list.id).copied() else {
            return;
        };
        let Some(known) = self.torrents.get_mut(&key) else {
            return;
        };
        let asked = known.asked_files.pop_front();
        known.files = list.bytes.into_iter().map(count).collect();
        if known.checked {
            self.mail.registry.reconcile(&key, &known.files, &known.shape.sizes);
            known.reconciled = asked;
        }
    }

    fn parts(&mut self, list: LtParts) {
        let Some(known) = self.by_number(list.id) else { return };
        let arriving: Arc<[u32]> = list.parts.iter().map(|p| p.piece).collect();
        known.parts = list.parts;
        for ask in &mut known.asks {
            if let Ask::Pieces { arriving: waits, .. } = ask {
                waits.get_or_insert_with(|| Arc::clone(&arriving));
            }
        }
        known.answer_pieces();
    }

    fn resume_data(&mut self, resume: LtResume) {
        if !resume.info.is_empty() && self.lookups.iter().any(|l| l.id == resume.id) {
            self.described(resume.id, &resume.info);
            return;
        }
        let memory = self.memory();
        let Some(key) = self.by_id.get(&resume.id).copied() else {
            return;
        };
        let Some(known) = self.torrents.get_mut(&key) else {
            return;
        };
        known.saving = false;
        known.saved_at = tokio::time::Instant::now();
        // Nothing is told of a torrent without any piece, and only a part of one that is being checked.
        if !known.checked || resume.pieces != known.shape.pieces {
            known.dirty = false;
            return;
        }
        let now = Remembered {
            have: resume.have,
            unfinished: resume
                .unfinished
                .into_iter()
                .map(|u| Unfinished {
                    piece: u.piece,
                    blocks: u.blocks,
                    count: u.count,
                })
                .collect(),
        };
        known.dirty = memory.write(&key, &now).is_err();
    }

    fn counters(&self, counters: &[i64]) {
        let Some(open) = &self.open else { return };
        let of = |i: usize| counters.get(i).copied().unwrap_or(0);
        let nodes = usize::try_from(of(open.dht_nodes)).unwrap_or(0);
        let incoming = of(open.incoming) > 0;
        self.mail.status.send_if_modified(|s| {
            let seen = s.incoming_seen || incoming;
            let changed = (s.dht_nodes, s.incoming_seen) != (nodes, seen);
            (s.dht_nodes, s.incoming_seen) = (nodes, seen);
            changed
        });
    }

    /// Some of what libtorrent said was lost, so everything that waits for an answer is asked again.
    fn ask_anew(&mut self) {
        let Ok(lt) = self.lt() else { return };
        for known in self.torrents.values_mut() {
            known.saving = false;
            known.asked_files.clear();
            let _ = lt.post_map(known.id);
            for ask in &known.asks {
                let _ = match ask {
                    Ask::Pieces { .. } => lt.post_parts(known.id),
                    Ask::Peers(_) => lt.post_peers(known.id),
                    Ask::Availability(_) => lt.post_availability(known.id),
                };
            }
        }
    }

    /// Tells libtorrent of peers.
    pub(super) fn connect(&self, id: u32, peers: &[SocketAddr], private: bool) {
        /// libtorrent's `peer_info::tracker` and `peer_info::resume_data`.
        const TRACKER: u8 = 1;
        const KNOWN: u8 = 16;
        let Ok(lt) = self.lt() else { return };
        if peers.is_empty() {
            return;
        }
        let peers: Vec<_> = peers.iter().map(|p| saganak_lt::LtEndpoint::of(*p)).collect();
        let _ = lt.connect_peers(id, &peers, if private { KNOWN } else { TRACKER });
    }
}
