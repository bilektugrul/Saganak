//! The network state on Linux and macOS, read again every few seconds. Neither says whether a network is a public
//! one, and only `NetworkManager` whether it is metered. A connection that can't be read counts as there: a wrong "not
//! connected" would hold every download.

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use saganak_domain::network::{NetType, NetworkState};
use tokio::sync::watch;

const POLL: Duration = Duration::from_secs(if cfg!(target_os = "macos") { 10 } else { 5 });
static TELLS_METERED: AtomicBool = AtomicBool::new(false);
/// How long starting waits for the first answer.
const FIRST: Duration = Duration::from_millis(500);

/// Keeps `tx` up to date as the connection changes.
pub fn watch(tx: watch::Sender<NetworkState>) -> Option<i64> {
    let (read, first) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = Reader::default();
        while !tx.is_closed() {
            let now = reader.read();
            tx.send_if_modified(|state| {
                let changed = *state != now;
                *state = now;
                changed
            });
            let _ = read.send(());
            std::thread::sleep(POLL);
        }
    });
    let _ = first.recv_timeout(FIRST);
    None
}

/// Whether this system tells public networks apart.
pub const fn tells_public() -> bool {
    false
}

/// Whether it says that a connection is metered.
pub fn tells_metered() -> bool {
    TELLS_METERED.load(Ordering::Relaxed)
}

pub fn router() -> saganak_service::Router {
    saganak_net::iface::gateway().map_or_else(Default::default, saganak_service::Router::at)
}

const fn online(kind: Option<NetType>, unmetered: bool) -> NetworkState {
    NetworkState {
        connected: true,
        unmetered,
        kind,
        public: false,
    }
}

/// What the program prints, in English.
fn output(program: &str, args: &[&str]) -> std::io::Result<Option<String>> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").output()?;
    Ok(out
        .status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned()))
}

#[cfg(not(target_os = "macos"))]
mod system {
    use std::path::Path;
    use std::time::Instant;

    use super::{Duration, NetworkState, online, output};

    /// How often `NetworkManager` is asked while the device stays the same.
    const ASK_EVERY: Duration = Duration::from_secs(30);

    #[derive(Default)]
    pub struct Reader {
        device: Option<String>,
        metered: bool,
        asked: Option<Instant>,
        /// There is no `nmcli` here.
        missing: bool,
    }

    impl Reader {
        pub fn read(&mut self) -> NetworkState {
            let device = saganak_net::iface::default_device();
            if device != self.device || self.asked.is_none_or(|at| at.elapsed() >= ASK_EVERY) {
                self.metered = device.as_deref().is_some_and(|name| self.ask(name));
                self.asked = Some(Instant::now());
                self.device = device;
            }
            let kind = self.device.as_deref().and_then(|name| {
                let has = |file: &str| Path::new("/sys/class/net").join(name).join(file).exists();
                super::kind_of(name, has("wireless") || has("phy80211"), has("device"))
            });
            online(kind, !self.metered)
        }

        fn ask(&mut self, device: &str) -> bool {
            if self.missing {
                return false;
            }
            match output("nmcli", &["-g", "GENERAL.METERED", "device", "show", device]) {
                Ok(answer) => {
                    super::TELLS_METERED.store(answer.is_some(), super::Ordering::Relaxed);
                    answer.is_some_and(|text| super::metered(&text))
                }
                Err(e) => {
                    self.missing = e.kind() == std::io::ErrorKind::NotFound;
                    false
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::{NetType, NetworkState, online, output};

    #[derive(Default)]
    pub struct Reader {
        device: Option<String>,
        kind: Option<NetType>,
    }

    impl Reader {
        pub fn read(&mut self) -> NetworkState {
            let route = output("route", &["-n", "get", "default"]).ok().flatten();
            let device = route.as_deref().and_then(super::route_device).map(str::to_owned);
            if device != self.device {
                let ports = output("networksetup", &["-listallhardwareports"]).ok().flatten();
                self.kind = device
                    .as_deref()
                    .zip(ports.as_deref())
                    .and_then(|(device, ports)| super::hardware_port(ports, device));
                self.device = device;
            }
            online(self.kind, true)
        }
    }
}

use system::Reader;

/// Tunnels and bridges are of no known kind.
#[cfg(any(not(target_os = "macos"), test))]
fn kind_of(device: &str, wireless: bool, hardware: bool) -> Option<NetType> {
    if wireless {
        Some(NetType::Wifi)
    } else if device.starts_with("ww") {
        Some(NetType::Cellular)
    } else {
        hardware.then_some(NetType::Wired)
    }
}

/// `NetworkManager` says "yes", "no", or either with "(guessed)".
#[cfg(any(not(target_os = "macos"), test))]
fn metered(answer: &str) -> bool {
    answer.trim_start().starts_with("yes")
}

#[cfg(any(target_os = "macos", test))]
fn route_device(route: &str) -> Option<&str> {
    route
        .lines()
        .find_map(|line| line.trim().strip_prefix("interface:"))
        .map(str::trim)
}

#[cfg(any(target_os = "macos", test))]
fn hardware_port(ports: &str, device: &str) -> Option<NetType> {
    let mut port = "";
    for line in ports.lines() {
        if let Some(name) = line.strip_prefix("Hardware Port:") {
            port = name.trim();
        } else if line.strip_prefix("Device:").is_some_and(|d| d.trim() == device) {
            return if port == "Wi-Fi" {
                Some(NetType::Wifi)
            } else {
                (port.contains("Ethernet") || port.contains("LAN")).then_some(NetType::Wired)
            };
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_tell_their_kind() {
        assert_eq!(kind_of("wlp2s0", true, true), Some(NetType::Wifi));
        assert_eq!(kind_of("enp3s0", false, true), Some(NetType::Wired));
        assert_eq!(kind_of("wwan0", false, true), Some(NetType::Cellular));
        assert_eq!(kind_of("tun0", false, false), None);
    }

    #[test]
    fn a_guess_counts_as_metered_too() {
        let answers = ["yes\n", "yes (guessed)\n", "no\n", "no (guessed)\n", "unknown\n", ""];
        assert_eq!(answers.map(metered), [true, true, false, false, false, false]);
    }

    #[test]
    fn macos_names_the_port_behind_a_device() {
        let route = "   route to: default\ndestination: default\n    gateway: 192.168.1.1\n  interface: en0\n";
        assert_eq!(route_device(route), Some("en0"));
        let ports = "\nHardware Port: Ethernet Adapter (en4)\nDevice: en4\nEthernet Address: 1:2\n\n\
            Hardware Port: Wi-Fi\nDevice: en0\nEthernet Address: 3:4\n\n\
            Hardware Port: Thunderbolt Bridge\nDevice: bridge0\n";
        assert_eq!(hardware_port(ports, "en0"), Some(NetType::Wifi));
        assert_eq!(hardware_port(ports, "en4"), Some(NetType::Wired));
        assert_eq!(hardware_port(ports, "bridge0"), None);
        assert_eq!(hardware_port(ports, "utun3"), None);
    }
}
