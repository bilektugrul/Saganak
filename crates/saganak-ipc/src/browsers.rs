//! The browsers Sağanak knows: how to tell them apart by name or program, and where each one looks for the native
//! messaging host. One table serves host registration, the extension offer and the record of where it was seen.

/// The extension's build a browser takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Family {
    Gecko,
    Chromium,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Browser {
    /// A short fixed name for files and settings.
    pub key: &'static str,
    /// The name shown to people.
    pub name: &'static str,
    pub family: Family,
    /// Lower-case names that mean this browser, besides `name` itself ("google chrome").
    pub aliases: &'static [&'static str],
    /// Program file names, lower case and without `.exe`, for telling which browser started the host.
    pub programs: &'static [&'static str],
    /// macOS application bundles.
    pub mac_apps: &'static [&'static str],
    /// Windows: the key under `HKCU` whose `NativeMessagingHosts` it reads; `None` when it reads Chrome's.
    pub win_registry: Option<&'static str>,
    /// macOS: its folder under `~/Library/Application Support`.
    pub mac_support: Option<&'static str>,
    /// Linux: its folder under `~/.config`.
    pub linux_config: Option<&'static str>,
    /// Its host place is written even when the browser's folder isn't there yet.
    pub always: bool,
}

const fn gecko(
    key: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    programs: &'static [&'static str],
    mac_apps: &'static [&'static str],
) -> Browser {
    Browser {
        key,
        name,
        family: Family::Gecko,
        aliases,
        programs,
        mac_apps,
        win_registry: None,
        mac_support: None,
        linux_config: None,
        always: false,
    }
}

pub const BROWSERS: &[Browser] = &[
    Browser {
        always: true,
        ..gecko(
            "firefox",
            "Firefox",
            &["mozilla firefox", "firefox esr", "firefox beta"],
            &["firefox", "firefox-esr", "firefox-bin"],
            &["Firefox.app"],
        )
    },
    gecko(
        "firefox-dev",
        "Firefox Developer Edition",
        &["firefox developer edition", "firefox-developer-edition"],
        &["firefox-developer-edition"],
        &["Firefox Developer Edition.app"],
    ),
    gecko(
        "firefox-nightly",
        "Firefox Nightly",
        &["nightly"],
        &["firefox-nightly"],
        &["Firefox Nightly.app"],
    ),
    gecko(
        "zen",
        "Zen",
        &["zen browser"],
        &["zen", "zen-bin", "zen-browser"],
        &["Zen.app", "Zen Browser.app"],
    ),
    gecko("librewolf", "LibreWolf", &[], &["librewolf"], &["LibreWolf.app"]),
    gecko("waterfox", "Waterfox", &[], &["waterfox"], &["Waterfox.app"]),
    gecko("floorp", "Floorp", &[], &["floorp"], &["Floorp.app"]),
    Browser {
        key: "chrome",
        name: "Chrome",
        family: Family::Chromium,
        aliases: &[
            "google chrome",
            "google chrome beta",
            "google chrome dev",
            "google chrome canary",
            "chrome canary",
        ],
        programs: &[
            "chrome",
            "google-chrome",
            "google-chrome-stable",
            "google-chrome-beta",
            "google chrome",
        ],
        mac_apps: &["Google Chrome.app"],
        win_registry: Some(r"Software\Google\Chrome"),
        mac_support: Some("Google/Chrome"),
        linux_config: Some("google-chrome"),
        always: true,
    },
    Browser {
        key: "edge",
        name: "Edge",
        family: Family::Chromium,
        aliases: &[
            "microsoft edge",
            "microsoft edge beta",
            "microsoft edge dev",
            "microsoft edge canary",
        ],
        programs: &["msedge", "microsoft-edge", "microsoft-edge-stable", "microsoft edge"],
        mac_apps: &["Microsoft Edge.app"],
        win_registry: Some(r"Software\Microsoft\Edge"),
        mac_support: Some("Microsoft Edge"),
        linux_config: Some("microsoft-edge"),
        always: true,
    },
    Browser {
        key: "brave",
        name: "Brave",
        family: Family::Chromium,
        aliases: &["brave browser", "brave-browser"],
        programs: &["brave", "brave-browser", "brave browser"],
        mac_apps: &["Brave Browser.app"],
        win_registry: Some(r"Software\BraveSoftware\Brave-Browser"),
        mac_support: Some("BraveSoftware/Brave-Browser"),
        linux_config: Some("BraveSoftware/Brave-Browser"),
        always: true,
    },
    Browser {
        key: "vivaldi",
        name: "Vivaldi",
        family: Family::Chromium,
        aliases: &[],
        programs: &["vivaldi", "vivaldi-bin", "vivaldi-stable"],
        mac_apps: &["Vivaldi.app"],
        win_registry: None,
        mac_support: Some("Vivaldi"),
        linux_config: Some("vivaldi"),
        always: false,
    },
    Browser {
        key: "opera",
        name: "Opera",
        family: Family::Chromium,
        aliases: &["opera stable", "opera gx", "opera gx stable"],
        programs: &["opera", "opera_gx", "launcher"],
        mac_apps: &["Opera.app", "Opera GX.app"],
        win_registry: None,
        mac_support: Some("com.operasoftware.Opera"),
        linux_config: Some("opera"),
        always: false,
    },
    Browser {
        key: "chromium",
        name: "Chromium",
        family: Family::Chromium,
        aliases: &["chromium browser", "chromium-browser", "ungoogled chromium"],
        programs: &["chromium", "chromium-browser"],
        mac_apps: &["Chromium.app"],
        win_registry: Some(r"Software\Chromium"),
        mac_support: Some("Chromium"),
        linux_config: Some("chromium"),
        always: true,
    },
];

/// The browser a display name means ("Google Chrome", "Mozilla Firefox", "Brave Browser"), ignoring case.
pub fn by_name(name: &str) -> Option<&'static Browser> {
    let n = name.trim().to_lowercase();
    if n.is_empty() {
        return None;
    }
    BROWSERS
        .iter()
        .find(|b| b.name.to_lowercase() == n || b.aliases.contains(&n.as_str()))
        .or_else(|| {
            BROWSERS
                .iter()
                .filter(|b| n.contains(&b.name.to_lowercase()) || b.aliases.iter().any(|a| n.contains(a)))
                .max_by_key(|b| b.name.len())
        })
}

pub fn by_key(key: &str) -> Option<&'static Browser> {
    BROWSERS.iter().find(|b| b.key == key)
}

/// The browser a program file is ("C:\…\msedge.exe", "/usr/lib/firefox/firefox", "…/Brave Browser.app/…").
pub fn by_program(path: &str) -> Option<&'static Browser> {
    let lower = path.replace('\\', "/").to_lowercase();
    if let Some(app) = BROWSERS.iter().find(|b| {
        b.mac_apps
            .iter()
            .any(|a| lower.contains(&format!("/{}/", a.to_lowercase())))
    }) {
        return Some(app);
    }
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    let stem = file.strip_suffix(".exe").unwrap_or(file);
    let candidates: Vec<&Browser> = BROWSERS.iter().filter(|b| b.programs.contains(&stem)).collect();
    match candidates.as_slice() {
        [] => None,
        [one] => Some(one),
        // "launcher" and the like: the folder tells which browser it is.
        many => many
            .iter()
            .find(|b| lower.contains(&b.name.to_lowercase()) || lower.contains(b.key))
            .or(many.first())
            .copied(),
    }
}

/// The Chromium browsers whose host place is a key of their own in the Windows registry.
pub fn chromium_registry() -> impl Iterator<Item = &'static str> {
    BROWSERS.iter().filter_map(|b| b.win_registry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_display_names_and_channels() {
        let key = |n| by_name(n).map(|b| b.key);
        assert_eq!(key("Google Chrome"), Some("chrome"));
        assert_eq!(key("Mozilla Firefox"), Some("firefox"));
        assert_eq!(key("Microsoft Edge"), Some("edge"));
        assert_eq!(key("Brave Browser"), Some("brave"));
        assert_eq!(key("Firefox Developer Edition"), Some("firefox-dev"));
        assert_eq!(key("Firefox Nightly"), Some("firefox-nightly"));
        assert_eq!(key("Google Chrome Canary"), Some("chrome"));
        assert_eq!(key("Microsoft Edge Beta"), Some("edge"));
        assert_eq!(key("Opera GX Stable"), Some("opera"));
        assert_eq!(key("vivaldi"), Some("vivaldi"));
        assert_eq!(key("Internet Explorer"), None);
        assert_eq!(key(""), None);
    }

    #[test]
    fn tells_the_browser_by_its_program() {
        let key = |p| by_program(p).map(|b| b.key);
        assert_eq!(key(r"C:\Program Files\Mozilla Firefox\firefox.exe"), Some("firefox"));
        assert_eq!(
            key(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
            Some("edge")
        );
        assert_eq!(key("/usr/lib/firefox/firefox"), Some("firefox"));
        assert_eq!(key("/opt/google/chrome/chrome"), Some("chrome"));
        assert_eq!(
            key("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"),
            Some("brave")
        );
        assert_eq!(
            key(r"C:\Users\a\AppData\Local\Programs\Opera\launcher.exe"),
            Some("opera")
        );
        assert_eq!(key(r"C:\Windows\System32\cmd.exe"), None);
    }

    #[test]
    fn gecko_browsers_share_one_host_place() {
        for b in BROWSERS.iter().filter(|b| b.family == Family::Gecko) {
            assert_eq!(
                (b.win_registry, b.mac_support, b.linux_config),
                (None, None, None),
                "{}",
                b.key
            );
        }
    }

    #[test]
    fn chromium_browsers_have_their_places() {
        let reg: Vec<_> = chromium_registry().collect();
        assert_eq!(
            reg,
            [
                r"Software\Google\Chrome",
                r"Software\Microsoft\Edge",
                r"Software\BraveSoftware\Brave-Browser",
                r"Software\Chromium"
            ]
        );
        for b in BROWSERS.iter().filter(|b| b.family == Family::Chromium) {
            assert!(b.mac_support.is_some() && b.linux_config.is_some(), "{}", b.key);
        }
        let keys: std::collections::HashSet<_> = BROWSERS.iter().map(|b| b.key).collect();
        assert_eq!(keys.len(), BROWSERS.len());
    }
}
