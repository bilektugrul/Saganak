//! A torrent's tracker tiers: its own, the user's extra ones and the ones they removed.

use std::collections::HashSet;

/// librqbit announces to every tracker at once, so a public torrent's list is cut here; each announce shows the
/// user's address to that tracker.
pub const MAX_TRACKERS: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackerScheme {
    Http,
    Https,
    Udp,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadLine {
    /// 1-based.
    pub line: usize,
    pub text: String,
}

pub fn scheme(url: &str) -> TrackerScheme {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("http://") {
        TrackerScheme::Http
    } else if lower.starts_with("https://") {
        TrackerScheme::Https
    } else if lower.starts_with("udp://") {
        TrackerScheme::Udp
    } else {
        TrackerScheme::Other
    }
}

/// The tracker's host name, lower case, without the port.
pub fn host(url: &str) -> Option<String> {
    let rest = url.trim().split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The form two addresses of the same tracker share: lower-case scheme and host, no default port.
fn normalize(url: &str) -> String {
    let url = url.trim();
    let Some((scheme_part, rest)) = url.split_once("://") else {
        return url.to_ascii_lowercase();
    };
    let scheme_part = scheme_part.to_ascii_lowercase();
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(cut);
    let mut authority = authority.to_ascii_lowercase();
    let default = match scheme_part.as_str() {
        "http" => Some(":80"),
        "https" => Some(":443"),
        _ => None,
    };
    if let Some(port) = default
        && authority.ends_with(port)
    {
        authority.truncate(authority.len() - port.len());
    }
    format!("{scheme_part}://{authority}{tail}")
}

/// The tiers to announce to. A private torrent takes no extra trackers; the user adds one to it by changing `own`.
pub fn merge(own: &[Vec<String>], extra: &[Vec<String>], removed: &[String], private: bool) -> Vec<Vec<String>> {
    let removed: HashSet<String> = removed.iter().map(|r| normalize(r)).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut count = 0;
    let mut out = Vec::new();
    let tiers = own.iter().chain(if private { [].iter() } else { extra.iter() });
    for tier in tiers {
        let mut kept = Vec::new();
        for url in tier {
            let key = normalize(url);
            if url.trim().is_empty() || removed.contains(&key) || !seen.insert(key) {
                continue;
            }
            if !private && count >= MAX_TRACKERS {
                break;
            }
            kept.push(url.trim().to_owned());
            count += 1;
        }
        if !kept.is_empty() {
            out.push(kept);
        }
    }
    out
}

/// One address per line; a blank line starts a new tier. Lines that aren't tracker addresses are reported.
pub fn parse_text(text: &str) -> (Vec<Vec<String>>, Vec<BadLine>) {
    let mut tiers: Vec<Vec<String>> = Vec::new();
    let mut bad = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            if !current.is_empty() {
                tiers.push(std::mem::take(&mut current));
            }
        } else if scheme(line) == TrackerScheme::Other || host(line).is_none() {
            bad.push(BadLine {
                line: i + 1,
                text: line.to_owned(),
            });
        } else {
            current.push(line.to_owned());
        }
    }
    if !current.is_empty() {
        tiers.push(current);
    }
    (tiers, bad)
}

pub fn to_text(tiers: &[Vec<String>]) -> String {
    tiers.iter().map(|t| t.join("\n")).collect::<Vec<_>>().join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiers(t: &[&[&str]]) -> Vec<Vec<String>> {
        t.iter()
            .map(|tier| tier.iter().map(|s| (*s).to_owned()).collect())
            .collect()
    }

    #[test]
    fn merges_dedupes_and_removes() {
        let own = tiers(&[
            &["http://T.example:80/announce", "udp://u.example:6969"],
            &["https://s.example/a"],
        ]);
        let extra = tiers(&[&["http://t.example/announce", "udp://new.example:1"], &["  "]]);
        let removed = vec!["UDP://u.example:6969".to_owned()];
        assert_eq!(
            merge(&own, &extra, &removed, false),
            tiers(&[
                &["http://T.example:80/announce"],
                &["https://s.example/a"],
                &["udp://new.example:1"]
            ])
        );
        assert_eq!(
            merge(&own, &extra, &[], true),
            tiers(&[
                &["http://T.example:80/announce", "udp://u.example:6969"],
                &["https://s.example/a"]
            ])
        );
    }

    #[test]
    fn public_lists_are_cut_private_ones_are_not() {
        let many: Vec<Vec<String>> = (0..80).map(|i| vec![format!("udp://t{i}.example:1")]).collect();
        let public: usize = merge(&many, &[], &[], false).iter().map(Vec::len).sum();
        assert_eq!(public, MAX_TRACKERS);
        assert_eq!(merge(&many, &[], &[], false)[0][0], "udp://t0.example:1");
        let private: usize = merge(&many, &[], &[], true).iter().map(Vec::len).sum();
        assert_eq!(private, 80);
    }

    #[test]
    fn text_round_trip_and_bad_lines() {
        let (parsed, bad) = parse_text("http://a/ann\nudp://b:1\n\n\nhttps://c/x\nnot a url\nftp://d/e\n");
        assert_eq!(parsed, tiers(&[&["http://a/ann", "udp://b:1"], &["https://c/x"]]));
        assert_eq!(bad.iter().map(|b| b.line).collect::<Vec<_>>(), [6, 7]);
        assert_eq!(parse_text(&to_text(&parsed)).0, parsed);
    }

    #[test]
    fn schemes_and_hosts() {
        assert_eq!(scheme("UDP://x:1"), TrackerScheme::Udp);
        assert_eq!(scheme("wss://x"), TrackerScheme::Other);
        assert_eq!(
            host("http://User:pw@Tracker.Example:8080/a?passkey=1").as_deref(),
            Some("tracker.example")
        );
        assert_eq!(host("udp://[2001:db8::1]:6969").as_deref(), Some("2001:db8::1"));
        assert_eq!(host("nonsense"), None);
    }
}
