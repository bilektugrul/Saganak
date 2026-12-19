//! The browsers installed on this computer, and what the extension offer and the settings page show for each.

use std::path::PathBuf;

use saganak_ipc::browsers::{self, Browser, Family};
use saganak_ipc::seen::Seen;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub browser: &'static Browser,
    /// The program, when known: it opens the Firefox add-on file.
    pub program: Option<PathBuf>,
}

/// The program a launch command names: `"C:\…\firefox.exe" -osint -url "%1"` → `C:\…\firefox.exe`.
pub fn program_of(command: &str) -> Option<PathBuf> {
    let c = command.trim();
    let path = if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        let lower = c.to_lowercase();
        lower
            .find(".exe")
            .map_or_else(|| c.split_whitespace().next().unwrap_or(""), |i| &c[..i + 4])
    };
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// The installed browsers from (display name, launch command) pairs, each once, in the table's order.
pub fn parse<N: AsRef<str>, C: AsRef<str>>(entries: &[(N, C)]) -> Vec<Installed> {
    let mut out: Vec<Installed> = Vec::new();
    for (name, command) in entries {
        // By name only: other Chromium browsers ship a "chrome.exe" too.
        let Some(browser) = browsers::by_name(name.as_ref()) else {
            continue;
        };
        if out.iter().any(|i| i.browser.key == browser.key) {
            continue;
        }
        out.push(Installed {
            browser,
            program: program_of(command.as_ref()),
        });
    }
    out.sort_by_key(|i| browsers::BROWSERS.iter().position(|b| b.key == i.browser.key));
    out
}

/// How the extension stands in one browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    Connected {
        version: Option<String>,
    },
    /// A newer extension release is out.
    Outdated {
        version: String,
        latest: String,
    },
    /// Not seen in this browser.
    Missing,
    /// Seen, but the browser can no longer start the helper.
    NeedsRepair,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub name: String,
    pub family: Family,
    pub browser: Option<&'static Browser>,
    pub program: Option<PathBuf>,
    pub state: RowState,
    /// When the extension last talked to the app from here, seconds since 1970.
    pub seen_at: Option<u64>,
    /// Seen too long ago to be sure it's still there.
    pub stale: bool,
}

const STALE: u64 = 60 * 24 * 60 * 60;

fn state(seen: &Seen, latest: Option<&str>, registered: bool) -> RowState {
    if !registered {
        return RowState::NeedsRepair;
    }
    match (&seen.extension, latest) {
        (Some(v), Some(l)) if saganak_service::is_newer(l, v) => RowState::Outdated {
            version: v.clone(),
            latest: l.to_owned(),
        },
        (v, _) => RowState::Connected { version: v.clone() },
    }
}

/// One row per installed browser, plus browsers the extension was seen in that look uninstalled; browsers still
/// to set up first, then by name.
pub fn rows(
    installed: &[Installed],
    seen: &[Seen],
    latest: Option<&str>,
    now: u64,
    registered: impl Fn(Family) -> bool,
) -> Vec<Row> {
    let row = |key: &str, name: &str, family, browser, program: Option<PathBuf>| {
        let s = seen.iter().find(|s| s.key == key);
        Row {
            key: key.to_owned(),
            name: name.to_owned(),
            family,
            browser,
            program,
            state: s.map_or(RowState::Missing, |s| state(s, latest, registered(family))),
            seen_at: s.map(|s| s.at),
            stale: s.is_some_and(|s| now.saturating_sub(s.at) > STALE),
        }
    };
    let mut out: Vec<Row> = installed
        .iter()
        .map(|i| {
            row(
                i.browser.key,
                i.browser.name,
                i.browser.family,
                Some(i.browser),
                i.program.clone(),
            )
        })
        .collect();
    for s in seen {
        if !out.iter().any(|r| r.key == s.key) {
            out.push(row(&s.key, &s.name, s.family, browsers::by_key(&s.key), None));
        }
    }
    out.sort_by_key(|r| (matches!(r.state, RowState::Connected { .. }), r.name.to_lowercase()));
    out
}

/// Whether to offer the extension at start: asked for, not a portable copy, a browser it supports is here, and the
/// extension was never seen in any browser.
pub fn worth_offering(rows: &[Row], seen_any: bool, wanted: bool, portable: bool) -> bool {
    wanted && !portable && !seen_any && rows.iter().any(|r| r.browser.is_some())
}

/// Looks the browsers up; slow enough (registry or disk) to run off the interface thread.
pub fn scan() -> Vec<Installed> {
    parse(&crate::os::browsers::entries())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_program_from_a_launch_command() {
        assert_eq!(
            program_of(r#""C:\Program Files\Mozilla Firefox\firefox.exe" -osint -url "%1""#),
            Some(PathBuf::from(r"C:\Program Files\Mozilla Firefox\firefox.exe"))
        );
        assert_eq!(
            program_of(r"C:\Program Files\Opera\launcher.exe --single-argument %1"),
            Some(PathBuf::from(r"C:\Program Files\Opera\launcher.exe"))
        );
        assert_eq!(
            program_of("/usr/bin/firefox %u"),
            Some(PathBuf::from("/usr/bin/firefox"))
        );
        assert_eq!(program_of("  "), None);
    }

    #[test]
    fn lists_each_browser_once_in_table_order() {
        let found = parse(&[
            ("Google Chrome", r#""C:\Chrome\chrome.exe""#),
            ("Mozilla Firefox", r#""C:\Firefox\firefox.exe" -osint"#),
            ("Google Chrome", r#""C:\Other\chrome.exe""#),
            ("Internet Explorer", r#""C:\IE\iexplore.exe""#),
            ("Helium", r#""C:\Helium\chrome.exe""#),
        ]);
        let keys: Vec<_> = found.iter().map(|i| i.browser.key).collect();
        assert_eq!(keys, ["firefox", "chrome"]);
        assert_eq!(found[1].program, Some(PathBuf::from(r"C:\Chrome\chrome.exe")));
    }

    fn seen(key: &str, family: Family, version: &str, at: u64) -> Seen {
        Seen {
            key: key.into(),
            name: browsers::by_key(key).map_or(key, |b| b.name).into(),
            family,
            extension: Some(version.into()),
            at,
        }
    }

    fn installed(keys: &[&str]) -> Vec<Installed> {
        keys.iter()
            .map(|k| Installed {
                browser: browsers::by_key(k).unwrap(),
                program: None,
            })
            .collect()
    }

    #[test]
    fn makes_a_row_per_browser_with_its_state() {
        let seen = [
            seen("firefox", Family::Gecko, "0.3.0", 100),
            seen("other:thorium", Family::Chromium, "0.3.1", 100),
        ];
        let rows = rows(
            &installed(&["firefox", "chrome", "edge"]),
            &seen,
            Some("0.3.1"),
            200,
            |_| true,
        );
        let view: Vec<_> = rows.iter().map(|r| (r.key.as_str(), r.state.clone())).collect();
        assert_eq!(
            view,
            [
                ("chrome", RowState::Missing),
                ("edge", RowState::Missing),
                (
                    "firefox",
                    RowState::Outdated {
                        version: "0.3.0".into(),
                        latest: "0.3.1".into()
                    }
                ),
                (
                    "other:thorium",
                    RowState::Connected {
                        version: Some("0.3.1".into())
                    }
                ),
            ]
        );
        let broken = rows_for_repair();
        assert_eq!(broken[0].state, RowState::NeedsRepair);
    }

    fn rows_for_repair() -> Vec<Row> {
        rows(
            &installed(&["chrome"]),
            &[seen("chrome", Family::Chromium, "0.3.0", 5)],
            None,
            STALE + 10,
            |f| f == Family::Gecko,
        )
    }

    #[test]
    fn an_old_sighting_is_stale() {
        assert!(rows_for_repair()[0].stale);
    }

    #[test]
    fn newer_versions_compare_by_number() {
        let rows = rows(
            &installed(&["firefox"]),
            &[seen("firefox", Family::Gecko, "0.9.0", 1)],
            Some("0.10.0"),
            1,
            |_| true,
        );
        assert!(matches!(rows[0].state, RowState::Outdated { .. }));
    }

    #[test]
    fn offers_only_when_never_seen_anywhere() {
        let edge_only = rows(&installed(&["edge"]), &[], None, 1, |_| true);
        assert!(worth_offering(&edge_only, false, true, false));
        assert!(
            !worth_offering(&edge_only, true, true, false),
            "seen in Firefox: no offer for Edge"
        );
        assert!(!worth_offering(&edge_only, false, true, true), "portable copy");
        assert!(!worth_offering(&edge_only, false, false, false), "turned off");
        assert!(!worth_offering(&[], false, true, false), "no browser");
    }

    #[test]
    #[ignore = "reads this computer's browsers"]
    fn scans_this_computer() {
        for i in scan() {
            println!("{} {:?}", i.browser.name, i.program);
        }
    }
}
