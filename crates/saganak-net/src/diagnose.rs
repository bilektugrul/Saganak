//! Finding out why a server can't be reached: the name, the connection and the request are tried one after the other,
//! and the first step that fails says what to do.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use saganak_domain::request::RequestOptions;
use url::Url;

use crate::{DownloadError, FallbackResolver, HttpClient, NetCause, Prober};

const STEP_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    /// Looking the name up.
    Name,
    /// Opening a connection to the server.
    Connect,
    /// Asking for the file.
    Request,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    pub ok: bool,
    /// Addresses found, the address connected to, the status or the error.
    pub detail: String,
    pub millis: u64,
}

/// What the failed step suggests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advice {
    /// Everything worked.
    Fine,
    /// The address is wrong: the name doesn't exist anywhere.
    CheckAddress,
    /// The system's DNS doesn't know the name but DNS-over-HTTPS does: it is blocked or broken there.
    UseDoh,
    /// The connection was refused or timed out: a firewall, the network or a VPN stands in the way, or the server is down.
    Unreachable,
    /// A proxy is in use and the connection failed; it may be the proxy.
    CheckProxy,
    /// The secure connection couldn't be set up: the clock, an antivirus checking HTTPS or an old server.
    Secure,
    /// 401/403: the server wants a sign-in, cookies, a Referer or a browser.
    Forbidden,
    /// 404/410: the file isn't there anymore; the link has likely expired.
    Gone,
    /// 429: too many requests; wait.
    TooMany,
    /// 5xx: the server's own trouble.
    ServerError,
    /// A bot check that wants a person in a browser.
    BotCheck,
    /// The server answered slowly or not at all.
    Slow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnosis {
    pub steps: Vec<Step>,
    pub advice: Advice,
}

fn elapsed(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Tries each step against `link`; `proxy` says whether a proxy is in use, which skips the direct connection test.
pub async fn diagnose(
    client: &HttpClient,
    resolver: &FallbackResolver,
    link: &str,
    options: &RequestOptions,
    proxy: bool,
) -> Diagnosis {
    let mut steps = Vec::new();
    let Ok(url) = Url::parse(link.trim()) else {
        return Diagnosis {
            steps,
            advice: Advice::CheckAddress,
        };
    };
    let Some(host) = url.host_str().map(str::to_owned) else {
        return Diagnosis {
            steps,
            advice: Advice::CheckAddress,
        };
    };
    let port = url.port_or_known_default().unwrap_or(443);

    let addresses = match look_up(resolver, &host, port, proxy, &mut steps).await {
        Ok(a) => a,
        Err(advice) => return Diagnosis { steps, advice },
    };
    let name_blocked = !steps.first().is_some_and(|s| s.ok);
    if !proxy && !addresses.is_empty() {
        let step = connect(&addresses).await;
        let ok = step.ok;
        steps.push(step);
        if !ok {
            return Diagnosis {
                steps,
                advice: Advice::Unreachable,
            };
        }
    }

    let start = Instant::now();
    let result = tokio::time::timeout(
        STEP_TIMEOUT * 3,
        Prober::new(client.clone()).probe(url.as_str(), options),
    )
    .await;
    let (ok, detail, advice) = match result {
        Err(_) => (false, "timed out".to_owned(), Advice::Slow),
        Ok(Ok(p)) => (
            true,
            p.content_length.map_or_else(
                || format!("HTTP {}", p.http_code),
                |t| format!("HTTP {}, {t} bytes", p.http_code),
            ),
            if name_blocked { Advice::UseDoh } else { Advice::Fine },
        ),
        Ok(Err(e)) => (false, e.to_string(), advice_for(&e, proxy)),
    };
    steps.push(Step {
        kind: StepKind::Request,
        ok,
        detail,
        millis: elapsed(start),
    });
    Diagnosis { steps, advice }
}

/// The server's addresses: from the system's DNS, else from DNS-over-HTTPS.
async fn look_up(
    resolver: &FallbackResolver,
    host: &str,
    port: u16,
    proxy: bool,
    steps: &mut Vec<Step>,
) -> Result<Vec<SocketAddr>, Advice> {
    let start = Instant::now();
    let system = tokio::time::timeout(STEP_TIMEOUT, tokio::net::lookup_host((host, port)))
        .await
        .ok()
        .and_then(Result::ok)
        .map(Iterator::collect::<Vec<SocketAddr>>)
        .filter(|a| !a.is_empty());
    if let Some(a) = system {
        steps.push(Step {
            kind: StepKind::Name,
            ok: true,
            detail: list(&a),
            millis: elapsed(start),
        });
        return Ok(a);
    }
    let doh = resolver.from_upstream(host).await.filter(|a| !a.is_empty());
    steps.push(Step {
        kind: StepKind::Name,
        ok: false,
        detail: doh.as_ref().map_or_else(String::new, |ips| {
            ips.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
        }),
        millis: elapsed(start),
    });
    match doh {
        Some(ips) if !proxy => Ok(ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect()),
        Some(_) => Ok(Vec::new()),
        None if proxy => Err(Advice::CheckProxy),
        None => Err(Advice::CheckAddress),
    }
}

async fn connect(addresses: &[SocketAddr]) -> Step {
    let start = Instant::now();
    let mut last_error = String::new();
    for address in addresses.iter().take(4) {
        match tokio::time::timeout(STEP_TIMEOUT, tokio::net::TcpStream::connect(address)).await {
            Ok(Ok(_)) => {
                return Step {
                    kind: StepKind::Connect,
                    ok: true,
                    detail: address.to_string(),
                    millis: elapsed(start),
                };
            }
            Ok(Err(e)) => last_error = e.to_string(),
            Err(_) => "timed out".clone_into(&mut last_error),
        }
    }
    Step {
        kind: StepKind::Connect,
        ok: false,
        detail: last_error,
        millis: elapsed(start),
    }
}

fn list(addresses: &[SocketAddr]) -> String {
    let mut ips: Vec<String> = addresses.iter().map(|a| a.ip().to_string()).collect();
    ips.dedup();
    ips.join(", ")
}

/// What the request's error suggests.
pub fn advice_for(error: &DownloadError, proxy: bool) -> Advice {
    match error {
        DownloadError::Challenge { .. } => Advice::BotCheck,
        DownloadError::Quota { .. } => Advice::TooMany,
        e => match e.http_code() {
            401 | 403 => Advice::Forbidden,
            404 | 410 => Advice::Gone,
            429 => Advice::TooMany,
            500..=599 => Advice::ServerError,
            _ => match e {
                DownloadError::Network {
                    cause: NetCause::Timeout,
                    ..
                } => Advice::Slow,
                DownloadError::Network { message, .. }
                    if ["certificate", "tls", "ssl", "handshake"]
                        .iter()
                        .any(|w| message.to_ascii_lowercase().contains(w)) =>
                {
                    Advice::Secure
                }
                _ if proxy => Advice::CheckProxy,
                _ => Advice::Unreachable,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_point_to_advice() {
        let http = |code| DownloadError::Http {
            code,
            message: String::new(),
        };
        assert_eq!(advice_for(&http(403), false), Advice::Forbidden);
        assert_eq!(advice_for(&http(404), false), Advice::Gone);
        assert_eq!(
            advice_for(
                &DownloadError::Network {
                    message: "x".into(),
                    cause: NetCause::Status,
                    http_code: 429,
                    retry_after: None
                },
                false
            ),
            Advice::TooMany
        );
        assert_eq!(
            advice_for(
                &DownloadError::network("invalid peer certificate", NetCause::Connect),
                false
            ),
            Advice::Secure
        );
        assert_eq!(
            advice_for(&DownloadError::network("refused", NetCause::Connect), true),
            Advice::CheckProxy
        );
    }
}
