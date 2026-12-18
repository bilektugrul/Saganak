//! Where host names are looked up: the public resolvers Sağanak knows, or one the user enters.

use std::net::{IpAddr, SocketAddr};

use crate::settings::{DnsProtocol, DnsProvider, Settings};

/// A public resolver: its plain and TLS servers, the name its certificate shows, its DNS-over-HTTPS address.
struct Preset {
    provider: DnsProvider,
    servers: &'static [&'static str],
    tls_name: &'static str,
    doh: &'static str,
}

/// DNS-over-HTTPS is asked by address where the certificate covers it, so reaching it needs no lookup of its own.
const PRESETS: [Preset; 5] = [
    Preset {
        provider: DnsProvider::Cloudflare,
        servers: &["1.1.1.1", "1.0.0.1"],
        tls_name: "one.one.one.one",
        doh: "https://1.1.1.1/dns-query",
    },
    Preset {
        provider: DnsProvider::Google,
        servers: &["8.8.8.8", "8.8.4.4"],
        tls_name: "dns.google",
        doh: "https://8.8.8.8/dns-query",
    },
    Preset {
        provider: DnsProvider::Quad9,
        servers: &["9.9.9.9", "149.112.112.112"],
        tls_name: "dns.quad9.net",
        doh: "https://9.9.9.9/dns-query",
    },
    Preset {
        provider: DnsProvider::AdGuard,
        servers: &["94.140.14.14", "94.140.15.15"],
        tls_name: "dns.adguard-dns.com",
        doh: "https://dns.adguard-dns.com/dns-query",
    },
    Preset {
        provider: DnsProvider::NextDns,
        servers: &["45.90.28.0", "45.90.30.0"],
        tls_name: "dns.nextdns.io",
        doh: "https://dns.nextdns.io",
    },
];

/// One resolver to ask, as the settings describe it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub protocol: DnsProtocol,
    /// The DNS-over-HTTPS address (HTTPS only).
    pub doh: String,
    /// The servers for plain DNS (port 53) and DNS over TLS (port 853).
    pub servers: Vec<SocketAddr>,
    /// The name the TLS servers' certificate shows.
    pub tls_name: String,
}

impl Upstream {
    /// The resolver [settings] choose; `None` when a custom one is missing its address.
    pub fn from_settings(settings: &Settings) -> Option<Self> {
        let protocol = settings.dns_protocol;
        let port = if protocol == DnsProtocol::Tls { 853 } else { 53 };
        if settings.dns_provider == DnsProvider::Custom {
            let servers = parse_servers(&settings.dns_servers, port);
            let doh = settings.dns_doh_url.trim().to_owned();
            let ready = match protocol {
                DnsProtocol::Https => doh.starts_with("https://"),
                DnsProtocol::Tls => !servers.is_empty() && !settings.dns_tls_name.trim().is_empty(),
                DnsProtocol::Plain => !servers.is_empty(),
            };
            return ready.then(|| Self {
                protocol,
                doh,
                servers,
                tls_name: settings.dns_tls_name.trim().to_owned(),
            });
        }
        let preset = PRESETS
            .iter()
            .find(|p| p.provider == settings.dns_provider)
            .unwrap_or(&PRESETS[0]);
        let id: String = settings
            .dns_nextdns_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let nextdns = preset.provider == DnsProvider::NextDns && !id.is_empty();
        Some(Self {
            protocol,
            doh: if nextdns {
                format!("{}/{id}", preset.doh)
            } else {
                preset.doh.to_owned()
            },
            servers: preset
                .servers
                .iter()
                .filter_map(|s| s.parse::<IpAddr>().ok())
                .map(|ip| SocketAddr::new(ip, port))
                .collect(),
            tls_name: if nextdns {
                format!("{id}.{}", preset.tls_name)
            } else {
                preset.tls_name.to_owned()
            },
        })
    }
}

/// Addresses separated by spaces or commas, each `ip` or `ip:port` (`[v6]:port`).
fn parse_servers(text: &str, port: u16) -> Vec<SocketAddr> {
    text.split([' ', ',', ';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|s| {
            s.parse::<SocketAddr>().ok().or_else(|| {
                s.trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .ok()
                    .map(|ip| SocketAddr::new(ip, port))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_and_custom_resolvers() {
        let mut s = Settings::default();
        let cf = Upstream::from_settings(&s).unwrap_or_else(|| panic!("a preset"));
        assert_eq!(cf.doh, "https://1.1.1.1/dns-query");
        assert_eq!(cf.servers[0], "1.1.1.1:53".parse().unwrap_or_else(|_| panic!()));

        s.dns_provider = DnsProvider::NextDns;
        s.dns_protocol = DnsProtocol::Tls;
        s.dns_nextdns_id = " abc123 ".into();
        let next = Upstream::from_settings(&s).unwrap_or_else(|| panic!("a preset"));
        assert_eq!(
            (next.doh.as_str(), next.tls_name.as_str()),
            ("https://dns.nextdns.io/abc123", "abc123.dns.nextdns.io")
        );
        assert_eq!(next.servers[0].port(), 853);

        s.dns_provider = DnsProvider::Custom;
        s.dns_protocol = DnsProtocol::Plain;
        assert_eq!(Upstream::from_settings(&s), None);
        s.dns_servers = "10.0.0.1, [::1]:5353 junk".into();
        let custom = Upstream::from_settings(&s).unwrap_or_else(|| panic!("custom"));
        assert_eq!(custom.servers.len(), 2);
        assert_eq!(custom.servers[1].port(), 5353);
        s.dns_protocol = DnsProtocol::Https;
        assert_eq!(Upstream::from_settings(&s), None);
        s.dns_doh_url = "https://doh.example/dns-query".into();
        assert!(Upstream::from_settings(&s).is_some());
    }
}
