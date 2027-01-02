//! Trackers asked over HTTP.

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::bencode::{self, Value};
use saganak_domain::request::RequestOptions;
use saganak_net::{AddressFilter, ClientConfig, HttpClient};

use super::swarm::{Ask, Said};
use super::{Event, Heard, Reach, heard, host_allowed, peers};
use crate::status::HashKey;

const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;

/// The client settings trackers need on top of the app's: no automatic redirects and only addresses within reach.
pub(crate) fn client_config(base: &ClientConfig, reach: &Reach) -> ClientConfig {
    ClientConfig {
        redirects: false,
        resolve_filter: (!reach.lan || reach.blocked.is_some()).then(|| {
            let reach = reach.clone();
            Arc::new(move |ip| reach.check(ip).is_ok()) as AddressFilter
        }),
        ..base.clone()
    }
}

/// Follows at most three redirects by hand, checking every host on the way.
pub(crate) async fn fetch(client: &HttpClient, reach: &Reach, url: &str) -> Option<(u16, Vec<u8>)> {
    let mut current = url::Url::parse(url).ok()?;
    for _ in 0..=MAX_REDIRECTS {
        host_allowed(current.host_str()?, reach).ok()?;
        let request = client.get(current.as_str(), &RequestOptions::default(), None);
        let mut response = client.send(request).await.ok()?;
        let status = response.status();
        if status.is_redirection() {
            let location = response.headers().get("location")?.to_str().ok()?;
            current = current.join(location).ok()?;
            continue;
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_BODY {
                return None;
            }
        }
        return Some((status.as_u16(), body));
    }
    None
}

/// What a tracker is told of us besides the torrent's own figures.
#[derive(Clone, Copy, Debug)]
pub(super) struct Us {
    pub peer_id: [u8; 20],
    pub port: u16,
    /// Tells the tracker it is still us after our address changed.
    pub secret: u32,
}

fn encoded(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for byte in bytes {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(byte) {
            out.push(char::from(*byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub(super) fn query(ask: &Ask, key: &HashKey, us: Us) -> String {
    let facts = ask.facts;
    let mut out = format!(
        "info_hash={}&peer_id={}&port={}&uploaded={}&downloaded={}&left={}&compact=1&numwant={}&key={:08X}\
         &supportcrypto=1",
        encoded(key),
        encoded(&us.peer_id),
        us.port,
        facts.uploaded,
        facts.downloaded,
        facts.left,
        ask.want,
        us.secret
    );
    let event = match ask.event {
        Event::Started => Some("started"),
        Event::Completed => Some("completed"),
        Event::Stopped => Some("stopped"),
        Event::None => facts.partial.then_some("paused"),
    };
    for (name, value) in [("event", event), ("trackerid", ask.tracker_id.as_deref())] {
        if let Some(value) = value {
            let _ = write!(out, "&{name}={value}");
        }
    }
    out
}

/// What an answer says and the peers in it; `Err` is a tracker that failed or refused.
pub(super) fn said(answer: Option<&(u16, Vec<u8>)>, at_ms: i64) -> Result<(Said, Vec<SocketAddr>), Heard> {
    let heard = heard::read(answer, at_ms);
    if heard.failure.is_some() {
        return Err(heard);
    }
    let Some(root) = answer.and_then(|(_, body)| bencode::parse(body, 8, 100_000).ok()) else {
        return Err(heard);
    };
    let wait = |key| {
        let seconds = root.get(key).and_then(Value::int)?;
        u64::try_from(seconds).ok().filter(|s| *s > 0).map(Duration::from_secs)
    };
    let said = Said {
        heard,
        interval: wait("interval"),
        min_interval: wait("min interval"),
        tracker_id: root.get("tracker id").and_then(Value::bytes).map(encoded),
    };
    Ok((said, peers::read(&root)))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::swarm::{Facts, Swarm};
    use super::*;

    fn ask(facts: Facts) -> Ask {
        let now = Instant::now();
        let mut swarm = Swarm::new(false, false);
        swarm.set_tiers(&[vec!["http://t.example/announce".into()]], |_| false, now);
        swarm.due(now, facts).remove(0)
    }

    #[test]
    fn a_tracker_is_told_everything() {
        let facts = Facts {
            running: true,
            left: 9,
            partial: true,
            ..Facts::default()
        };
        let us = Us {
            peer_id: *b"-SG0100-abcdefghijk~",
            port: 6881,
            secret: 0xab,
        };
        let mut key = [b'a'; 20];
        key[0] = 0xff;
        let first = ask(facts);
        let told = query(&first, &key, us);
        assert_eq!(
            told,
            "info_hash=%FFaaaaaaaaaaaaaaaaaaa&peer_id=-SG0100-abcdefghijk~&port=6881&uploaded=0&downloaded=0\
             &left=9&compact=1&numwant=200&key=000000AB&supportcrypto=1&event=started"
        );
        let later = Ask {
            event: Event::None,
            tracker_id: Some("x%2F".into()),
            ..first
        };
        assert!(query(&later, &key, us).ends_with("&event=paused&trackerid=x%2F"));
        let whole = Ask {
            facts: Facts {
                partial: false,
                ..facts
            },
            tracker_id: None,
            ..later
        };
        assert!(!query(&whole, &key, us).contains("event="));
    }

    #[test]
    fn an_answer_is_taken_apart() {
        let answer = |body: &[u8]| said(Some(&(200, body.to_vec())), 7);
        let (told, peers) = answer(
            b"d8:completei5e8:intervali60e12:min intervali30e5:peers6:\x01\x02\x03\x04\x1a\xe110:tracker id3:a/be",
        )
        .unwrap();
        assert_eq!(peers, ["1.2.3.4:6881".parse().unwrap()]);
        assert_eq!((told.heard.at_ms, told.heard.seeds), (7, Some(5)));
        assert_eq!(told.interval, Some(Duration::from_secs(60)));
        assert_eq!(told.min_interval, Some(Duration::from_secs(30)));
        assert_eq!(told.tracker_id.as_deref(), Some("a%2Fb"));
        let (told, _) = answer(b"d8:intervali-5e5:peers0:e").unwrap();
        assert_eq!(told.interval, None);
        let refused = answer(b"d14:failure reason4:busye").unwrap_err();
        assert_eq!(refused.failure.as_deref(), Some("busy"));
        assert!(said(None, 7).is_err());
    }
}
