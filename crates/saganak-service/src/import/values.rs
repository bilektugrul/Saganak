use saganak_domain::import::SettingKey;
use saganak_domain::proxy::ProxyParts;
use saganak_domain::settings::{DnsMode, ProxyMode};
use saganak_domain::torrent::{ContentLayout, Encryption, LimitAction, PeerProtocol, ShareLimits};
use saganak_i18n::texts;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::SettingChange;
use super::settings::{Fields, text};

impl SettingChange {
    /// What it is set to now, in the app's language. Never a password.
    pub fn now_text(&self) -> String {
        shown(self.key, &self.now)
    }

    /// What it would be set to.
    pub fn next_text(&self) -> String {
        shown(self.key, &self.next)
    }
}

fn say(key: &str) -> String {
    texts().get(key, &[])
}

fn on_off(on: bool) -> String {
    say(if on { "torrent_source_on" } else { "torrent_source_off" })
}

fn field<T: DeserializeOwned>(fields: &Fields, name: &str) -> Option<T> {
    serde_json::from_value(fields.get(name)?.clone()).ok()
}

fn is_on(fields: &Fields, name: &str) -> bool {
    fields.get(name) == Some(&Value::Bool(true))
}

fn or_none(text: &str) -> String {
    if text.is_empty() {
        say("import_value_none")
    } else {
        text.to_owned()
    }
}

fn plain(value: &Value) -> String {
    match value {
        Value::Bool(on) => on_off(*on),
        Value::String(text) => or_none(text),
        Value::Number(n) => n.to_string(),
        Value::Array(all) => texts().get("import_value_entries", &[&all.len()]),
        Value::Null | Value::Object(_) => say("import_value_none"),
    }
}

/// A number whose zero stands for something else.
fn number(value: &Value, zero: &str) -> String {
    if value.as_u64() == Some(0) {
        say(zero)
    } else {
        plain(value)
    }
}

fn shown(key: SettingKey, fields: &Fields) -> String {
    let first = key.fields().first().and_then(|name| fields.get(*name));
    let first = first.unwrap_or(&Value::Null);
    match key {
        SettingKey::DownLimit | SettingKey::UpLimit | SettingKey::SpeedLimit => match first.as_u64() {
            Some(0) | None => say("tray_no_limit"),
            Some(bytes) => format!("{} KB/s", bytes / 1024),
        },
        SettingKey::MaxSeeds | SettingKey::MaxActive => number(first, "tray_no_limit"),
        SettingKey::OpenFiles | SettingKey::HashThreads => number(first, "import_value_auto"),
        SettingKey::Layout => match field(fields, "torrent_content_layout").unwrap_or_default() {
            ContentLayout::Original => say("import_value_layout_original"),
            ContentLayout::Subfolder => say("import_value_layout_folder"),
            ContentLayout::NoSubfolder => say("import_value_layout_flat"),
        },
        SettingKey::Protocol => match field(fields, "torrent_protocol").unwrap_or_default() {
            PeerProtocol::Tcp => "TCP",
            PeerProtocol::TcpAndUtp => "TCP + µTP",
            PeerProtocol::Utp => "µTP",
        }
        .to_owned(),
        SettingKey::Encryption => say(match field(fields, "torrent_encryption").unwrap_or_default() {
            Encryption::Prefer => "import_value_encryption_needed",
            Encryption::Require => "import_value_encryption_always",
            Encryption::Off => "import_value_encryption_never",
        }),
        SettingKey::ExtraTrackers => match text(fields, "torrent_extra_trackers").lines().count() {
            0 => say("import_value_none"),
            count => texts().get("import_value_entries", &[&count]),
        },
        SettingKey::PublicTrackers if !is_on(fields, "torrent_public_trackers") => on_off(false),
        SettingKey::PortForwarding => on_off(key.fields().iter().any(|name| is_on(fields, name))),
        SettingKey::ShareLimits => share(&field(fields, "torrent_share_limits").unwrap_or_default()),
        SettingKey::Proxy => proxy(fields),
        SettingKey::Dns => dns(fields),
        _ => plain(first),
    }
}

fn share(limits: &ShareLimits) -> String {
    let t = texts();
    let mut parts = Vec::new();
    if let Some(percent) = limits.ratio_percent {
        let ratio = format!("{}{}{:02}", percent / 100, t.decimal(), percent % 100);
        parts.push(t.get("import_value_ratio", &[&ratio]));
    }
    for (key, count) in [
        ("import_value_minutes", limits.seeding_minutes),
        ("import_value_idle", limits.inactive_minutes),
        ("import_value_seeds", limits.other_seeds),
    ] {
        if let Some(count) = count {
            parts.push(t.get(key, &[&count]));
        }
    }
    if parts.is_empty() {
        return say("tray_no_limit");
    }
    parts.push(say(match limits.action {
        LimitAction::StopSeeding | LimitAction::SuperSeed => "import_value_then_stop",
        LimitAction::Remove => "import_value_then_remove",
        LimitAction::RemoveWithFiles => "import_value_then_delete",
    }));
    parts.join(" · ")
}

fn proxy(fields: &Fields) -> String {
    match field(fields, "proxy_mode").unwrap_or_default() {
        ProxyMode::System => say("import_value_system"),
        ProxyMode::Direct => say("import_value_none"),
        ProxyMode::Pac => say("import_value_pac"),
        ProxyMode::Manual => {
            let open = ProxyParts {
                user: String::new(),
                password: String::new(),
                ..ProxyParts::parse(text(fields, "proxy_url"))
            };
            or_none(&open.address())
        }
    }
}

fn dns(fields: &Fields) -> String {
    let mode: DnsMode = field(fields, "dns_mode").unwrap_or_default();
    let server = [
        text(fields, "dns_provider"),
        text(fields, "dns_protocol"),
        text(fields, "dns_servers"),
    ];
    let server: Vec<&str> = server.into_iter().filter(|t| !t.is_empty()).collect();
    match mode {
        DnsMode::System => say("import_value_system"),
        DnsMode::Fallback => format!("{} · {}", say("import_value_system"), server.join(" · ")),
        DnsMode::Doh => server.join(" · "),
    }
}
