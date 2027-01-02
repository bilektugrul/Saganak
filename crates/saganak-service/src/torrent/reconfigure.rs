//! Settings changes reach the torrent engine: at once when they change what others learn about the user.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use saganak_domain::download::{DownloadId, Status};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::TorrentProxy;
use saganak_domain::torrent::trackers::announce_address;
use saganak_net::{ClientConfig, HttpClient, ProxyChoice};
use saganak_torrent::announce::{Announcer, Reach, Way};
use saganak_torrent::command::{Command, Reconfigured};
use saganak_torrent::config::{EngineConfig, NetFacts, config_from};
use saganak_torrent::meta::ReadLimits;
use saganak_torrent::{Plan, plan};

use super::machine;
use crate::run::StopReason;
use crate::service::{Inner, client_config};

impl Inner {
    pub(crate) fn torrent_config(&self) -> EngineConfig {
        let settings = self.settings();
        let test = self.platform.loopback_torrents();
        let android = self.platform.name() == "Android";
        let firewall_answered = machine::flag(&self.db, machine::FIREWALL_ASKED);
        // Trying ports out would bring up the Windows firewall's question before the app has asked.
        let proxy = self.torrent_proxy_address();
        let proxied = self.torrents_proxied();
        let listens = !proxied && settings.torrent_incoming && (test || android || firewall_answered || !cfg!(windows));
        let facts = NetFacts {
            port: listens.then(|| self.torrent_port()).flatten(),
            bind_device: self.torrent_device(),
            proxy,
            proxied,
            banned: machine::banned(&self.db),
            no_mapping: !settings.torrent_map_public_networks && self.platform.router().public,
            filter: self.ip_filter(),
            android,
            test,
            firewall_answered,
            doubted: self.torrent.doubted.load(Ordering::Relaxed),
        };
        config_from(&settings, &facts, &self.platform.data_dir())
    }

    /// The kept port. While the engine runs it holds that port itself, so whether it is free isn't tried again.
    fn torrent_port(&self) -> Option<u16> {
        machine::port(&self.db, machine::PORT)
            .filter(|_| self.torrent.engine().is_some())
            .or_else(|| machine::kept_port(&self.db, machine::PORT))
    }

    /// How trackers are asked: with the app's connection settings, but from the same address as peers when torrents
    /// may go around the chosen adapter, and without the proxy when torrents are never to use it.
    pub(crate) fn tracker_config(&self) -> ClientConfig {
        let settings = self.settings();
        let mut base = client_config(&settings, self.platform.as_ref());
        base.device = self.torrent_device().map(|d| d.name);
        if settings.torrent_bind_adapter.is_some() || (settings.torrent_allow_direct && base.device.is_none()) {
            base.local_address = None;
        }
        if settings.torrent_proxy == TorrentProxy::Never {
            base.proxy = ProxyChoice::Direct;
        }
        if cfg!(windows)
            && let Some(device) = base.device.take()
        {
            base.proxy = ProxyChoice::Fixed(self.held_tracker_proxy(device));
        }
        base.check_certificates = settings.torrent_validate_https;
        if settings.torrent_anonymous {
            base.default_user_agent.clear();
        }
        Announcer::client_config(&base, &self.tracker_reach())
    }

    pub(crate) fn tracker_way(&self) -> Way {
        Way {
            reach: self.tracker_reach(),
            device: self.torrent_device().map(|d| d.name),
            udp: !self.udp_trackers_left_out(),
            ipv4_only: self.settings().torrent_ipv4_only,
        }
    }

    pub(super) fn tracker_reach(&self) -> Reach {
        let settings = self.settings();
        Reach {
            lan: settings.torrent_lan_peers,
            blocked: self.ip_filter().filter(|_| settings.torrent_ip_filter_trackers),
        }
    }

    /// The limits a torrent file is read with.
    pub(super) fn read_limits(&self) -> ReadLimits {
        ReadLimits::from_settings(&self.settings())
    }

    /// How long a tracker may take to hear that a torrent stopped.
    pub(super) fn stop_time(&self) -> Duration {
        Duration::from_secs(self.settings().torrent_stop_tracker_timeout_secs.clamp(1, 30).into())
    }

    /// What the storage does while the engine runs on.
    pub(super) fn tune_storage(&self) {
        let settings = self.settings();
        let registry = &self.torrent.registry;
        registry.handles.set_capacity(usize::from(settings.torrent_open_files));
        registry
            .release_cache
            .store(settings.torrent_release_cache, Ordering::Relaxed);
    }

    /// What the announcer does without a new client.
    pub(super) fn tune_announcer(&self) {
        let settings = self.settings();
        if let Some(announcer) = self.torrent.announcer.get() {
            let ip = announce_address(&settings.torrent_announce_ip).filter(|_| !settings.torrent_anonymous);
            announcer.set_announce_ip(ip);
            announcer.set_most_at_once(usize::from(settings.torrent_max_http_announces));
        }
    }

    /// `connection` says the app's own connection settings have changed.
    pub(crate) fn torrent_settings_changed(self: &Arc<Self>, before: &Settings, after: &Settings, connection: bool) {
        if before.bind_address != after.bind_address
            || before.proxy_mode != after.proxy_mode
            || before.proxy_url != after.proxy_url
            || before.torrent_allow_direct != after.torrent_allow_direct
            || before.torrent_proxy != after.torrent_proxy
            || before.torrent_bind_adapter != after.torrent_bind_adapter
        {
            self.recheck_torrent_gate();
        }
        self.lists_changed(before, after);
        self.tune_announcer();
        self.tune_storage();
        self.reconfigure_torrents(
            connection
                || before.torrent_lan_peers != after.torrent_lan_peers
                || before.torrent_ipv4_only != after.torrent_ipv4_only
                || before.torrent_allow_direct != after.torrent_allow_direct
                || before.torrent_proxy != after.torrent_proxy
                || before.torrent_bind_adapter != after.torrent_bind_adapter
                || before.torrent_anonymous != after.torrent_anonymous
                || before.torrent_validate_https != after.torrent_validate_https
                || before.torrent_ip_filter_trackers != after.torrent_ip_filter_trackers,
        );
    }

    /// `network` says the settings trackers are asked with have changed.
    pub(crate) fn reconfigure_torrents(self: &Arc<Self>, network: bool) {
        if network
            && let Some(announcer) = self.torrent.announcer.get()
            && let Ok(client) = HttpClient::new(&self.tracker_config())
        {
            announcer.set_client(client, self.tracker_way());
        }
        if self.torrent.engine().is_none() {
            return;
        }
        let inner = Arc::clone(self);
        tokio::spawn(async move { inner.apply_torrent_config().await });
    }

    async fn apply_torrent_config(self: &Arc<Self>) {
        let mut current = self.torrent.config.lock().await;
        let config = self.torrent_config();
        let (Some(engine), Some(change)) = (self.torrent.engine(), current.as_ref().map(|c| plan(c, &config))) else {
            return;
        };
        if change == Plan::Same {
            return;
        }
        let mut stopped = Vec::new();
        if change == Plan::Reopen {
            stopped = self.stop_running_torrents().await;
        }
        let done = engine
            .call(|reply| Command::Reconfigure(Box::new(config.clone()), reply))
            .await;
        // It couldn't listen the new way, so its torrents are gone.
        if matches!(done, Ok(Reconfigured::Restarted)) && change != Plan::Reopen {
            stopped = self.stop_running_torrents().await;
        }
        *current = Some(config);
        if stopped.is_empty() {
            return;
        }
        self.log.say(
            LogLevel::Info,
            LogCategory::Torrent,
            None,
            "log_torrent_engine_restarted",
            &[],
            None,
        );
        for id in stopped {
            self.repo.update(id, |d| {
                if d.status.is_running() {
                    d.status = Status::Queued;
                }
            });
        }
        self.pump();
    }

    async fn stop_running_torrents(&self) -> Vec<DownloadId> {
        let mut stopped = Vec::new();
        for id in self.repo.ids_where(|d| d.torrent.is_some() && d.status.is_running()) {
            if let Some(run) = self.running(id) {
                run.stop(StopReason::Discard);
                run.wait_finished().await;
                stopped.push(id);
            }
        }
        stopped
    }
}
