//! The helper Firefox starts for the extension: reads one message, hands it to the running app (starting the app
//! when it is closed) and answers with the app's reply.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use saganak_ipc::browsers::{self, Family};
use saganak_ipc::seen::{self, Seen};
use saganak_ipc::{Message, Reply, frames};

mod parent;

const LOG_LIMIT: u64 = 256 * 1024;

fn note(log: &Path, text: &str) {
    if std::fs::metadata(log).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let _ = std::fs::remove_file(log);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(f, "{secs} {text}");
    }
}

/// The app this helper serves: the one the target file names, else the one beside it.
fn start_app(data: &Path, target_app: Option<&Path>) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    let app = target_app.map_or_else(
        || me.with_file_name(if cfg!(windows) { "saganak.exe" } else { "saganak" }),
        Path::to_path_buf,
    );
    let mut command = std::process::Command::new(app);
    // A copy at the usual place finds its data itself, and moves it when it has to.
    if target_app.is_some() {
        command.env("SAGANAK_DATA", data);
    }
    command
        .arg("--background")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

/// The app's reply, or `reply` as the error when it may have the message but didn't answer; `None` when it wasn't
/// reached.
async fn send(pipe: &str, message: &Message) -> Option<Reply> {
    match saganak_ipc::pipe::send(pipe, message).await {
        Ok(reply) => Some(reply),
        Err(e) if saganak_ipc::pipe::delivered(&e) => Some(Reply::error("reply")),
        Err(_) => None,
    }
}

async fn deliver(data: &Path, app: Option<&Path>, message: &Message, log: &Path) -> Reply {
    let pipe = saganak_ipc::pipe::name(data);
    if let Some(reply) = send(&pipe, message).await {
        return reply;
    }
    if matches!(message, Message::Ping | Message::Verified { .. }) {
        return Reply::error("app");
    }
    note(log, "app not running, starting it");
    if !start_app(data, app) {
        return Reply::error("start");
    }
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if let Some(reply) = send(&pipe, message).await {
            return reply;
        }
    }
    Reply::error("timeout")
}

/// Messages only the app's own copies send; from an extension they would get around the person's answer.
fn refused(message: &Message) -> bool {
    matches!(message, Message::Open { .. } | Message::Share { .. } | Message::Quit)
}

/// The browser and extension version a message came with: from the process above, else the name the extension
/// sent, else the family the arguments show (Firefox passes the extension's id, Chromium its origin).
fn who(
    raw: &serde_json::Value,
    args: &[String],
    from_parent: Option<&'static browsers::Browser>,
    at: u64,
) -> Option<Seen> {
    let sent = raw
        .get("browser")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty());
    let extension = raw
        .get("extension")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let family = if args.iter().any(|a| a.starts_with("chrome-extension://")) {
        Some(Family::Chromium)
    } else if args.iter().any(|a| a == saganak_ipc::EXTENSION_ID) {
        Some(Family::Gecko)
    } else {
        None
    };
    let known = from_parent.or_else(|| sent.and_then(browsers::by_name));
    let (key, name, family) = match (known, sent, family) {
        (Some(b), _, _) => (b.key.to_owned(), b.name.to_owned(), b.family),
        (None, Some(n), Some(f)) => (format!("other:{}", n.to_lowercase()), n.to_owned(), f),
        (None, _, Some(Family::Gecko)) => ("firefox".to_owned(), "Firefox".to_owned(), Family::Gecko),
        (None, _, Some(Family::Chromium)) => ("chrome".to_owned(), "Chrome".to_owned(), Family::Chromium),
        (None, _, None) => return None,
    };
    Some(Seen {
        key,
        name,
        family,
        extension,
        at,
    })
}

fn main() {
    let (target_data, target_app) = std::env::current_exe().map_or((None, None), |me| saganak_ipc::host_target(&me));
    let data = match (std::env::var_os("SAGANAK_DATA"), target_data) {
        (None, Some(dir)) => dir,
        _ => saganak_ipc::data_dir(),
    };
    let _ = std::fs::create_dir_all(&data);
    let log = data.join("native-host.log");
    let text = match frames::read(&mut std::io::stdin().lock()) {
        Ok(Some(text)) => text,
        Ok(None) => return,
        Err(e) => {
            note(&log, &format!("could not read: {e}"));
            return;
        }
    };
    let reply = match serde_json::from_str::<Message>(&text) {
        Ok(message) if refused(&message) => Reply::error("message"),
        Ok(mut message) => {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let raw = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            if let Some(seen) = who(&raw, &args, parent::parent_browser(&args), at) {
                let _ = seen::record(&data, &seen);
                message.set_browser(seen.name);
            }
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
            match rt {
                Ok(rt) => rt.block_on(deliver(&data, target_app.as_deref(), &message, &log)),
                Err(e) => Reply::error(&e.to_string()),
            }
        }
        Err(e) => {
            note(&log, &format!("unknown message: {e}"));
            Reply::error("message")
        }
    };
    note(&log, &format!("result: {}", reply.ok));
    let reply = Reply {
        version: Some(
            option_env!("SAGANAK_VERSION")
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_owned(),
        ),
        ..reply
    };
    if let Ok(json) = serde_json::to_string(&reply) {
        let _ = frames::write(&mut std::io::stdout().lock(), &json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_parent_wins_then_the_sent_name_then_the_family() {
        let raw = serde_json::json!({"type": "ping", "browser": "Vivaldi", "extension": "0.3.1"});
        let firefox = browsers::by_key("firefox");
        let s = who(&raw, &args(&["x.json", "saganak@dev.saganak"]), firefox, 5).unwrap();
        assert_eq!((s.key.as_str(), s.extension.as_deref()), ("firefox", Some("0.3.1")));
        let s = who(&raw, &args(&["chrome-extension://abc/"]), None, 5).unwrap();
        assert_eq!(s.key, "vivaldi");
        let odd = serde_json::json!({"type": "ping", "browser": "Thorium"});
        let s = who(&odd, &args(&["chrome-extension://abc/"]), None, 5).unwrap();
        assert_eq!((s.key.as_str(), s.family), ("other:thorium", Family::Chromium));
    }

    #[test]
    fn an_older_extension_is_noted_by_its_family() {
        let raw = serde_json::json!({"type": "ping"});
        let s = who(&raw, &args(&["chrome-extension://abc/", "--parent-window=0"]), None, 5).unwrap();
        assert_eq!((s.key.as_str(), s.extension), ("chrome", None));
        let s = who(&raw, &args(&["m.json", "saganak@dev.saganak"]), None, 5).unwrap();
        assert_eq!(s.key, "firefox");
        assert_eq!(who(&raw, &[], None, 5), None);
    }

    #[test]
    fn an_extension_cannot_open_links_as_the_person_does() {
        let open: Message = serde_json::from_str(r#"{"type":"open","links":["https://example.com/a"]}"#).unwrap();
        let add: Message = serde_json::from_str(r#"{"type":"add","items":[]}"#).unwrap();
        let share: Message = serde_json::from_str(r#"{"type":"share","files":["C:/a.txt"]}"#).unwrap();
        assert!(refused(&open) && refused(&share) && refused(&Message::Quit) && !refused(&add));
    }

    #[test]
    fn an_old_message_still_reads() {
        let m: Message = serde_json::from_str(r#"{"type":"ping","browser":"Firefox","extension":"0.3.1"}"#).unwrap();
        assert!(matches!(m, Message::Ping));
    }
}
