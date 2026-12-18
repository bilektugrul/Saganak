//! The manual proxy as separate fields: the settings keep one address, the forms edit its parts.

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};

/// Characters that must be escaped in the user name and password of an address.
const USERINFO: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProxyKind {
    #[default]
    Http,
    Https,
    Socks4,
    Socks5,
}

impl ProxyKind {
    pub const ALL: [Self; 4] = [Self::Http, Self::Https, Self::Socks4, Self::Socks5];

    pub fn scheme(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks4 => "socks4",
            Self::Socks5 => "socks5",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxyParts {
    pub kind: ProxyKind,
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
}

impl ProxyParts {
    /// Reads an address like `socks5://user:pass@host:1080`; a bare `host:port` is an HTTP proxy.
    pub fn parse(address: &str) -> Self {
        let address = address.trim();
        if address.is_empty() {
            return Self::default();
        }
        let (scheme, rest) = address.split_once("://").unwrap_or(("http", address));
        let kind = match scheme.to_ascii_lowercase().as_str() {
            "https" => ProxyKind::Https,
            "socks4" | "socks4a" => ProxyKind::Socks4,
            "socks5" | "socks5h" => ProxyKind::Socks5,
            _ => ProxyKind::Http,
        };
        let rest = rest.split('/').next().unwrap_or_default();
        let (userinfo, server) = rest.rsplit_once('@').unwrap_or(("", rest));
        let (user, password) = userinfo.split_once(':').unwrap_or((userinfo, ""));
        let decode = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
        let (host, port) = match server.rsplit_once(':') {
            Some((host, port))
                if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && !host.ends_with(':') =>
            {
                (host, port)
            }
            _ => (server, ""),
        };
        Self {
            kind,
            host: host.to_owned(),
            port: port.to_owned(),
            user: decode(user),
            password: decode(password),
        }
    }

    /// The address the settings keep; empty while there is no server.
    pub fn address(&self) -> String {
        self.address_with(self.kind.scheme())
    }

    /// The address to connect through: with `remote_dns` a SOCKS proxy looks up site names itself (`socks5h`,
    /// `socks4a`), so the local network never sees them.
    pub fn connect_address(&self, remote_dns: bool) -> String {
        let scheme = match (self.kind, remote_dns) {
            (ProxyKind::Socks5, true) => "socks5h",
            (ProxyKind::Socks4, true) => "socks4a",
            (kind, _) => kind.scheme(),
        };
        self.address_with(scheme)
    }

    fn address_with(&self, scheme: &str) -> String {
        let host = self.host.trim();
        if host.is_empty() {
            return String::new();
        }
        let mut out = format!("{scheme}://");
        if !self.user.is_empty() {
            out.push_str(&utf8_percent_encode(&self.user, USERINFO).to_string());
            if !self.password.is_empty() {
                out.push(':');
                out.push_str(&utf8_percent_encode(&self.password, USERINFO).to_string());
            }
            out.push('@');
        }
        out.push_str(host);
        let port: String = self.port.chars().filter(char::is_ascii_digit).collect();
        if !port.is_empty() {
            out.push(':');
            out.push_str(&port);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_addresses() {
        let p = ProxyParts::parse("socks5://me:p%40ss%3Aw@10.0.0.2:1080");
        assert_eq!(p.kind, ProxyKind::Socks5);
        assert_eq!((p.host.as_str(), p.port.as_str()), ("10.0.0.2", "1080"));
        assert_eq!((p.user.as_str(), p.password.as_str()), ("me", "p@ss:w"));
        assert_eq!(p.address(), "socks5://me:p%40ss%3Aw@10.0.0.2:1080");

        let bare = ProxyParts::parse("proxy.local:3128");
        assert_eq!(bare.kind, ProxyKind::Http);
        assert_eq!(bare.address(), "http://proxy.local:3128");

        assert_eq!(ProxyParts::parse("https://[::1]:8443").port, "8443");
        let socks4 = ProxyParts::parse("socks4a://10.0.0.3:1080");
        assert_eq!(socks4.kind, ProxyKind::Socks4);
        assert_eq!(socks4.address(), "socks4://10.0.0.3:1080");
        assert_eq!(socks4.connect_address(true), "socks4a://10.0.0.3:1080");
        assert_eq!(p.connect_address(true), "socks5h://me:p%40ss%3Aw@10.0.0.2:1080");
        assert_eq!(bare.connect_address(true), "http://proxy.local:3128");
        assert_eq!(ProxyParts::parse("").address(), "");
        let no_port = ProxyParts {
            host: "p".into(),
            ..ProxyParts::default()
        };
        assert_eq!(no_port.address(), "http://p");
    }
}
