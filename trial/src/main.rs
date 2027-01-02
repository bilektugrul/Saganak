//! Measures the torrent engines against each other; `run.sh` says how, `scenarios.py` what.

mod peers;
mod rqbit;

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use saganak_testkit::swarm::Served;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["make", total, piece, seed, torrent, ref data @ ..] => {
            make(&made_up(total, piece, seed), torrent, data.first())
        }
        ["peers", list] => peers::run(list).await,
        ["rqbit", plan, rows] => rqbit::run(&Plan::read(plan), rows).await,
        _ => panic!("make <bytes> <piece> <seed> <torrent> [data] | peers <list> | rqbit <plan> <rows>"),
    }
}

fn number<T: std::str::FromStr>(text: &str) -> T {
    text.parse().ok().unwrap_or_else(|| panic!("{text} isn't a number"))
}

fn made_up(total: &str, piece: &str, seed: &str) -> Arc<Served> {
    Served::made_up(number(total), number(piece), number(seed))
}

fn make(content: &Served, torrent: &str, data: Option<&&str>) {
    std::fs::write(torrent, content.torrent()).expect("the torrent is written");
    if let Some(path) = data {
        let mut file = std::io::BufWriter::new(std::fs::File::create(path).expect("a data file"));
        content.write(&mut file).expect("the data is written");
    }
}

/// What an engine is to do, one thing a line; lines only the other engine understands are left out.
pub struct Plan {
    pub out: String,
    pub seconds: u64,
    /// Goes on until the time is over, also when everything is here.
    pub stays: bool,
    /// The files are there already and get checked.
    pub present: bool,
    pub torrents: Vec<(String, Vec<String>)>,
}

impl Plan {
    fn read(path: &str) -> Self {
        let mut plan = Self {
            out: String::new(),
            seconds: 60,
            stays: false,
            present: false,
            torrents: Vec::new(),
        };
        for line in std::fs::read_to_string(path).expect("a plan").lines() {
            let mut words = line.split_whitespace().map(str::to_owned);
            match (words.next().as_deref(), words.next()) {
                (Some("out"), Some(out)) => plan.out = out,
                (Some("seconds"), Some(seconds)) => plan.seconds = number(&seconds),
                (Some("stays"), None) => plan.stays = true,
                (Some("present"), None) => plan.present = true,
                (Some("torrent"), Some(torrent)) => plan.torrents.push((torrent, words.collect())),
                _ => {}
            }
        }
        plan
    }
}

/// One line for each look, about two a second.
#[derive(Default)]
pub struct Row {
    pub have: u64,
    pub down_bps: u64,
    pub connected: u32,
    pub connecting: u32,
}

pub struct Rows {
    start: Instant,
    path: String,
    text: String,
}

impl Rows {
    pub const LONGEST: Duration = Duration::from_secs(1);

    pub fn new(path: &str) -> Self {
        Self {
            start: Instant::now(),
            path: path.to_owned(),
            text: String::new(),
        }
    }

    pub fn age(&self) -> Duration {
        self.start.elapsed()
    }

    pub fn add(&mut self, row: &Row) {
        let (ms, at) = (self.age().as_millis(), unix_ms());
        let (cpu_ms, rss) = (cpu_ms(), rss());
        let Row {
            have,
            down_bps,
            connected,
            connecting,
        } = row;
        let _ = writeln!(
            self.text,
            r#"{{"ms": {ms}, "at": {at}, "have": {have}, "down_bps": {down_bps}, "connected": {connected}, "connecting": {connecting}, "cpu_ms": {cpu_ms}, "rss": {rss}}}"#
        );
    }

    pub fn write(&self) {
        std::fs::write(Path::new(&self.path), &self.text).expect("the rows are written");
    }
}

pub fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_millis()
}

/// The time this process had a processor; the kernel counts it in hundredths of a second.
fn cpu_ms() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // The name in brackets may hold blanks.
    let rest = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
    rest.split_whitespace()
        .skip(11)
        .take(2)
        .map(|n| number::<u64>(n) * 10)
        .sum()
}

fn rss() -> u64 {
    let pages = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    pages.split_whitespace().nth(1).map_or(0, |n| number::<u64>(n) * 4096)
}
