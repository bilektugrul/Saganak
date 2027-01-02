//! What is worked out without a session.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{Encryption, PeerProtocol, PieceOrder};
use saganak_lt::{LtPart, LtState};

use super::convert::{by_file, edges, levels};
use super::known::{Counts, Known, Shape, Stage, Turn, Wish};
use super::settings::{Plan, dialling, plan, settings, with_tries};
use super::snapshot;
use crate::change::Terms;
use crate::config::{BoundDevice, EngineConfig, NetFacts, config_from};
use crate::snapshot::{Detail, EngineTorrentState};

const MIB: u64 = 1 << 20;

fn config(facts: &NetFacts) -> EngineConfig {
    config_from(&Settings::default(), facts, Path::new("data"))
}

fn usual() -> EngineConfig {
    config(&NetFacts {
        port: Some(30_000),
        firewall_answered: true,
        ..NetFacts::default()
    })
}

/// libtorrent throws at a name it doesn't know, and then there is no engine.
#[test]
fn libtorrent_knows_every_name() {
    for android in [false, true] {
        let c = config(&NetFacts {
            android,
            ..NetFacts::default()
        });
        let mut all = settings(&c, (0, 0), &[b'a'; 20]);
        let how = dialling(&c, true);
        all.ints.extend(how.ints);
        all.bools.extend(how.bools);
        let names = all.ints.iter().map(|s| &s.name);
        let names = names.chain(all.bools.iter().map(|s| &s.name));
        for name in names.chain(all.texts.iter().map(|s| &s.name)) {
            assert!(saganak_lt::has_setting(name), "{name}");
        }
    }
    for name in ["net.has_incoming_connections", "dht.dht_nodes"] {
        assert!(saganak_lt::metric(name) >= 0, "{name}");
    }
}

#[test]
fn a_start_tries_many_addresses_over_tcp_first() {
    let over_utp = |c: &EngineConfig, hurry| {
        let how = dialling(c, hurry);
        let utp = how.bools.iter().find(|b| b.name == "enable_outgoing_utp");
        (how.ints[0].value, utp.is_some_and(|b| b.value))
    };
    let mut c = usual();
    assert_eq!(over_utp(&c, true), (200, false));
    assert_eq!(over_utp(&c, false), (30, true));
    c.protocol = PeerProtocol::Utp;
    assert!(over_utp(&c, true).1, "there is no TCP to wait for");
    c.protocol = PeerProtocol::TcpAndUtp;
    c.proxy = Some("socks5://127.0.0.1:1".into());
    assert!(!over_utp(&c, false).1);
}

#[test]
fn a_small_limit_gets_few_places_to_try() {
    assert_eq!(with_tries(200, false), 350);
    assert_eq!(with_tries(100, true), 160);
    assert_eq!(with_tries(1, false), 3);
}

#[test]
fn a_change_takes_no_more_than_it_has_to() {
    let old = usual();
    let changed = |change: &dyn Fn(&mut EngineConfig)| {
        let mut new = old.clone();
        change(&mut new);
        plan(&old, &new)
    };
    assert_eq!(changed(&|_| {}), Plan::Same);
    assert_eq!(changed(&|c| c.encryption = Encryption::Require), Plan::Live);
    assert_eq!(changed(&|c| c.peer_limit += 1), Plan::Live);
    assert_eq!(changed(&|c| c.listen = None), Plan::Sockets);
    assert_eq!(
        changed(&|c| c.listen = Some(SocketAddr::from(([0, 0, 0, 0], 30_001)))),
        Plan::Sockets
    );
    assert_eq!(changed(&|c| c.protocol = PeerProtocol::Utp), Plan::Sockets);
    assert_eq!(
        changed(&|c| c.proxy = Some("socks5://127.0.0.1:1".into())),
        Plan::Sockets
    );
    let device = || BoundDevice {
        name: "tun0".into(),
        index: 7,
    };
    assert_eq!(changed(&|c| c.bind_device = Some(device())), Plan::Sockets);
    assert_eq!(changed(&|c| c.peer_id_prefix.clear()), Plan::Reopen);
}

/// Three files, the middle one empty, in four pieces of 1 MiB.
fn shape() -> Shape {
    Shape {
        sizes: vec![5 * MIB / 2, 0, 3 * MIB / 2],
        total: 4 * MIB,
        pieces: 4,
        piece_len: 1 << 20,
        private: false,
    }
}

fn part(piece: u32, bytes: u32) -> LtPart {
    LtPart {
        piece,
        bytes,
        ..LtPart::default()
    }
}

#[test]
fn files_become_levels_and_pieces() {
    let levels = levels(3, &BTreeSet::from([0, 2, 9]), &[7]);
    assert_eq!(levels, [7, 0, 4]);
    assert_eq!(edges(&shape(), &levels), [0, 2, 3]);
    assert_eq!(edges(&shape(), &[0, 4, 4]), [2, 3]);
}

#[test]
fn a_piece_counts_for_the_files_it_is_in() {
    let parts = [part(0, 1000), part(2, 800_000)];
    assert_eq!(by_file(&shape(), &parts), [1000 + MIB / 2, 0, 800_000 - MIB / 2]);
}

#[test]
fn traffic_is_counted_over_a_pause() {
    let state = |downloaded, failed, redundant| LtState {
        uploaded: 7,
        downloaded,
        failed,
        redundant,
        ..LtState::default()
    };
    let mut counts = Counts::default();
    counts.take(&state(1000, 10, 20));
    assert_eq!((counts.downloaded(), counts.uploaded()), ((1000, 970), 7));
    counts.take(&state(1000, 10, 20));
    assert_eq!(counts.downloaded(), (1000, 970), "the same again changes nothing");
    counts.take(&state(500, 0, 5));
    assert_eq!((counts.downloaded(), counts.uploaded()), ((1500, 1465), 7));
    counts.restart();
    assert_eq!(counts.downloaded(), (0, 0));
    counts.take(&state(600, 0, 15));
    assert_eq!(counts.downloaded(), (100, 90));
}

fn known() -> Known {
    let wish = Wish {
        terms: Terms {
            bytes: Arc::default(),
            peers: Vec::new(),
            down_bps: None,
            up_bps: None,
            peer_limit: 0,
        },
        levels: vec![4, 0, 4],
        order: PieceOrder::Default,
        paused: false,
    };
    let mut known = Known::new(1, wish, Arc::new(shape()), 0, 50);
    known.stage = Stage::Running;
    known.checked = true;
    known.reconciled = Some(1);
    known.parts = vec![part(2, 800_000)];
    known.files = vec![2 * MIB, 0, 0].into();
    known.detail = Detail::Files;
    known.state = LtState {
        pieces: 2,
        wanted: 4 << 20,
        wanted_done: 2 << 20,
        finished: true,
        peers: 3,
        connections: 5,
        ..LtState::default()
    };
    known
}

#[test]
fn the_app_sees_what_libtorrent_says() {
    let mut known = known();
    let seen = snapshot::of(&mut known, None);
    assert_eq!(seen.state, EngineTorrentState::Live);
    assert_eq!((seen.have, seen.selected, seen.total), (2 * MIB, 4 * MIB, 4 * MIB));
    assert_eq!((seen.arriving, seen.unfinished), (800_000, 800_000));
    assert_eq!((seen.peers.connected, seen.peers.connecting), (3, 2));
    assert_eq!(
        seen.file_progress.as_deref(),
        Some([5 * MIB / 2 - 1, 0, 800_000 - MIB / 2].as_slice()),
        "a file with a piece under way doesn't look complete"
    );
    assert!(!seen.finished, "its last files have no names yet");
    known.reconciled = Some(2);
    assert!(snapshot::of(&mut known, None).finished);

    known.turn = Turn::Go;
    assert_eq!(snapshot::of(&mut known, None).state, EngineTorrentState::Initializing);
    known.trouble = Some("no room".into());
    assert_eq!(
        snapshot::of(&mut known, None).state,
        EngineTorrentState::Error("no room".into())
    );
}

#[test]
fn a_short_check_after_coming_back_is_not_shown() {
    let mut known = known();
    let before = snapshot::of(&mut known, None);
    known.checked = false;
    known.state = LtState::default();
    assert_eq!(snapshot::of(&mut known, Some(&before)), before);
    known.reads_all = true;
    assert_eq!(
        snapshot::of(&mut known, Some(&before)).state,
        EngineTorrentState::Initializing
    );
}
