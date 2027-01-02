//! What a tracker answered last.

use saganak_domain::bencode;
use saganak_domain::torrent::trackers::masked;

const WEEK_SECS: i64 = 604_800;
/// A tracker's words are cut here.
const LONGEST: usize = 300;
/// A word with this many letters and digits in a row may be somebody's key.
const KEY_LENGTH: usize = 20;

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
    /// When the engine asks it next; Unix milliseconds.
    pub next_ms: Option<i64>,
}

/// A tracker's words as they may be shown: without the private key an address or a word in them can hold.
pub(super) fn cleaned(text: &str) -> String {
    let word = |w: &str| {
        if w.contains("://") {
            masked(w)
        } else if w
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|run| run.len() >= KEY_LENGTH)
        {
            "…".to_owned()
        } else {
            w.to_owned()
        }
    };
    let words: Vec<String> = text.split_whitespace().map(word).collect();
    words.join(" ").chars().take(LONGEST).collect()
}

/// The engine waits this long after an answer; one without peers or an interval counts as failed there.
fn next_after(root: &bencode::Value<'_>, at_ms: i64) -> Option<i64> {
    let seconds = |key| root.get(key).and_then(bencode::Value::int);
    root.get("peers")?;
    let interval = seconds("interval")?;
    let wait = seconds("min interval").unwrap_or(interval);
    (1..=WEEK_SECS)
        .contains(&wait)
        .then(|| at_ms.saturating_add(wait * 1000))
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
    let text = |key| root.get(key).and_then(bencode::Value::text).map(|t| cleaned(&t));
    let count = |key| {
        root.get(key)
            .and_then(bencode::Value::int)
            .and_then(|n| u32::try_from(n).ok())
    };
    let failure = text("failure reason").or_else(|| (*status != 200).then(|| format!("HTTP {status}")));
    let next_ms = failure.is_none().then(|| next_after(&root, at_ms)).flatten();
    Heard {
        failure,
        next_ms,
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

    #[test]
    fn a_trackers_words_hold_no_key() {
        for (said, shown) in [
            ("not  known\n", "not known"),
            (
                "ask http://t.example/announce?passkey=0123456789abcdef instead",
                "ask http://t.example/announce?passkey=01…ef instead",
            ),
            ("passkey=0123456789abcdef0123 is wrong", "… is wrong"),
            ("come back in 1800 seconds", "come back in 1800 seconds"),
        ] {
            assert_eq!(cleaned(said), shown);
        }
        assert_eq!(cleaned(&"no ".repeat(400)).len(), LONGEST);
    }

    #[test]
    fn the_next_announce_follows_the_answer() {
        let next = |status, body: &[u8]| read(Some(&(status, body.to_vec())), 7).next_ms;
        assert_eq!(next(200, b"d8:intervali60e5:peers0:e"), Some(60_007));
        assert_eq!(next(200, b"d8:intervali60e12:min intervali30e5:peers0:e"), Some(30_007));
        for unknown in [
            b"d8:intervali60ee".as_slice(),
            b"d5:peers0:e",
            b"d8:intervali0e5:peers0:e",
            b"d8:intervali604801e5:peers0:e",
            b"d14:failure reason4:busy8:intervali60e5:peers0:e",
        ] {
            assert_eq!(next(200, unknown), None, "{}", String::from_utf8_lossy(unknown));
        }
        assert_eq!(next(503, b"d8:intervali60e5:peers0:e"), None);
    }
}
