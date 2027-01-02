use saganak_domain::import::{SecretKind, SettingKey};
use saganak_domain::proxy::ProxyParts;
use saganak_domain::settings::{Settings, UserAgentPreset};
use saganak_import::{Bundle, SettingItem};
use serde_json::{Map, Value};

use super::Choices;

pub(super) type Fields = Map<String, Value>;

/// A setting that would change: its fields as they are and as they would be.
#[derive(Clone, Debug)]
pub struct SettingChange {
    pub key: SettingKey,
    pub now: Map<String, Value>,
    pub next: Map<String, Value>,
    /// It can cut connections off or weaken them, so it is off at first.
    pub risky: bool,
}

fn all(s: &Settings) -> Fields {
    match serde_json::to_value(s) {
        Ok(Value::Object(all)) => all,
        _ => Map::new(),
    }
}

/// The setting's fields as they are in `s`.
pub(super) fn current(s: &Settings, key: SettingKey) -> Fields {
    let mut fields = all(s);
    fields.retain(|name, _| key.fields().contains(&name.as_str()));
    fields
}

/// Puts the fields into the settings; `false` when a value doesn't fit.
pub(super) fn put(s: &mut Settings, fields: Fields) -> bool {
    let mut next = all(s);
    next.extend(fields);
    let Ok(next) = serde_json::from_value(Value::Object(next)) else {
        return false;
    };
    *s = next;
    true
}

pub(super) fn text<'a>(fields: &'a Fields, name: &str) -> &'a str {
    fields.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// The lines or names of both, without the ones that are there already.
fn joined<'a>(mine: impl Iterator<Item = &'a str>, theirs: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for line in mine.chain(theirs).map(str::trim).filter(|l| !l.is_empty()) {
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

/// What the setting's fields become: lists grow, everything else is replaced.
pub(super) fn next(s: &Settings, item: &SettingItem) -> Fields {
    let mut fields = item.fields.clone();
    match item.key {
        SettingKey::ExtraTrackers => {
            let theirs = text(&item.fields, "torrent_extra_trackers");
            let lines = joined(s.torrent_extra_trackers.lines(), theirs.lines());
            fields.insert("torrent_extra_trackers".to_owned(), lines.join("\n").into());
        }
        SettingKey::ExcludedNames => {
            let theirs = item.fields.get("torrent_excluded_names").and_then(Value::as_array);
            let theirs = theirs.into_iter().flatten().filter_map(Value::as_str);
            let names = joined(s.torrent_excluded_names.iter().map(String::as_str), theirs);
            fields.insert("torrent_excluded_names".to_owned(), names.into());
        }
        SettingKey::UserAgent => {
            let mut presets = s.user_agents.clone();
            let theirs = item.fields.get("user_agents").cloned().unwrap_or_default();
            let theirs: Vec<UserAgentPreset> = serde_json::from_value(theirs).unwrap_or_default();
            for preset in theirs {
                presets.retain(|p| p.name != preset.name);
                presets.push(preset);
            }
            fields.insert(
                "user_agents".to_owned(),
                serde_json::to_value(presets).unwrap_or_default(),
            );
        }
        _ => {}
    }
    fields
}

/// The proxy with the user name and password the other app kept for it.
pub(super) fn with_password(fields: &mut Fields, bundle: &Bundle) {
    let Some(secret) = bundle.secrets.iter().find(|s| s.kind == SecretKind::ProxyPassword) else {
        return;
    };
    let proxy = ProxyParts {
        user: secret.of.clone(),
        password: secret.value.reveal().to_owned(),
        ..ProxyParts::parse(text(fields, "proxy_url"))
    };
    fields.insert("proxy_url".to_owned(), proxy.address().into());
}

/// Whether the fields hold a password, which isn't written down a second time.
pub(super) fn secret(fields: &Fields) -> bool {
    text(fields, "proxy_url").contains('@')
}

pub(super) fn changes(s: &Settings, bundle: &Bundle) -> Vec<SettingChange> {
    bundle
        .settings
        .iter()
        .filter_map(|item| {
            let (now, next) = (current(s, item.key), next(s, item));
            (now != next).then(|| SettingChange {
                key: item.key,
                risky: risky(item.key, &next),
                now,
                next,
            })
        })
        .collect()
}

fn risky(key: SettingKey, next: &Fields) -> bool {
    match key {
        SettingKey::ValidateHttps => next.values().any(|v| *v == Value::Bool(false)),
        SettingKey::TorrentDir | SettingKey::IncompleteDir | SettingKey::Folder => next
            .values()
            .filter_map(Value::as_str)
            .any(|dir| std::path::Path::new(dir).is_absolute() && !std::path::Path::new(dir).is_dir()),
        _ => key.risky(),
    }
}

/// The chosen settings as they go in, with what was there before.
pub(super) fn chosen(s: &Settings, bundle: &Bundle, choices: &Choices) -> Vec<(SettingKey, Fields, Fields)> {
    changes(s, bundle)
        .into_iter()
        .filter(|c| choices.settings.contains(&c.key))
        .map(|mut c| {
            if c.key == SettingKey::Proxy && choices.secrets.contains(&SecretKind::ProxyPassword) {
                with_password(&mut c.next, bundle);
            }
            (c.key, c.now, c.next)
        })
        .collect()
}
