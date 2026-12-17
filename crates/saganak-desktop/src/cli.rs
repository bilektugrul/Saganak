//! The command line: `saganak list`, `saganak pause 3 7`, `saganak resume all`, `saganak add <links>`. Commands go to
//! the running app through its pipe and print its answer.

use std::fmt::Write as _;

use saganak_domain::format;
use saganak_ipc::{DownloadInfo, Message};

pub const USAGE: &str = "\
Usage: saganak [command]

  saganak <links>               open the add window with the links
  saganak add <links>           the same
  saganak list                  list the downloads with their ids
  saganak pause <ids | all>     pause downloads
  saganak resume <ids | all>    resume downloads
  saganak retry <ids | all>     try failed downloads again
  saganak remove <ids | all>    remove downloads from the list (files stay)
  saganak help                  show this text

Commands other than add need Sağanak to be running.";

#[derive(Debug, PartialEq, Eq)]
pub enum Cli {
    Help,
    /// Open the add window with these links, starting the app if needed.
    Add(String),
    /// Ask the running app.
    Ask(Message),
    Wrong(String),
}

/// The command in `args`; `None` when they are only links (or nothing), as before the command line existed.
pub fn parse(args: &[String]) -> Option<Cli> {
    let (first, rest) = args.split_first()?;
    let ids = |rest: &[String]| -> Result<Vec<i64>, String> {
        match rest {
            [] => Err("say which downloads: their ids, or all".into()),
            [all] if all.eq_ignore_ascii_case("all") => Ok(Vec::new()),
            _ => rest
                .iter()
                .map(|r| r.parse::<i64>().map_err(|_| format!("not a download id: {r}")))
                .collect(),
        }
    };
    Some(match first.to_ascii_lowercase().as_str() {
        "help" | "--help" | "-h" | "/?" => Cli::Help,
        "add" => Cli::Add(rest.join("\n")),
        "list" | "ls" => Cli::Ask(Message::List),
        action @ ("pause" | "resume" | "retry" | "remove") => match ids(rest) {
            Ok(ids) => Cli::Ask(Message::Control {
                action: action.to_owned(),
                ids,
            }),
            Err(e) => Cli::Wrong(e),
        },
        _ => return None,
    })
}

/// The download list as a table.
pub fn table(downloads: &[DownloadInfo]) -> String {
    if downloads.is_empty() {
        return "No downloads.".into();
    }
    let mut out = format!(
        "{:>5}  {:<12} {:>6} {:>12}  {}\n",
        "ID", "STATUS", "DONE", "SPEED", "NAME"
    );
    for d in downloads {
        let done = d.total.filter(|t| *t > 0).map_or_else(
            || format::bytes(d.downloaded, '.'),
            |t| format!("{}%", d.downloaded.saturating_mul(100) / t),
        );
        let speed = if d.speed > 0 {
            format::speed(d.speed, false, '.')
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "{:>5}  {:<12} {:>6} {:>12}  {}",
            d.id,
            d.status.to_ascii_lowercase(),
            done,
            speed,
            d.name
        );
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn reads_commands_and_leaves_links_alone() {
        assert_eq!(parse(&args("https://a.com/x.iso")), None);
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&args("list")), Some(Cli::Ask(Message::List)));
        assert_eq!(
            parse(&args("pause 3 7")),
            Some(Cli::Ask(Message::Control {
                action: "pause".into(),
                ids: vec![3, 7]
            }))
        );
        assert_eq!(
            parse(&args("resume all")),
            Some(Cli::Ask(Message::Control {
                action: "resume".into(),
                ids: vec![]
            }))
        );
        assert!(matches!(parse(&args("remove")), Some(Cli::Wrong(_))));
        assert!(matches!(parse(&args("pause x")), Some(Cli::Wrong(_))));
        assert_eq!(
            parse(&args("add https://a.com/1 https://a.com/2")),
            Some(Cli::Add("https://a.com/1\nhttps://a.com/2".into()))
        );
    }

    #[test]
    fn prints_a_table() {
        let t = table(&[DownloadInfo {
            id: 4,
            name: "a.iso".into(),
            status: "DOWNLOADING".into(),
            downloaded: 50,
            total: Some(200),
            speed: 2 << 20,
            ..DownloadInfo::default()
        }]);
        assert!(
            t.contains("downloading") && t.contains("25%") && t.contains("a.iso"),
            "{t}"
        );
    }
}
