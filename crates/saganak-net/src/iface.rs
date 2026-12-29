//! Linux's network devices, read from `/proc` and `/sys`: their names, whether they are up, and which one an
//! address belongs to.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The `/sys/class/net/<device>/type` of tun and `WireGuard` devices.
const NO_LINK_LAYER: u32 = 65_534;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub kind: u32,
}

/// The files the answer comes from, as text.
#[derive(Clone, Debug, Default)]
pub struct Tables {
    /// `/proc/net/fib_trie`
    pub fib_trie: String,
    /// `/proc/net/route`
    pub route: String,
    /// `/proc/net/if_inet6`
    pub if_inet6: String,
    pub devices: Vec<Device>,
}

struct Subnet<'a> {
    device: &'a str,
    network: u32,
    mask: u32,
}

/// The IPv4 addresses of this computer.
fn local_v4(fib_trie: &str) -> Vec<Ipv4Addr> {
    let mut found = Vec::new();
    let mut last = None;
    for line in fib_trie.lines() {
        let line = line.trim();
        if let Some(address) = line.strip_prefix("|-- ") {
            last = address.trim().parse().ok();
        } else if line == "/32 host LOCAL"
            && let Some(ip) = last
            && !found.contains(&ip)
        {
            found.push(ip);
        }
    }
    found
}

/// The networks reached without a gateway; default routes don't tell whose address it is.
fn subnets(route: &str) -> Vec<Subnet<'_>> {
    let hex = |text: &str| u32::from_str_radix(text, 16).ok().map(u32::from_be);
    route
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let subnet = Subnet {
                device: fields.first()?,
                network: hex(fields.get(1)?)?,
                mask: hex(fields.get(7)?)?,
            };
            (hex(fields.get(2)?)? == 0 && subnet.mask.leading_ones() > 1).then_some(subnet)
        })
        .collect()
}

impl Subnet<'_> {
    fn holds(&self, ip: Ipv4Addr) -> bool {
        self.mask != u32::MAX && ip.to_bits() & self.mask == self.network
    }
}

/// The only name in the list, however often it is there.
fn only(mut names: Vec<&str>) -> Option<String> {
    names.sort_unstable();
    names.dedup();
    match names[..] {
        [name] => Some(name.to_owned()),
        _ => None,
    }
}

/// A VPN's single address has no network of its own, so it belongs to the one tunnel without a network. While such
/// a tunnel's address looks like part of another device's network, no answer is safe.
fn device_v4(ip: Ipv4Addr, tables: &Tables) -> Option<String> {
    if ip.is_loopback() {
        return tables.devices.iter().find(|d| d.name == "lo").map(|d| d.name.clone());
    }
    let local = local_v4(&tables.fib_trie);
    if !local.contains(&ip) {
        return None;
    }
    let subnets = subnets(&tables.route);
    let bare_tunnels: Vec<&str> = tables
        .devices
        .iter()
        .filter(|d| d.kind == NO_LINK_LAYER)
        .map(|d| d.name.as_str())
        .filter(|name| !subnets.iter().any(|s| s.mask != u32::MAX && s.device == *name))
        .collect();
    let Some(mask) = subnets.iter().filter(|s| s.holds(ip)).map(|s| s.mask).max() else {
        return only(bare_tunnels);
    };
    let has_network = |ip: &Ipv4Addr| ip.is_loopback() || subnets.iter().any(|s| s.holds(*ip));
    if !bare_tunnels.is_empty() && local.iter().all(has_network) {
        return None;
    }
    only(
        subnets
            .iter()
            .filter(|s| s.mask == mask && s.holds(ip))
            .map(|s| s.device)
            .collect(),
    )
}

fn device_v6(ip: Ipv6Addr, if_inet6: &str) -> Option<String> {
    let mut names = if_inet6.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let address = u128::from_str_radix(fields.next()?, 16).ok()?;
        (address == ip.to_bits()).then(|| fields.nth(4)).flatten()
    });
    let name = names.next()?;
    names.all(|other| other == name).then(|| name.to_owned())
}

/// The device holding `ip`, or `None` when no device does or it isn't clear which.
pub fn find(ip: IpAddr, tables: &Tables) -> Option<String> {
    match ip {
        IpAddr::V4(v4) => device_v4(v4, tables),
        IpAddr::V6(v6) => device_v6(v6, &tables.if_inet6),
    }
}

#[cfg(target_os = "linux")]
fn read_tables() -> Tables {
    let text = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let devices = std::fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let kind = std::fs::read_to_string(entry.path().join("type")).ok()?;
            Some(Device {
                name: entry.file_name().into_string().ok()?,
                kind: kind.trim().parse().ok()?,
            })
        })
        .collect();
    Tables {
        fib_trie: text("/proc/net/fib_trie"),
        route: text("/proc/net/route"),
        if_inet6: text("/proc/net/if_inet6"),
        devices,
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

/// The names of the network devices there are; always empty outside Linux.
pub fn devices() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|_| cfg!(target_os = "linux"))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name != "lo")
        .collect();
    names.sort_unstable();
    names
}

/// The index of a device that is up. A device that went and came back under the same name has another one.
pub fn index_when_up(name: &str) -> Option<u32> {
    if !cfg!(target_os = "linux") || name.is_empty() || name.contains(['/', '\0']) || name.starts_with('.') {
        return None;
    }
    let read = |file: &str| std::fs::read_to_string(format!("/sys/class/net/{name}/{file}")).ok();
    is_up(&read("operstate")?).then_some(())?;
    read("ifindex")?.trim().parse().ok()
}

/// Tunnels have no state of their own and say `unknown`.
fn is_up(operstate: &str) -> bool {
    matches!(operstate.trim(), "up" | "unknown")
}

/// The network device holding `ip`; always `None` outside Linux.
pub fn device_for_address(ip: IpAddr) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        find(ip, &read_tables())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = ip;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIB_TRIE: &str = "\
Main:
  +-- 0.0.0.0/0 3 0 5
     |-- 0.0.0.0
        /0 universe UNICAST
     +-- 10.0.0.0/8 2 0 2
        |-- 10.8.0.2
           /32 host LOCAL
        |-- 10.9.0.0
           /24 link UNICAST
        |-- 10.9.0.6
           /32 host LOCAL
     +-- 127.0.0.0/8 2 0 2
        |-- 127.0.0.0
           /8 host LOCAL
        |-- 127.0.0.1
           /32 host LOCAL
        |-- 127.255.255.255
           /32 link BROADCAST
     +-- 192.168.1.0/24 2 0 2
        |-- 192.168.1.0
           /24 link UNICAST
        |-- 192.168.1.40
           /32 host LOCAL
        |-- 192.168.1.255
           /32 link BROADCAST
Local:
  +-- 0.0.0.0/0 3 0 5
     |-- 192.168.1.40
        /32 host LOCAL
";

    const ROUTE: &str = "\
Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT
enp3s0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0
wg0\t00000000\t00000000\t0001\t0\t0\t0\t00000080\t0\t0\t0
wg0\t00000080\t00000000\t0001\t0\t0\t0\t00000080\t0\t0\t0
tun0\t0000090A\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0
enp3s0\t0001A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0
";

    const IF_INET6: &str = "\
00000000000000000000000000000001 01 80 10 80       lo
fe800000000000000a0027fffe4e66a1 02 40 20 80   enp3s0
fd000000000000000000000000000002 05 40 00 80      wg0
fe800000000000000000000000000001 02 40 20 80   enp3s0
fe800000000000000000000000000001 07 40 20 80  docker0
";

    fn device(name: &str, kind: u32) -> Device {
        Device {
            name: name.into(),
            kind,
        }
    }

    fn tables() -> Tables {
        Tables {
            fib_trie: FIB_TRIE.into(),
            route: ROUTE.into(),
            if_inet6: IF_INET6.into(),
            devices: vec![
                device("lo", 772),
                device("enp3s0", 1),
                device("tun0", NO_LINK_LAYER),
                device("wg0", NO_LINK_LAYER),
            ],
        }
    }

    fn found(ip: &str, tables: &Tables) -> Option<String> {
        find(ip.parse().unwrap(), tables)
    }

    #[test]
    fn the_router_is_the_default_routes() {
        assert_eq!(default_gateway(ROUTE), Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(default_gateway("Iface\n"), None);
    }

    #[test]
    fn local_addresses_are_read() {
        let ips: Vec<String> = local_v4(FIB_TRIE).iter().map(ToString::to_string).collect();
        assert_eq!(ips, ["10.8.0.2", "10.9.0.6", "127.0.0.1", "192.168.1.40"]);
        assert_eq!(local_v4("garbage\n/32 host LOCAL\n").len(), 0);
    }

    #[test]
    fn addresses_lead_to_their_device() {
        let t = tables();
        for (ip, device) in [
            ("127.0.0.1", Some("lo")),
            ("192.168.1.40", Some("enp3s0")),
            ("10.9.0.6", Some("tun0")),
            ("10.8.0.2", Some("wg0")),
            ("192.168.1.41", None),
            ("8.8.8.8", None),
            ("::1", Some("lo")),
            ("fd00::2", Some("wg0")),
            ("fe80::1", None),
            ("fd00::3", None),
        ] {
            assert_eq!(found(ip, &t).as_deref(), device, "{ip}");
        }
    }

    #[test]
    fn unclear_answers_are_none() {
        let mut two_tunnels = tables();
        two_tunnels.devices.push(device("tun1", NO_LINK_LAYER));
        assert_eq!(found("10.8.0.2", &two_tunnels), None);
        assert_eq!(found("10.9.0.6", &two_tunnels).as_deref(), Some("tun0"));

        let mut no_tunnel = tables();
        no_tunnel.devices.retain(|d| d.kind != NO_LINK_LAYER);
        assert_eq!(found("10.8.0.2", &no_tunnel), None);

        let mut same_network = tables();
        same_network
            .route
            .push_str("wlan0\t0001A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n");
        assert_eq!(found("192.168.1.40", &same_network), None);
        assert_eq!(found("192.168.1.40", &Tables::default()), None);

        let mut hidden_tunnel = tables();
        hidden_tunnel.fib_trie = FIB_TRIE.replace("10.8.0.2", "192.168.1.7");
        assert_eq!(found("192.168.1.7", &hidden_tunnel), None);
        assert_eq!(found("192.168.1.40", &hidden_tunnel), None);
    }

    #[test]
    fn a_device_that_is_down_is_not_used() {
        for (state, up) in [
            ("up\n", true),
            ("unknown\n", true),
            ("down\n", false),
            ("dormant", false),
        ] {
            assert_eq!(is_up(state), up, "{state}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_computers_loopback_is_found() {
        assert_eq!(device_for_address(Ipv4Addr::LOCALHOST.into()).as_deref(), Some("lo"));
        assert_eq!(device_for_address(Ipv4Addr::new(192, 0, 2, 1).into()), None);
        assert_eq!(index_when_up("lo"), Some(1));
        assert_eq!(index_when_up("no-such-device"), None);
        assert_eq!(index_when_up("../net/lo"), None);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn only_linux_has_an_answer() {
        assert_eq!(device_for_address(Ipv4Addr::LOCALHOST.into()), None);
        assert_eq!(index_when_up("lo"), None);
        assert!(devices().is_empty());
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
