use serde::{Deserialize, Serialize};

use crate::download::{Download, StorageKind, StorageTarget};

/// How downloads from one site are made. Each set field replaces the matching default when a download is added; a
/// value the user chose in the add form wins over the rule.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteRule {
    /// A host such as `example.com`; it also covers its subdomains.
    pub site: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connections: Option<u16>,
    /// Bytes per second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<RuleFolder>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub browser_tls: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleFolder {
    pub kind: StorageKind,
    pub dir_ref: String,
}

/// What a download added without changes from the user looks like.
pub struct Defaults<'a> {
    pub connections: u16,
    pub storage_kind: StorageKind,
    pub storage_dir: Option<&'a str>,
    pub user_agent: &'a str,
}

impl SiteRule {
    pub fn new(site: &str) -> Self {
        Self {
            site: normalize(site),
            enabled: true,
            ..Self::default()
        }
    }

    pub fn matches(&self, host: &str) -> bool {
        let site = self.site.as_str();
        !site.is_empty()
            && (host.eq_ignore_ascii_case(site)
                || host.len() > site.len()
                    && host.as_bytes()[host.len() - site.len() - 1] == b'.'
                    && host[host.len() - site.len()..].eq_ignore_ascii_case(site))
    }

    /// Puts the rule's values in place of the download's defaults.
    pub fn apply(&self, d: &mut Download, defaults: &Defaults<'_>) {
        if let Some(n) = self.connections.filter(|_| d.connections == defaults.connections) {
            d.connections = n.clamp(1, 32);
        }
        if let Some(limit) = self.speed_limit.filter(|_| d.speed_limit == 0) {
            d.speed_limit = limit;
        }
        let default_agent = d
            .options
            .user_agent
            .as_deref()
            .is_none_or(|a| a.trim().is_empty() || a == defaults.user_agent);
        if let Some(agent) = self.user_agent.as_ref().filter(|_| default_agent) {
            d.options.user_agent = Some(agent.clone());
        }
        let no_referer = d.options.referer.as_deref().is_none_or(|r| r.trim().is_empty());
        if let Some(referer) = self.referer.as_ref().filter(|_| no_referer) {
            d.options.referer = Some(referer.clone());
        }
        let default_folder =
            d.storage.kind == defaults.storage_kind && d.storage.dir_ref.as_deref() == defaults.storage_dir;
        if let Some(folder) = self.folder.as_ref().filter(|_| default_folder) {
            d.storage = StorageTarget {
                kind: folder.kind,
                dir_ref: Some(folder.dir_ref.clone()),
                ..d.storage.clone()
            };
        }
        d.options.browser_tls |= self.browser_tls;
    }
}

/// The enabled rule for a link's host; the most specific one when several cover it.
pub fn rule_for<'a>(rules: &'a [SiteRule], url: &str) -> Option<&'a SiteRule> {
    let host = url::Url::parse(url).ok()?.host_str()?.to_owned();
    rules
        .iter()
        .filter(|r| r.enabled && r.matches(&host))
        .max_by_key(|r| r.site.len())
}

/// `https://www.Example.com/x` or `*.example.com` → `example.com`; a bare host stays as it is, lower-cased.
pub fn normalize(site: &str) -> String {
    let site = site.trim();
    let host = url::Url::parse(site)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| site.split(['/', ':']).next().unwrap_or_default().to_owned());
    let host = host.trim_start_matches("*.").trim_end_matches('.').to_ascii_lowercase();
    host.strip_prefix("www.").map_or_else(|| host.clone(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::RequestOptions;

    const AGENT: &str = "Mozilla/5.0 default";

    fn defaults() -> Defaults<'static> {
        Defaults {
            connections: 8,
            storage_kind: StorageKind::Default,
            storage_dir: None,
            user_agent: AGENT,
        }
    }

    fn download(url: &str) -> Download {
        let mut d = Download::new(url, "f.bin", 0);
        d.connections = 8;
        d.options = RequestOptions {
            user_agent: Some(AGENT.into()),
            ..RequestOptions::default()
        };
        d
    }

    #[test]
    fn normalizes_what_people_paste() {
        assert_eq!(normalize("https://www.Example.com/files/x"), "example.com");
        assert_eq!(normalize("*.cdn.example.com"), "cdn.example.com");
        assert_eq!(normalize("Example.com:8080/a"), "example.com");
        assert_eq!(normalize("  files.example.org. "), "files.example.org");
    }

    #[test]
    fn covers_subdomains_and_prefers_the_most_specific_rule() {
        let rules = vec![
            SiteRule {
                connections: Some(2),
                ..SiteRule::new("example.com")
            },
            SiteRule {
                connections: Some(16),
                ..SiteRule::new("cdn.example.com")
            },
            SiteRule {
                enabled: false,
                ..SiteRule::new("dl.cdn.example.com")
            },
        ];
        assert_eq!(rule_for(&rules, "https://example.com/a").unwrap().connections, Some(2));
        assert_eq!(
            rule_for(&rules, "https://dl.cdn.example.com/a").unwrap().connections,
            Some(16)
        );
        assert!(rule_for(&rules, "https://notexample.com/a").is_none());
        assert!(rule_for(&rules, "not a link").is_none());
    }

    #[test]
    fn replaces_defaults_but_keeps_what_the_user_chose() {
        let rule = SiteRule {
            connections: Some(2),
            speed_limit: Some(1000),
            user_agent: Some("Rule agent".into()),
            referer: Some("https://example.com/".into()),
            folder: Some(RuleFolder {
                kind: StorageKind::Path,
                dir_ref: r"D:\Videos".into(),
            }),
            browser_tls: true,
            ..SiteRule::new("example.com")
        };
        let mut d = download("https://example.com/f.bin");
        rule.apply(&mut d, &defaults());
        assert_eq!(d.connections, 2);
        assert_eq!(d.speed_limit, 1000);
        assert_eq!(d.options.user_agent.as_deref(), Some("Rule agent"));
        assert_eq!(d.options.referer.as_deref(), Some("https://example.com/"));
        assert_eq!(d.storage.dir_ref.as_deref(), Some(r"D:\Videos"));
        assert!(d.options.browser_tls);

        let mut chosen = download("https://example.com/f.bin");
        chosen.connections = 4;
        chosen.speed_limit = 50;
        chosen.options.user_agent = Some("Mine".into());
        chosen.options.referer = Some("https://mine/".into());
        chosen.storage.kind = StorageKind::Path;
        chosen.storage.dir_ref = Some(r"E:\Mine".into());
        rule.apply(&mut chosen, &defaults());
        assert_eq!(chosen.connections, 4);
        assert_eq!(chosen.speed_limit, 50);
        assert_eq!(chosen.options.user_agent.as_deref(), Some("Mine"));
        assert_eq!(chosen.options.referer.as_deref(), Some("https://mine/"));
        assert_eq!(chosen.storage.dir_ref.as_deref(), Some(r"E:\Mine"));
    }
}
