use std::fmt::Write as _;
use std::sync::LazyLock;

use regex::Regex;
use roxmltree::{Document, Node};

use crate::hls::resolve;
use crate::model::{ByteRange, Init, Segment};

pub const MIME: &str = "application/dash+xml";

/// A representation: either its segments are listed (with an init segment when present), or it's one file
/// (`SegmentBase`) that is split into ranges by size when downloaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Representation {
    pub id: Option<String>,
    pub bandwidth: u64,
    pub width: u32,
    pub height: u32,
    pub mime_type: Option<String>,
    pub codecs: Option<String>,
    pub init: Option<Init>,
    pub segments: Vec<Segment>,
    pub file: Option<String>,
    pub duration: f64,
    pub protected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Adaptation {
    /// "video", "audio", "text" or "image".
    pub kind: Option<String>,
    pub language: Option<String>,
    pub label: Option<String>,
    pub main: bool,
    pub representations: Vec<Representation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Period {
    pub duration: Option<f64>,
    pub adaptations: Vec<Adaptation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub dynamic: bool,
    pub duration: Option<f64>,
    pub periods: Vec<Period>,
}

static ROOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<([A-Za-z0-9_.-]+:)?MPD[\s>/]").expect("valid pattern"));

pub fn is_manifest(text: &str) -> bool {
    text.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n'])
        .starts_with('<')
        && ROOT.is_match(text)
}

#[allow(clippy::case_sensitive_file_extension_comparisons)]
pub fn looks_like_dash(url: &str, mime: Option<&str>) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    path.ends_with(".mpd") || mime.is_some_and(|m| m.to_ascii_lowercase().contains("dash+xml"))
}

static DURATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^P(?:([\d.]+)Y)?(?:([\d.]+)M)?(?:([\d.]+)W)?(?:([\d.]+)D)?(?:T(?:([\d.]+)H)?(?:([\d.]+)M)?(?:([\d.]+)S)?)?$",
    )
    .expect("valid pattern")
});

/// ISO 8601 duration ("PT1H2M3.5S") in seconds.
pub fn parse_duration(text: Option<&str>) -> Option<f64> {
    let caps = DURATION.captures(text?.trim())?;
    let units = [
        365.0 * 86400.0,
        30.0 * 86400.0,
        7.0 * 86400.0,
        86400.0,
        3600.0,
        60.0,
        1.0,
    ];
    Some(
        units
            .iter()
            .enumerate()
            .map(|(i, unit)| {
                caps.get(i + 1)
                    .and_then(|m| m.as_str().parse::<f64>().ok())
                    .unwrap_or(0.0)
                    * unit
            })
            .sum(),
    )
}

static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$(RepresentationID|Number|Bandwidth|Time|SubNumber)?(?:%0?(\d+)([dxX]))?\$").expect("valid pattern")
});

/// Fills `$RepresentationID$`, `$Number%05d$` and the like in a `SegmentTemplate` address; `$$` becomes `$`.
pub fn fill_template(
    template: &str,
    id: Option<&str>,
    bandwidth: u64,
    number: Option<u64>,
    time: Option<u64>,
) -> String {
    IDENTIFIER
        .replace_all(template, |caps: &regex::Captures<'_>| {
            let value = match caps.get(1).map(|m| m.as_str()) {
                None => return "$".to_owned(),
                Some("RepresentationID") => return id.unwrap_or_default().to_owned(),
                Some("Number") => number,
                Some("Bandwidth") => Some(bandwidth),
                Some("Time") => time,
                Some(_) => None,
            };
            let Some(value) = value else { return caps[0].to_owned() };
            let width: usize = caps.get(2).and_then(|w| w.as_str().parse().ok()).unwrap_or(0);
            let mut out = String::new();
            let _ = match caps.get(3).map(|m| m.as_str()) {
                Some("x") => write!(out, "{value:0width$x}"),
                Some("X") => write!(out, "{value:0width$X}"),
                _ => write!(out, "{value:0width$}"),
            };
            out
        })
        .into_owned()
}

fn elements<'a, 'i>(node: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    node.children()
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &'a str) -> Option<Node<'a, 'i>> {
    elements(node, name).next()
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute(name).filter(|v| !v.is_empty())
}

fn number<T: std::str::FromStr>(node: Node<'_, '_>, name: &str) -> Option<T> {
    attr(node, name).and_then(|v| v.trim().parse().ok())
}

fn base_of(node: Node<'_, '_>, parent: &str) -> String {
    child(node, "BaseURL")
        .and_then(|b| b.text())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map_or_else(|| parent.to_owned(), |t| resolve(parent, t))
}

fn parse_range(text: Option<&str>) -> Option<ByteRange> {
    let (a, b) = text?.split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// Same-named elements from the period, adaptation set and representation; lower levels win.
struct Layered<'a, 'i>(Vec<Node<'a, 'i>>);

impl<'a, 'i> Layered<'a, 'i> {
    fn of(chain: &[Node<'a, 'i>], name: &'a str) -> Self {
        Self(chain.iter().filter_map(|n| child(*n, name)).collect())
    }

    fn present(&self) -> bool {
        !self.0.is_empty()
    }

    fn attr(&self, name: &str) -> Option<&'a str> {
        self.0.iter().rev().find_map(|n| attr(*n, name))
    }

    fn number<T: std::str::FromStr>(&self, name: &str) -> Option<T> {
        self.attr(name).and_then(|v| v.trim().parse().ok())
    }

    fn child(&self, name: &'a str) -> Option<Node<'a, 'i>> {
        self.0.iter().rev().find_map(|n| child(*n, name))
    }
}

pub fn parse(text: &str, base_url: &str) -> Result<Manifest, String> {
    let doc = Document::parse(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Could not read the DASH manifest: {e}"))?;
    let root = doc.root_element();
    let dynamic = attr(root, "type") == Some("dynamic");
    let total = parse_duration(attr(root, "mediaPresentationDuration"));
    let mpd_base = base_of(root, base_url);
    let period_nodes: Vec<Node<'_, '_>> = elements(root, "Period").collect();
    let mut periods = Vec::new();
    for (i, p) in period_nodes.iter().enumerate() {
        let start = parse_duration(attr(*p, "start")).unwrap_or(0.0);
        let next_start = period_nodes.get(i + 1).and_then(|n| parse_duration(attr(*n, "start")));
        let duration = parse_duration(attr(*p, "duration"))
            .or_else(|| next_start.map(|n| n - start))
            .or_else(|| total.map(|t| t - start));
        periods.push(parse_period(*p, &base_of(*p, &mpd_base), duration)?);
    }
    Ok(Manifest {
        dynamic,
        duration: total,
        periods,
    })
}

fn parse_period(period: Node<'_, '_>, base: &str, duration: Option<f64>) -> Result<Period, String> {
    let mut adaptations = Vec::new();
    for set in elements(period, "AdaptationSet") {
        let set_base = base_of(set, base);
        let set_protected = child(set, "ContentProtection").is_some();
        let mut reps = Vec::new();
        for rep in elements(set, "Representation") {
            let mut parsed = parse_representation(rep, set, &base_of(rep, &set_base), &[period, set, rep], duration)?;
            parsed.protected |= set_protected;
            reps.push(parsed);
        }
        let mime = attr(set, "mimeType")
            .map(str::to_owned)
            .or_else(|| reps.iter().find_map(|r| r.mime_type.clone()));
        let codecs = attr(set, "codecs")
            .map(str::to_owned)
            .or_else(|| reps.iter().find_map(|r| r.codecs.clone()));
        let kind = attr(set, "contentType")
            .map(str::to_owned)
            .or_else(|| mime.as_deref().and_then(|m| m.split('/').next()).map(str::to_owned))
            .or_else(|| kind_of_codecs(codecs.as_deref()).map(str::to_owned));
        adaptations.push(Adaptation {
            kind,
            language: attr(set, "lang").map(str::to_owned),
            label: child(set, "Label")
                .and_then(|l| l.text())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            main: elements(set, "Role").any(|r| attr(r, "value") == Some("main")),
            representations: reps,
        });
    }
    Ok(Period { duration, adaptations })
}

fn kind_of_codecs(codecs: Option<&str>) -> Option<&'static str> {
    let c = codecs?.to_ascii_lowercase();
    if ["avc", "hvc", "hev", "vp0", "vp9", "av01", "dvh"]
        .iter()
        .any(|p| c.starts_with(p))
    {
        Some("video")
    } else if ["mp4a", "opus", "ac-3", "ec-3", "flac", "vorbis"]
        .iter()
        .any(|p| c.starts_with(p))
    {
        Some("audio")
    } else {
        None
    }
}

fn parse_representation(
    rep: Node<'_, '_>,
    set: Node<'_, '_>,
    base: &str,
    chain: &[Node<'_, '_>],
    period_duration: Option<f64>,
) -> Result<Representation, String> {
    let empty = Representation {
        id: attr(rep, "id").map(str::to_owned),
        bandwidth: number(rep, "bandwidth").unwrap_or(0),
        width: number(rep, "width").or_else(|| number(set, "width")).unwrap_or(0),
        height: number(rep, "height").or_else(|| number(set, "height")).unwrap_or(0),
        mime_type: attr(rep, "mimeType")
            .or_else(|| attr(set, "mimeType"))
            .map(str::to_owned),
        codecs: attr(rep, "codecs").or_else(|| attr(set, "codecs")).map(str::to_owned),
        init: None,
        segments: Vec::new(),
        file: None,
        duration: period_duration.unwrap_or(0.0),
        protected: child(rep, "ContentProtection").is_some(),
    };
    let template = Layered::of(chain, "SegmentTemplate");
    let list = Layered::of(chain, "SegmentList");
    if template.present() {
        return from_template(empty, &template, base, period_duration);
    }
    if list.present() {
        return Ok(from_list(empty, &list, base));
    }
    let segment_base = Layered::of(chain, "SegmentBase");
    let init = segment_base.child("Initialization").and_then(|i| {
        attr(i, "sourceURL").map(|u| Init {
            url: resolve(base, u),
            range: parse_range(attr(i, "range")),
        })
    });
    Ok(Representation {
        init,
        file: Some(base.to_owned()),
        ..empty
    })
}

/// `SegmentTimeline`: each `S` has `t` (start), `d` (duration) and `r` (repeats; -1 means until the next `S` or the
/// period's end). Returns (start, duration) pairs.
fn timeline(
    node: Node<'_, '_>,
    timescale: u64,
    start: u64,
    period_duration: Option<f64>,
) -> Result<Vec<(u64, u64)>, String> {
    let items: Vec<Node<'_, '_>> = elements(node, "S").collect();
    let mut out = Vec::new();
    let mut t = start;
    for (i, s) in items.iter().enumerate() {
        t = number(*s, "t").unwrap_or(t);
        let Some(d) = number::<u64>(*s, "d").filter(|d| *d > 0) else {
            continue;
        };
        let r: i64 = number(*s, "r").unwrap_or(0);
        let count = if let Ok(r) = u64::try_from(r) {
            r + 1
        } else {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let end = items
                .get(i + 1)
                .and_then(|n| number::<u64>(*n, "t"))
                .or_else(|| period_duration.map(|p| start + (p * timescale as f64) as u64))
                .ok_or("Segment count is unclear in the DASH manifest")?;
            end.saturating_sub(t).div_ceil(d)
        };
        for _ in 0..count {
            out.push((t, d));
            t += d;
        }
    }
    Ok(out)
}

#[allow(clippy::cast_precision_loss)]
fn seconds(ticks: u64, timescale: u64) -> f64 {
    ticks as f64 / timescale as f64
}

fn from_template(
    rep: Representation,
    template: &Layered<'_, '_>,
    base: &str,
    period_duration: Option<f64>,
) -> Result<Representation, String> {
    let timescale = template.number::<u64>("timescale").filter(|t| *t > 0).unwrap_or(1);
    let start_number = template.number::<u64>("startNumber").unwrap_or(1);
    let offset = template.number::<u64>("presentationTimeOffset").unwrap_or(0);
    let media = template
        .attr("media")
        .ok_or("The DASH manifest has no segment address")?;
    let init_template = template
        .attr("initialization")
        .or_else(|| template.child("Initialization").and_then(|i| attr(i, "sourceURL")));
    let id = rep.id.as_deref();
    let init = init_template.map(|t| Init {
        url: resolve(base, &fill_template(t, id, rep.bandwidth, None, None)),
        range: None,
    });
    let times = if let Some(node) = template.child("SegmentTimeline") {
        timeline(node, timescale, offset, period_duration)?
    } else {
        let d = template
            .number::<u64>("duration")
            .filter(|d| *d > 0)
            .ok_or("The DASH manifest has no segment duration")?;
        let count = if let Some(end) = template.number::<u64>("endNumber") {
            (end + 1).saturating_sub(start_number)
        } else {
            let total = period_duration.ok_or("The DASH manifest has no duration")?;
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let count = (total * timescale as f64 / d as f64).ceil().max(0.0) as u64;
            count
        };
        (0..count).map(|i| (offset + i * d, d)).collect()
    };
    let segments: Vec<Segment> = times
        .iter()
        .enumerate()
        .map(|(i, (t, d))| {
            let number = start_number + i as u64;
            Segment {
                url: resolve(base, &fill_template(media, id, rep.bandwidth, Some(number), Some(*t))),
                duration: seconds(*d, timescale),
                sequence: number,
                key: None,
                range: None,
            }
        })
        .collect();
    let duration = segments.iter().map(|s| s.duration).sum();
    Ok(Representation {
        init,
        segments,
        duration,
        ..rep
    })
}

fn from_list(rep: Representation, list: &Layered<'_, '_>, base: &str) -> Representation {
    let timescale = list.number::<u64>("timescale").filter(|t| *t > 0).unwrap_or(1);
    let start_number = list.number::<u64>("startNumber").unwrap_or(1);
    let d = list.number::<u64>("duration").unwrap_or(0);
    let times = list
        .child("SegmentTimeline")
        .and_then(|t| timeline(t, timescale, 0, None).ok());
    let init = list.child("Initialization").map(|i| Init {
        url: attr(i, "sourceURL").map_or_else(|| base.to_owned(), |u| resolve(base, u)),
        range: parse_range(attr(i, "range")),
    });
    let urls: Vec<Node<'_, '_>> = list
        .0
        .iter()
        .rev()
        .find(|n| child(**n, "SegmentURL").is_some())
        .map_or_default(|n| elements(*n, "SegmentURL").collect());
    let segments: Vec<Segment> = urls
        .iter()
        .enumerate()
        .map(|(i, u)| Segment {
            url: attr(*u, "media").map_or_else(|| base.to_owned(), |m| resolve(base, m)),
            duration: seconds(times.as_ref().and_then(|t| t.get(i)).map_or(d, |t| t.1), timescale),
            sequence: start_number + i as u64,
            key: None,
            range: parse_range(attr(*u, "mediaRange")),
        })
        .collect();
    let total: f64 = segments.iter().map(|s| s.duration).sum();
    let duration = if total > 0.0 { total } else { rep.duration };
    Representation {
        init,
        segments,
        duration,
        ..rep
    }
}

type Pick<'a> = (&'a Representation, &'a Adaptation);

/// The period's best video representation and the best representation of each audio set, main audio first.
pub(crate) fn pick(period: &Period) -> (Option<Pick<'_>>, Vec<Pick<'_>>) {
    let video = period
        .adaptations
        .iter()
        .filter(|a| a.kind.as_deref() == Some("video"))
        .flat_map(|a| a.representations.iter().map(move |r| (r, a)))
        .max_by_key(|(r, _)| (r.height, r.bandwidth));
    let mut audio: Vec<(&Representation, &Adaptation)> = period
        .adaptations
        .iter()
        .filter(|a| a.kind.as_deref() == Some("audio"))
        .filter_map(|a| a.representations.iter().max_by_key(|r| r.bandwidth).map(|r| (r, a)))
        .collect();
    audio.sort_by_key(|(_, a)| !a.main);
    (video, audio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_templates_and_durations() {
        assert_eq!(
            fill_template("$RepresentationID$/s-$Number%05d$.m4s", Some("v1"), 0, Some(7), None),
            "v1/s-00007.m4s"
        );
        assert_eq!(
            fill_template("t$Time$-$Bandwidth$-$$", None, 800, None, Some(90)),
            "t90-800-$"
        );
        assert_eq!(fill_template("$Number%04x$", None, 0, Some(255), None), "00ff");
        assert_eq!(parse_duration(Some("PT1H2M3.5S")), Some(3723.5));
        assert_eq!(parse_duration(Some("P1DT1S")), Some(86401.0));
        assert_eq!(parse_duration(Some("nope")), None);
    }
}
