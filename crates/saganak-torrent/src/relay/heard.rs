//! What a tracker answered last.

use crate::bencode;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// When the tracker answered, or failed to; Unix milliseconds.
    pub at_ms: i64,
    /// Why the announce failed: the tracker's own words, or the HTTP status.
    pub failure: Option<String>,
    pub warning: Option<String>,
    pub seeds: Option<u32>,
    pub leechers: Option<u32>,
    pub downloaded: Option<u32>,
}

pub fn read(answer: Option<&(u16, Vec<u8>)>, at_ms: i64) -> Heard {
    let heard = Heard {
        at_ms,
        ..Heard::default()
    };
    let Some((status, body)) = answer else {
        return Heard {
            failure: Some("no answer".into()),
            ..heard
        };
    };
    let Ok(root) = bencode::parse(body, 8, 100_000) else {
        return Heard {
            failure: Some(if *status == 200 {
                "unreadable answer".into()
            } else {
                format!("HTTP {status}")
            }),
            ..heard
        };
    };
    let text = |key| root.get(key).and_then(bencode::Value::text);
    let count = |key| {
        root.get(key)
            .and_then(bencode::Value::int)
            .and_then(|n| u32::try_from(n).ok())
    };
    Heard {
        failure: text("failure reason").or_else(|| (*status != 200).then(|| format!("HTTP {status}"))),
        warning: text("warning message"),
        seeds: count("complete"),
        leechers: count("incomplete"),
        downloaded: count("downloaded"),
        ..heard
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read() {
        let hear = |status, body: &[u8]| read(Some(&(status, body.to_vec())), 7);
        let ok = hear(200, b"d8:completei5e10:incompletei2e8:intervali60e5:peers0:e");
        assert_eq!(
            (ok.at_ms, ok.seeds, ok.leechers, ok.failure),
            (7, Some(5), Some(2), None)
        );
        let refused = hear(200, b"d14:failure reason9:not knowne");
        assert_eq!(refused.failure.as_deref(), Some("not known"));
        assert_eq!(hear(503, b"<html>").failure.as_deref(), Some("HTTP 503"));
        assert_eq!(hear(200, b"<html>").failure.as_deref(), Some("unreadable answer"));
        assert_eq!(read(None, 7).failure.as_deref(), Some("no answer"));
    }
}
