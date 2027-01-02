//! This computer's network devices: their names and addresses, whether they are up, and which of them leads to the
//! internet.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::net::{IpAddr, Ipv4Addr};

#[cfg(unix)]
use unix::all;
#[cfg(windows)]
use windows::all;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// What the system calls it: its GUID in braces and capitals on Windows, `tun0` and the like elsewhere.
    pub id: String,
    /// What people see and the settings keep.
    pub name: String,
    pub index: u32,
    pub up: bool,
    pub loopback: bool,
    pub addresses: Vec<IpAddr>,
}

/// Every network device but the loopback one.
pub fn list() -> Vec<Device> {
    all().into_iter().filter(|d| !d.loopback).collect()
}

/// The device of this name or id, when it is up. One that went and came back has another index.
pub fn named(name: &str) -> Option<Device> {
    pick(all(), name)
}

fn pick(devices: Vec<Device>, name: &str) -> Option<Device> {
    let mut found: Vec<Device> = devices
        .into_iter()
        .filter(|d| d.up && d.index != 0 && (d.name == name || d.id == name))
        .collect();
    if name.is_empty() || found.len() != 1 {
        return None;
    }
    found.pop()
}

/// The names of the network devices torrents can be held to; none on Android, where the system decides.
pub fn devices() -> Vec<String> {
    if cfg!(target_os = "android") {
        return Vec::new();
    }
    let mut names: Vec<String> = list().into_iter().map(|d| d.name).collect();
    names.sort_unstable();
    names.dedup();
    names
}

pub fn index_when_up(name: &str) -> Option<u32> {
    named(name).map(|d| d.index)
}

/// The network device holding `ip`, or `None` when no device does or several do.
pub fn device_for_address(ip: IpAddr) -> Option<String> {
    holder(&all(), ip)
}

fn holder(devices: &[Device], ip: IpAddr) -> Option<String> {
    let mut with = devices.iter().filter(|d| d.addresses.contains(&ip));
    let first = with.next()?;
    with.next().is_none().then(|| first.name.clone())
}

/// Addresses that only mean something together with a device.
pub fn is_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

/// The router of the default route with the lowest metric.
fn default_gateway(route: &str) -> Option<Ipv4Addr> {
    route
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let gateway = u32::from_str_radix(fields.get(2)?, 16).ok().filter(|g| *g != 0)?;
            let metric: u32 = fields.get(6)?.parse().ok()?;
            (*fields.get(1)? == "00000000" && *fields.get(7)? == "00000000")
                .then(|| (metric, Ipv4Addr::from(gateway.to_le_bytes())))
        })
        .min_by_key(|(metric, _)| *metric)
        .map(|(_, gateway)| gateway)
}

/// The device of the default route with the lowest metric; a tunnel's route has no gateway.
fn default_device_in(route: &str) -> Option<String> {
    route
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let metric: u32 = fields.get(6)?.parse().ok()?;
            let device = fields.first().filter(|name| **name != "*")?;
            (*fields.get(1)? == "00000000" && *fields.get(7)? == "00000000").then_some((metric, *device))
        })
        .min_by_key(|(metric, _)| *metric)
        .map(|(_, device)| device.to_owned())
}

/// The device this computer reaches the internet with; known on Linux only.
pub fn default_device() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    default_device_in(&std::fs::read_to_string("/proc/net/route").ok()?)
}

/// This computer's router; known on Linux only.
pub fn gateway() -> Option<Ipv4Addr> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    default_gateway(&std::fs::read_to_string("/proc/net/route").ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTE: &str = "\
Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT
enp3s0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0
wg0\t00000000\t00000000\t0001\t0\t0\t0\t00000080\t0\t0\t0
wg0\t00000080\t00000000\t0001\t0\t0\t0\t00000080\t0\t0\t0
tun0\t0000090A\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0
enp3s0\t0001A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0
";

    fn device(name: &str, up: bool, addresses: &[&str]) -> Device {
        Device {
            id: format!("{{{name}}}"),
            name: name.into(),
            index: 7,
            up,
            loopback: false,
            addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
        }
    }

    #[test]
    fn the_router_is_the_default_routes() {
        assert_eq!(default_gateway(ROUTE), Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(default_gateway("Iface\n"), None);
    }

    #[test]
    fn addresses_lead_to_their_device() {
        let all = [
            device("enp3s0", true, &["192.168.1.40", "fe80::1"]),
            device("wg0", true, &["10.8.0.2", "fd00::2"]),
            device("docker0", false, &["fe80::1"]),
        ];
        for (ip, name) in [
            ("192.168.1.40", Some("enp3s0")),
            ("10.8.0.2", Some("wg0")),
            ("fd00::2", Some("wg0")),
            ("192.168.1.41", None),
            ("fe80::1", None),
        ] {
            assert_eq!(holder(&all, ip.parse().unwrap()).as_deref(), name, "{ip}");
        }
    }

    #[test]
    fn only_a_device_that_is_up_is_picked() {
        let all = || {
            vec![
                device("tun0", true, &[]),
                device("wg0", false, &[]),
                device("twin", true, &[]),
                device("twin", true, &[]),
            ]
        };
        assert_eq!(pick(all(), "tun0").map(|d| d.name).as_deref(), Some("tun0"));
        assert_eq!(pick(all(), "{tun0}").map(|d| d.name).as_deref(), Some("tun0"));
        for none in ["wg0", "twin", "gone", ""] {
            assert_eq!(pick(all(), none), None, "{none}");
        }
    }

    #[test]
    fn this_computers_loopback_is_found() {
        let name = device_for_address(Ipv4Addr::LOCALHOST.into()).expect("a loopback device");
        let found = named(&name).expect("it is up");
        assert!(found.loopback && found.index > 0);
        assert!(!devices().contains(&name));
        assert_eq!(device_for_address(Ipv4Addr::new(192, 0, 2, 1).into()), None);
        assert_eq!(index_when_up("no-such-device"), None);
    }

    #[test]
    fn the_default_route_with_the_lowest_metric_counts() {
        let head = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n";
        let line = |name: &str, to: &str, metric: u32, mask: &str| {
            format!("{name}\t{to}\t0101A8C0\t0003\t0\t0\t{metric}\t{mask}\t0\t0\t0\n")
        };
        let table = [
            line("eth0", "0001A8C0", 1, "00FFFFFF"),
            line("wlan0", "00000000", 600, "00000000"),
            line("tun0", "00000000", 50, "00000000"),
            line("vpn0", "00000000", 10, "00000080"),
        ]
        .concat();
        assert_eq!(default_device_in(&format!("{head}{table}")).as_deref(), Some("tun0"));
        assert_eq!(default_device_in(head), None);
    }
}
