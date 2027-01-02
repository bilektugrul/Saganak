//! The way to the engine: commands go to an actor on a thread and runtime of its own.

use std::sync::Arc;

use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::TorrentError;
use crate::command::Command;
use crate::config::EngineConfig;
use crate::lease::{Lease, LeaseKind, Leases};
#[cfg(feature = "libtorrent")]
use crate::lt::Actor;
use crate::pauses::PendingPauses;
#[cfg(feature = "librqbit")]
use crate::rqbit::Actor;
use crate::snapshot::Snapshots;
use crate::status::{EngineEvent, EngineStatus, HashKey};
use crate::storage::StorageRegistry;

#[derive(Clone)]
pub struct EngineHandle {
    tx: mpsc::Sender<Command>,
    pauses: Arc<PendingPauses>,
    leases: Arc<Leases>,
    status: watch::Receiver<EngineStatus>,
    events: broadcast::Sender<EngineEvent>,
    snapshots: watch::Receiver<Arc<Snapshots>>,
    pub registry: Arc<StorageRegistry>,
}

impl EngineHandle {
    /// Starts the actor on a thread and runtime of its own; the engine itself starts with the first lease.
    pub fn spawn(config: EngineConfig, registry: Arc<StorageRegistry>) -> Self {
        let (tx, rx) = mpsc::channel(64);
        let pauses = Arc::new(PendingPauses::default());
        let leases = Arc::new(Leases::default());
        let (status_tx, status) = watch::channel(EngineStatus::default());
        let (events, _) = broadcast::channel(256);
        let (snapshots_tx, snapshots) = watch::channel(Arc::new(Snapshots::new()));
        let mail = Mailbox {
            config,
            registry: Arc::clone(&registry),
            rx,
            pauses: Arc::clone(&pauses),
            leases: Arc::clone(&leases),
            status: status_tx,
            events: events.clone(),
            snapshots: snapshots_tx,
        };
        let workers = mail.config.workers.max(1);
        let spawned = std::thread::Builder::new()
            .name("torrent-engine".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(workers)
                    .thread_name("torrent")
                    .enable_all()
                    .build();
                if let Ok(runtime) = runtime {
                    runtime.block_on(Actor::new(mail).run());
                }
            });
        drop(spawned);
        Self {
            tx,
            pauses,
            leases,
            status,
            events,
            snapshots,
            registry,
        }
    }

    pub fn snapshots(&self) -> watch::Receiver<Arc<Snapshots>> {
        self.snapshots.clone()
    }

    /// # Errors
    /// The engine is gone, or the command failed.
    pub async fn call<T>(
        &self,
        make: impl FnOnce(oneshot::Sender<Result<T, TorrentError>>) -> Command,
    ) -> Result<T, TorrentError> {
        let (reply, answer) = oneshot::channel();
        self.tx.send(make(reply)).await.map_err(|_| TorrentError::Cancelled)?;
        answer.await.map_err(|_| TorrentError::Cancelled)?
    }

    /// For commands without an answer.
    pub async fn send(&self, command: Command) {
        let _ = self.tx.send(command).await;
    }

    /// Never waits and is never lost, so it is safe from `Drop`.
    pub fn pause_now(&self, key: HashKey) {
        self.pauses.push(key);
    }

    pub fn lease(&self, why: LeaseKind) -> Lease {
        Lease::new(why, Arc::clone(&self.leases))
    }

    pub fn status(&self) -> watch::Receiver<EngineStatus> {
        self.status.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }
}

/// What an engine is started with and answers through.
pub(crate) struct Mailbox {
    pub config: EngineConfig,
    pub registry: Arc<StorageRegistry>,
    pub rx: mpsc::Receiver<Command>,
    pub pauses: Arc<PendingPauses>,
    pub leases: Arc<Leases>,
    pub status: watch::Sender<EngineStatus>,
    pub events: broadcast::Sender<EngineEvent>,
    pub snapshots: watch::Sender<Arc<Snapshots>>,
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr, TcpListener};
    use std::path::Path;
    use std::time::Duration;

    use saganak_domain::settings::Settings;
    use tokio::time::Instant;

    use super::*;
    use crate::command::Reconfigured;
    use crate::config::{NetFacts, config_from};
    use crate::status::StartError;

    fn test_config(dir: &Path) -> EngineConfig {
        let facts = NetFacts {
            test: true,
            ..NetFacts::default()
        };
        config_from(&Settings::default(), &facts, dir)
    }

    fn spawn(config: EngineConfig) -> EngineHandle {
        EngineHandle::spawn(config, StorageRegistry::new(crate::storage::HandleBudget::new(8)))
    }

    async fn wait_for(handle: &EngineHandle, what: impl Fn(&EngineStatus) -> bool) -> EngineStatus {
        let mut status = handle.status();
        let Ok(found) = tokio::time::timeout(Duration::from_secs(20), status.wait_for(|s| what(s))).await else {
            panic!("in time: {:?}", *handle.status().borrow());
        };
        found.expect("engine alive").clone()
    }

    #[tokio::test]
    async fn starts_with_a_lease_and_stops_when_idle() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let engine = spawn(test_config(dir.path()));
        let mut events = engine.subscribe();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!engine.status().borrow().running, "no lease, no engine");
        let lease = engine.lease(LeaseKind::Lookup(1));
        let status = wait_for(&engine, |s| s.running).await;
        let addr = status.listen.expect("listening");
        assert!(TcpListener::bind(addr).is_err(), "the port is taken by the engine");
        assert_eq!(events.recv().await.unwrap(), EngineEvent::Started);
        assert!(dir.path().join("torrent/session/session.json").exists());
        drop(lease);
        wait_for(&engine, |s| !s.running).await;
        assert_eq!(events.recv().await.unwrap(), EngineEvent::Stopped);
    }

    #[tokio::test]
    async fn a_busy_port_is_reported() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let held = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let config = EngineConfig {
            listen: Some(SocketAddr::from((Ipv4Addr::LOCALHOST, port))),
            ..test_config(dir.path())
        };
        let engine = spawn(config);
        let _lease = engine.lease(LeaseKind::Lookup(1));
        let status = wait_for(&engine, |s| s.start_error.is_some()).await;
        assert_eq!(status.start_error, Some(StartError::PortBusy(port)));
        assert!(!status.running);
    }

    #[tokio::test]
    async fn commands_and_pauses_are_never_lost() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let config = test_config(dir.path());
        let engine = spawn(config.clone());
        let lease = engine.lease(LeaseKind::Lookup(1));
        wait_for(&engine, |s| s.running).await;
        for i in 0..1_000_u32 {
            let mut key = [0; 20];
            key[..4].copy_from_slice(&i.to_le_bytes());
            engine.pause_now(key);
        }
        let fewer = EngineConfig {
            peer_limit: 3,
            ..config.clone()
        };
        let quiet = EngineConfig {
            max_checking: 3,
            ..fewer.clone()
        };
        for (next, expected) in [
            (&fewer, Reconfigured::Followed),
            (&quiet, Reconfigured::WhenIdle),
            (&fewer, Reconfigured::Unchanged),
            (&quiet, Reconfigured::WhenIdle),
        ] {
            let answer = engine
                .call(|r| Command::Reconfigure(Box::new(next.clone()), r))
                .await
                .unwrap();
            assert_eq!(answer, expected);
            let pending = engine.status().borrow().pending_reconfigure;
            assert_eq!(pending, expected == Reconfigured::WhenIdle);
        }
        assert!(engine.pauses.is_empty());
        let loud = EngineConfig { lsd: true, ..config };
        let answer = engine.call(|r| Command::Reconfigure(Box::new(loud), r)).await.unwrap();
        assert_eq!(answer, Reconfigured::Restarted);
        wait_for(&engine, |s| s.running && !s.pending_reconfigure).await;
        engine.call(Command::Stop).await.unwrap();
        drop(lease);
        wait_for(&engine, |s| !s.running).await;
    }

    #[tokio::test]
    async fn a_stopped_engine_leaves_its_port_even_while_a_lease_is_held() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let engine = spawn(test_config(dir.path()));
        let mut events = engine.subscribe();
        let _lease = engine.lease(LeaseKind::Lookup(1));
        wait_for(&engine, |s| s.running).await;
        engine.call(Command::Stop).await.unwrap();
        let _another = engine.lease(LeaseKind::Lookup(2));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!engine.status().borrow().running);
        assert_eq!(events.recv().await.unwrap(), EngineEvent::Started);
        assert_eq!(events.recv().await.unwrap(), EngineEvent::Stopped);
        assert!(events.try_recv().is_err(), "it doesn't start again");
    }

    #[tokio::test]
    async fn the_app_runtime_is_never_blocked() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let engine = spawn(test_config(dir.path()));
        let _lease = engine.lease(LeaseKind::Lookup(1));
        let ticks = tokio::spawn(async {
            let mut late = Duration::ZERO;
            for _ in 0..50 {
                let at = Instant::now();
                tokio::time::sleep(Duration::from_millis(10)).await;
                late = late.max(at.elapsed().saturating_sub(Duration::from_millis(10)));
            }
            late
        });
        wait_for(&engine, |s| s.running).await;
        let late = ticks.await.unwrap();
        assert!(late < Duration::from_millis(500), "{late:?}");
    }
}
