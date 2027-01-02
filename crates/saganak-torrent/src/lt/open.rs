//! Starting the session, stopping it, and following the settings while it runs.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::torrent::PeerProtocol;
use saganak_lt::{DiskBridge, LtEvent, LtSession, SharedPtr, Waker};
use tokio::sync::{Notify, mpsc};
use tokio::time::Instant;

use super::actor::Actor;
use super::disk::{Pool, Served};
use super::known::Stage;
use super::settings::{self, Plan};
use crate::command::Reconfigured;
use crate::config::EngineConfig;
use crate::snapshot::Snapshots;
use crate::status::{EngineEvent, HashKey, StartError};

const LISTENS_WITHIN: Duration = Duration::from_secs(5);
/// How long another address may take once one couldn't be listened on.
const OTHER_ADDRESS: Duration = Duration::from_millis(500);
const ENDS_WITHIN: Duration = Duration::from_secs(5);

/// A session that runs.
pub(super) struct Open {
    pub lt: SharedPtr<LtSession>,
    pub pool: Arc<Pool>,
    /// Rings when the session has something to say.
    pub bell: Arc<Notify>,
    /// The torrents whose files nobody touches any more.
    pub left: mpsc::UnboundedReceiver<HashKey>,
    /// libtorrent's numbers for the counters read.
    pub incoming: usize,
    pub dht_nodes: usize,
    /// How many threads the disk pool was started with.
    threads: u8,
    pub listening: Option<u16>,
    /// Why an address couldn't be listened on.
    pub deaf: Option<StartError>,
}

fn counter(name: &str) -> usize {
    usize::try_from(saganak_lt::metric(name)).unwrap_or(usize::MAX)
}

/// The engine always starts without torrents, the app adds them back itself.
fn prepare(dir: &Path) -> std::io::Result<()> {
    let session = dir.join("session");
    std::fs::create_dir_all(&session)?;
    std::fs::create_dir_all(dir.join("lt"))?;
    crate::bitv::recover_kept(&session)?;
    // What the engine of 0.9.0 kept and nobody reads any more.
    for old in ["dht.json", "blocklist.p2p", "session/session.json"] {
        let _ = std::fs::remove_file(dir.join(old));
    }
    Ok(())
}

/// Every peer takes a file number there, and macOS gives a program 256.
#[cfg(unix)]
fn allow_more_files() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let now = getrlimit(Resource::Nofile);
    let most = if cfg!(target_os = "macos") { 10_240 } else { 65_536 };
    let wanted = now.maximum.map_or(most, |m| m.min(most));
    if now.current.is_some_and(|c| c < wanted) {
        let _ = setrlimit(
            Resource::Nofile,
            Rlimit {
                current: Some(wanted),
                maximum: now.maximum,
            },
        );
    }
}

/// What a session says it couldn't do with a port.
pub(super) fn why_deaf(event: &LtEvent) -> StartError {
    if std::io::Error::from_raw_os_error(event.code).kind() == std::io::ErrorKind::AddrInUse {
        StartError::PortBusy(event.endpoint.port)
    } else {
        StartError::Other(event.text.clone())
    }
}

impl Actor {
    pub(super) async fn start_if_needed(&mut self) {
        if self.open.is_none() && self.mail.status.borrow().start_error.is_none() {
            self.start().await;
        }
    }

    pub(super) async fn start(&mut self) {
        if self.stopped {
            return;
        }
        if let Err(error) = self.try_start().await {
            self.close().await;
            self.mail.status.send_modify(|s| s.start_error = Some(error));
            return;
        }
        self.idle_since = (self.mail.leases.held() == 0).then(Instant::now);
        self.mail.status.send_modify(|s| {
            s.running = true;
            s.blocked = 0;
            s.start_error = None;
        });
        self.note_sockets();
        let _ = self.mail.events.send(EngineEvent::Started);
    }

    async fn try_start(&mut self) -> Result<(), StartError> {
        let other = |e: &dyn std::fmt::Display| StartError::Other(e.to_string());
        let dir = self.config.data_dir.join("torrent");
        prepare(&dir).map_err(|e| other(&e))?;
        self.port_is_free(None)?;
        #[cfg(unix)]
        allow_more_files();
        let peer_id = settings::peer_id(&self.config.peer_id_prefix);
        let pack = settings::settings(&self.config, self.limits, &peer_id);
        let dht = std::fs::read(dir.join("lt").join("dht.lt")).unwrap_or_default();
        let (told, left) = mpsc::unbounded_channel();
        let most = usize::try_from(settings::most_queued(self.config.android)).unwrap_or(16 << 20);
        let threads = self.config.blocking_permits;
        let pool = Pool::start(Arc::clone(&self.mail.registry), threads.into(), most, told).map_err(|e| other(&e))?;
        let bell = Arc::new(Notify::new());
        let rings = Arc::clone(&bell);
        let served = Served(Arc::clone(&pool));
        let made = tokio::task::spawn_blocking(move || {
            let waker = Waker(Box::new(move || rings.notify_one()));
            saganak_lt::new_session(&pack, &dht, Box::new(DiskBridge(Box::new(served))), Box::new(waker))
        });
        let lt = made.await.map_err(|e| other(&e))?.map_err(|e| other(&e))?;
        self.identity = peer_id;
        self.open = Some(Open {
            lt: lt.clone(),
            pool,
            bell,
            left,
            incoming: counter("net.has_incoming_connections"),
            dht_nodes: counter("dht.dht_nodes"),
            threads,
            listening: None,
            deaf: None,
        });
        self.hurry = None;
        lt.apply(&settings::dialling(&self.config, false))
            .map_err(|e| other(&e))?;
        // It was made resting, so that nobody connects before the block list is there.
        lt.set_filter(&settings::blocked(&self.config)).map_err(|e| other(&e))?;
        lt.resume().map_err(|e| other(&e))?;
        self.listens().await
    }

    /// Waits until the session listens, if it is to. One address is enough.
    async fn listens(&mut self) -> Result<(), StartError> {
        if self.config.listen.is_none() {
            return Ok(());
        }
        let hears = |a: &Self| a.open.as_ref().is_some_and(|o| o.listening.is_some());
        let deaf = |a: &Self| a.open.as_ref().is_none_or(|o| o.deaf.is_some());
        self.until(LISTENS_WITHIN, |a| hears(a) || deaf(a)).await;
        if hears(self) || self.until(OTHER_ADDRESS, hears).await {
            return Ok(());
        }
        let why = self.open.as_mut().and_then(|o| o.deaf.take());
        why.map_or(Ok(()), Err)
    }

    /// libtorrent would share a port with a program that lets it.
    fn port_is_free(&self, before: Option<&EngineConfig>) -> Result<(), StartError> {
        let port = self.config.listen.map_or(0, |a| a.port());
        let held = before.and_then(|c| c.listen).is_some_and(|a| a.port() == port);
        if port == 0 || held || crate::ports::port_free(port, self.config.ipv4_only) {
            Ok(())
        } else {
            Err(StartError::PortBusy(port))
        }
    }

    /// Writes what the app should know of the sockets that are open now.
    pub(super) fn note_sockets(&self) {
        let port = self.open.as_ref().and_then(|o| o.listening);
        let listen = self
            .config
            .listen
            .zip(port)
            .map(|(a, port)| SocketAddr::new(a.ip(), port));
        let utp = self.config.protocol != PeerProtocol::Tcp;
        let peer_id = self.identity;
        self.mail.status.send_modify(|s| {
            s.listen = listen;
            s.utp = listen.is_some() && utp;
            s.peer_id = peer_id;
            s.external_port = None;
            s.external_ip = None;
            s.port_mapped = None;
            s.sockets += 1;
        });
    }

    /// Ends the session after what it knows of its torrents is written.
    pub(super) async fn stop(&mut self) {
        if self.open.is_none() {
            self.torrents.clear();
            self.by_id.clear();
            self.mail.snapshots.send_replace(Arc::new(Snapshots::new()));
            return;
        }
        self.rest_all().await;
        self.close().await;
        self.mail.registry.clear();
        self.idle_since = None;
        self.mail.status.send_modify(|s| {
            s.running = false;
            s.listen = None;
            s.dht_nodes = 0;
            s.pending_reconfigure = false;
        });
        let _ = self.mail.events.send(EngineEvent::Stopped);
    }

    async fn rest_all(&mut self) {
        let Ok(lt) = self.lt() else { return };
        for known in self.torrents.values_mut() {
            if known.stage == Stage::Running && !known.failed() && lt.pause_torrent(known.id).is_ok() {
                known.stage = Stage::Pausing;
                known.dirty = true;
            }
        }
        let rests = |a: &Self| a.torrents.values().all(|k| k.stage != Stage::Pausing);
        self.until(ENDS_WITHIN, rests).await;
        for known in self.torrents.values_mut() {
            known.saving = known.checked && known.dirty && lt.save_resume(known.id, false, false).is_ok();
        }
        self.until(ENDS_WITHIN, |a| a.torrents.values().all(|k| !k.saving))
            .await;
        if self.config.dht {
            let file = self.config.data_dir.join("torrent").join("lt").join("dht.lt");
            let saved = tokio::task::spawn_blocking(move || {
                if let Ok(state) = lt.dht_state() {
                    let _ = super::resume::replace(&file, &state);
                }
            });
            let _ = tokio::time::timeout(ENDS_WITHIN, saved).await;
        }
    }

    /// Lets go of the session; one that doesn't end in time ends behind our back.
    async fn close(&mut self) {
        self.torrents.clear();
        self.by_id.clear();
        self.lookups.clear();
        self.mail.snapshots.send_replace(Arc::new(Snapshots::new()));
        let Some(open) = self.open.take() else { return };
        let lt = open.lt.clone();
        let closing = tokio::task::spawn_blocking(move || {
            let _ = lt.close();
        });
        let _ = tokio::time::timeout(ENDS_WITHIN, closing).await;
    }

    pub(super) async fn reconfigure(&mut self, config: EngineConfig) -> Reconfigured {
        let plan = settings::plan(&self.config, &config);
        if plan == Plan::Same {
            return Reconfigured::Unchanged;
        }
        if self.open.is_none() {
            self.config = config;
            self.mail.status.send_modify(|s| s.start_error = None);
            return Reconfigured::Restarted;
        }
        if plan == Plan::Reopen {
            self.stop().await;
            self.config = config;
            self.start().await;
            return Reconfigured::Restarted;
        }
        let before = std::mem::replace(&mut self.config, config);
        let followed = if plan == Plan::Sockets {
            self.reopen_sockets(&before).await
        } else {
            self.follow(&before)
        };
        if let Err(error) = followed {
            self.stop().await;
            self.mail.status.send_modify(|s| s.start_error = Some(error));
            return Reconfigured::Restarted;
        }
        let later = self
            .open
            .as_ref()
            .is_some_and(|o| o.threads != self.config.blocking_permits);
        self.mail.status.send_modify(|s| s.pending_reconfigure = later);
        Reconfigured::Followed
    }

    fn follow(&self, before: &EngineConfig) -> Result<(), StartError> {
        let Ok(lt) = self.lt() else { return Ok(()) };
        let other = |e: &dyn std::fmt::Display| StartError::Other(e.to_string());
        let now = &self.config;
        if (before.block_local, &before.banned, &before.filter) != (now.block_local, &now.banned, &now.filter) {
            lt.set_filter(&settings::blocked(now)).map_err(|e| other(&e))?;
            self.connect_allowed(before);
        }
        lt.apply(&settings::settings(now, self.limits, &self.identity))
            .and_then(|()| lt.apply(&settings::dialling(now, self.hurry.is_some())))
            .map_err(|e| other(&e))
    }

    /// libtorrent forgot the peers that were blocked, and trackers name them again only much later.
    fn connect_allowed(&self, before: &EngineConfig) {
        let blocks = |c: &EngineConfig| {
            let few = crate::blocklist::build(c.block_local, &c.banned, None);
            let list = c.filter.clone();
            move |ip| few.contains(ip) || list.as_ref().is_some_and(|l| l.contains(ip))
        };
        let (then, now) = (blocks(before), blocks(&self.config));
        for known in self.torrents.values() {
            let peers = known.terms.peers.iter().chain(&known.named).copied();
            let allowed: Vec<_> = peers.filter(|p| then(p.ip()) && !now(p.ip())).collect();
            self.connect(known.id, &allowed, known.shape.private);
        }
    }

    /// Nothing leaves between the old sockets and the new ones.
    async fn reopen_sockets(&mut self, before: &EngineConfig) -> Result<(), StartError> {
        self.port_is_free(Some(before))?;
        let Ok(lt) = self.lt() else { return Ok(()) };
        let other = |e: &dyn std::fmt::Display| StartError::Other(e.to_string());
        lt.pause().and_then(|()| lt.post_updates()).map_err(|e| other(&e))?;
        self.follow(before)?;
        self.listen_anew(&lt).map_err(|e| other(&e))?;
        lt.resume().and_then(|()| lt.post_updates()).map_err(|e| other(&e))?;
        self.listens().await?;
        self.note_sockets();
        Ok(())
    }

    fn listen_anew(&mut self, lt: &LtSession) -> Result<(), saganak_lt::Exception> {
        // What the old sockets had to say is of no use any more.
        self.drain();
        if let Some(open) = &mut self.open {
            (open.listening, open.deaf) = (None, None);
        }
        lt.reopen_network()
    }

    /// The same settings, but the system's addresses changed.
    pub(super) async fn refresh_sockets(&mut self) {
        let Ok(lt) = self.lt() else { return };
        if self.listen_anew(&lt).is_err() {
            return;
        }
        let _ = self.listens().await;
        self.note_sockets();
        for known in self.torrents.values().filter(|k| k.stage == Stage::Running) {
            let _ = lt.dht_announce(known.id);
        }
    }
}
