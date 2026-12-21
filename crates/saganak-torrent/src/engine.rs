//! The engine actor: owns the librqbit session on the engine's own runtime and starts and stops it as needed.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use librqbit::Session;
use librqbit::api::TorrentIdOrHash;
use librqbit::storage::BoxStorageFactory;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::TorrentError;
use crate::command::{Command, Reconfigured};
use crate::config::{ConfigChange, EngineConfig, classify};
use crate::lease::{Lease, LeaseKind, Leases};
use crate::pauses::PendingPauses;
use crate::status::{EngineEvent, EngineStatus, HashKey, StartError};

#[derive(Clone)]
pub struct EngineHandle {
    tx: mpsc::Sender<Command>,
    pauses: Arc<PendingPauses>,
    leases: Arc<Leases>,
    status: watch::Receiver<EngineStatus>,
    events: broadcast::Sender<EngineEvent>,
}

impl EngineHandle {
    /// Starts the actor on a thread and runtime of its own; the engine itself starts with the first lease.
    pub fn spawn(config: EngineConfig, factory: BoxStorageFactory) -> Self {
        let (tx, rx) = mpsc::channel(64);
        let pauses = Arc::new(PendingPauses::default());
        let leases = Arc::new(Leases::default());
        let (status_tx, status) = watch::channel(EngineStatus::default());
        let (events, _) = broadcast::channel(256);
        let actor = Actor {
            config,
            pending: None,
            factory,
            session: None,
            rx,
            pauses: Arc::clone(&pauses),
            leases: Arc::clone(&leases),
            status: status_tx,
            events: events.clone(),
            idle_since: None,
        };
        let workers = actor.config.workers.max(1);
        let spawned = std::thread::Builder::new()
            .name("torrent-engine".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(workers)
                    .thread_name("torrent")
                    .enable_all()
                    .build();
                if let Ok(runtime) = runtime {
                    runtime.block_on(actor.run());
                }
            });
        drop(spawned);
        Self {
            tx,
            pauses,
            leases,
            status,
            events,
        }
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

struct Actor {
    config: EngineConfig,
    /// A change that waits for the engine to be idle.
    pending: Option<EngineConfig>,
    factory: BoxStorageFactory,
    session: Option<Arc<Session>>,
    rx: mpsc::Receiver<Command>,
    pauses: Arc<PendingPauses>,
    leases: Arc<Leases>,
    status: watch::Sender<EngineStatus>,
    events: broadcast::Sender<EngineEvent>,
    idle_since: Option<Instant>,
}

impl Actor {
    async fn run(mut self) {
        loop {
            self.apply_pauses().await;
            if self.session.is_none() && self.leases.held() > 0 && self.status.borrow().start_error.is_none() {
                self.start().await;
            }
            let deadline = self.idle_deadline();
            tokio::select! {
                biased;
                () = self.pauses.wake.notified() => {}
                () = self.leases.changed.notified() => self.leases_changed(),
                command = self.rx.recv() => match command {
                    Some(command) => self.handle(command).await,
                    None => break,
                },
                () = sleep_until(deadline), if deadline.is_some() => self.stop().await,
            }
        }
        self.stop().await;
    }

    fn idle_deadline(&self) -> Option<Instant> {
        let since = self.idle_since?;
        (self.session.is_some() && self.config.idle != Duration::MAX).then(|| since + self.config.idle)
    }

    fn leases_changed(&mut self) {
        if self.leases.held() == 0 {
            self.idle_since.get_or_insert_with(Instant::now);
        } else {
            self.idle_since = None;
            if self.session.is_none() {
                self.status.send_modify(|s| s.start_error = None);
            }
        }
    }

    async fn handle(&mut self, command: Command) {
        match command {
            Command::Reconfigure(config, reply) => {
                let done = self.reconfigure(*config).await;
                let _ = reply.send(Ok(done));
            }
            Command::Stop(reply) => {
                self.stop().await;
                let _ = reply.send(Ok(()));
            }
        }
    }

    async fn apply_pauses(&mut self) {
        let keys = self.pauses.take();
        let Some(session) = &self.session else { return };
        for key in keys {
            if let Some(handle) = session.get(TorrentIdOrHash::Hash(librqbit::dht::Id20::new(key))) {
                let _ = session.pause(&handle).await;
            }
        }
    }

    async fn reconfigure(&mut self, config: EngineConfig) -> Reconfigured {
        match classify(&self.config, &config) {
            ConfigChange::Unchanged => Reconfigured::Unchanged,
            ConfigChange::RestartNow => {
                let was_running = self.session.is_some();
                self.stop().await;
                self.config = config;
                self.pending = None;
                self.status.send_modify(|s| s.pending_reconfigure = false);
                if was_running {
                    self.start().await;
                }
                Reconfigured::Restarted
            }
            ConfigChange::WhenIdle if self.session.is_none() => {
                self.config = config;
                Reconfigured::Restarted
            }
            ConfigChange::WhenIdle => {
                self.pending = Some(config);
                self.status.send_modify(|s| s.pending_reconfigure = true);
                Reconfigured::WhenIdle
            }
        }
    }

    async fn start(&mut self) {
        match self.try_start().await {
            Ok(session) => {
                let listen = session.listen_addr();
                let utp = listen.is_some() && self.config.protocol != saganak_domain::torrent::PeerProtocol::Tcp;
                self.session = Some(session);
                self.idle_since = (self.leases.held() == 0).then(Instant::now);
                self.status.send_modify(|s| {
                    s.running = true;
                    s.listen = listen;
                    s.utp = utp;
                    s.start_error = None;
                });
                let _ = self.events.send(EngineEvent::Started);
            }
            Err(error) => self.status.send_modify(|s| s.start_error = Some(error)),
        }
    }

    async fn try_start(&self) -> Result<Arc<Session>, StartError> {
        let dir = self.config.data_dir.join("torrent");
        prepare(&dir, &self.config.blocklist).map_err(|e| StartError::Other(e.to_string()))?;
        if let Some(addr) = self.config.listen
            && addr.port() != 0
            && !crate::ports::port_free(addr.port(), self.config.ipv4_only)
        {
            return Err(StartError::PortBusy(addr.port()));
        }
        #[cfg(unix)]
        let _ = librqbit::try_increase_nofile_limit();
        let open = || {
            let options = crate::session_options(&self.config, self.factory.clone_box());
            Session::new_with_opts(dir.join("unused"), options)
        };
        match open().await {
            Ok(session) => Ok(session),
            Err(first) if self.config.dht => {
                let file = dir.join("dht.json");
                if std::fs::rename(&file, file.with_extension("json.bad")).is_err() {
                    return Err(StartError::Dht(format!("{first:#}")));
                }
                open().await.map_err(|e| StartError::Dht(format!("{e:#}")))
            }
            Err(e) => {
                let text = format!("{e:#}");
                Err(if text.contains("blocklist") {
                    StartError::Blocklist(text)
                } else {
                    StartError::Other(text)
                })
            }
        }
    }

    async fn stop(&mut self) {
        let Some(session) = self.session.take() else { return };
        let handles: Vec<_> = session.with_torrents(|torrents| torrents.map(|(_, h)| Arc::clone(h)).collect());
        for handle in &handles {
            let _ = session.pause(handle).await;
        }
        session.stop().await;
        if !handles.is_empty() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        drop(session);
        if let Some(config) = self.pending.take() {
            self.config = config;
        }
        self.idle_since = None;
        self.status.send_modify(|s| {
            s.running = false;
            s.listen = None;
            s.pending_reconfigure = false;
        });
        let _ = self.events.send(EngineEvent::Stopped);
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    if let Some(at) = deadline {
        tokio::time::sleep_until(at).await;
    }
}

/// The engine always starts with an empty torrent list, the app adds its torrents back itself; and with a
/// blocklist file, even an empty one.
fn prepare(dir: &Path, blocklist: &Path) -> std::io::Result<()> {
    let session = dir.join("session");
    std::fs::create_dir_all(&session)?;
    std::fs::write(session.join("session.json"), br#"{"torrents":{}}"#)?;
    if std::fs::metadata(blocklist).map_or(true, |m| m.len() == 0) {
        if let Some(parent) = blocklist.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(blocklist, crate::blocklist::EMPTY)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr, TcpListener};

    use librqbit::storage::StorageFactoryExt as _;
    use librqbit::storage::filesystem::FilesystemStorageFactory;
    use saganak_domain::settings::Settings;

    use super::*;
    use crate::config::{NetFacts, config_from};

    fn test_config(dir: &Path) -> EngineConfig {
        let facts = NetFacts {
            test: true,
            ..NetFacts::default()
        };
        config_from(&Settings::default(), &facts, dir)
    }

    fn spawn(config: EngineConfig) -> EngineHandle {
        EngineHandle::spawn(config, FilesystemStorageFactory::default().boxed())
    }

    async fn wait_for(handle: &EngineHandle, what: impl Fn(&EngineStatus) -> bool) -> EngineStatus {
        let mut status = handle.status();
        let found = tokio::time::timeout(Duration::from_secs(20), status.wait_for(|s| what(s))).await;
        let last = handle.status().borrow().clone();
        found
            .unwrap_or_else(|_| panic!("in time: {last:?}"))
            .expect("engine alive")
            .clone()
    }

    #[tokio::test]
    async fn starts_with_a_lease_and_stops_when_idle() {
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
        let config = test_config(dir.path());
        let engine = spawn(config.clone());
        let lease = engine.lease(LeaseKind::Lookup(1));
        wait_for(&engine, |s| s.running).await;
        for i in 0..1_000_u32 {
            let mut key = [0; 20];
            key[..4].copy_from_slice(&i.to_le_bytes());
            engine.pause_now(key);
        }
        let quiet = EngineConfig {
            peer_limit: 3,
            ..config.clone()
        };
        let answer = engine.call(|r| Command::Reconfigure(Box::new(quiet), r)).await.unwrap();
        assert_eq!(answer, Reconfigured::WhenIdle);
        assert!(engine.status().borrow().pending_reconfigure);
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
    async fn the_app_runtime_is_never_blocked() {
        let dir = tempfile::tempdir().unwrap();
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
        assert!(late < Duration::from_millis(200), "{late:?}");
    }
}
