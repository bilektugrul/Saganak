//! Today's engine, with the settings the app gives it.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{RelPath, TorrentFiles};
use saganak_torrent::command::{AddSpec, Command};
use saganak_torrent::config::{NetFacts, config_from};
use saganak_torrent::meta::{self, ReadLimits};
use saganak_torrent::storage::{HandleBudget, Parts, PathBackend, StorageRegistry, TorrentPlacement};
use saganak_torrent::{EngineHandle, LeaseKind};

use crate::{Plan, Row, Rows};

fn spec(path: &str, peers: &[String], plan: &Plan, number: usize) -> AddSpec {
    let bytes = std::fs::read(path).expect("a torrent");
    let meta = meta::read(&bytes, &ReadLimits::default()).expect("a good torrent");
    let wanted = BTreeSet::from([0]);
    let root = if plan.torrents.len() == 1 {
        Path::new(&plan.out).join("data")
    } else {
        Path::new(&plan.out).join("data").join(number.to_string())
    };
    AddSpec {
        key: meta.hash.v1.expect("a v1 torrent"),
        bytes: Arc::new(bytes),
        placement: TorrentPlacement {
            backend: Arc::new(PathBackend::new(&root)),
            paths: vec![Some(RelPath::from_parts(&["content"]))],
            wanted: Arc::new(RwLock::new(wanted.clone())),
            files: Arc::new(Mutex::new(TorrentFiles::default())),
            own: BTreeSet::new(),
            parts: Parts::new(Path::new(&plan.out).join("parts")),
            part_ext: false,
            use_existing: plan.present,
            preallocate: false,
        },
        wanted,
        open: None,
        priorities: Vec::new(),
        order: saganak_domain::torrent::PieceOrder::Default,
        paused: false,
        peers: peers.iter().map(|p| p.parse().expect("an address")).collect(),
        down_bps: None,
        up_bps: None,
        peer_limit: 0,
    }
}

pub async fn run(plan: &Plan, rows: &str) {
    let settings = Settings {
        torrent_max_peers_per_torrent: 200,
        torrent_lan_peers: true,
        torrent_dht: false,
        torrent_lsd: false,
        ..Settings::default()
    };
    let facts = NetFacts {
        firewall_answered: true,
        ..NetFacts::default()
    };
    let state = Path::new(&plan.out).join("state");
    let engine = EngineHandle::spawn(
        config_from(&settings, &facts, &state),
        StorageRegistry::new(HandleBudget::new(64)),
    );
    let _lease = engine.lease(LeaseKind::Create(1));
    let mut snapshots = engine.snapshots();
    let mut rows = Rows::new(rows);
    for (number, (path, peers)) in plan.torrents.iter().enumerate() {
        let spec = spec(path, peers, plan, number);
        engine
            .call(|reply| Command::Add(Box::new(spec), reply))
            .await
            .expect("the torrent is added");
    }
    loop {
        let (row, finished) = {
            let all = snapshots.borrow_and_update();
            let row = all.values().fold(Row::default(), |sum, t| Row {
                have: sum.have + t.have,
                down_bps: sum.down_bps + t.down_bps,
                connected: sum.connected + t.peers.connected,
                connecting: sum.connecting + t.peers.connecting,
            });
            (
                row,
                all.len() == plan.torrents.len() && all.values().all(|t| t.finished),
            )
        };
        rows.add(&row);
        if rows.age().as_secs() >= plan.seconds || finished && !plan.stays {
            break;
        }
        let _ = tokio::time::timeout(Rows::LONGEST, snapshots.changed()).await;
    }
    rows.write();
    // Nothing after the measurement matters.
    std::process::exit(0);
}
