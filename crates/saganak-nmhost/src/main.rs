//! The helper Firefox starts for the extension: reads one message, hands it to the running app (starting the app
//! when it is closed) and answers with the app's reply.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use saganak_ipc::{Message, Reply, frames};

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
    std::process::Command::new(app)
        .arg("--background")
        .env("SAGANAK_DATA", data)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(windows)]
async fn deliver(data: &Path, app: Option<&Path>, message: &Message, log: &Path) -> Reply {
    let pipe = saganak_ipc::pipe::name(data);
    if let Ok(reply) = saganak_ipc::pipe::send(&pipe, message).await {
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
        if let Ok(reply) = saganak_ipc::pipe::send(&pipe, message).await {
            return reply;
        }
    }
    Reply::error("timeout")
}

#[cfg(not(windows))]
async fn deliver(_data: &Path, _app: Option<&Path>, _message: &Message, _log: &Path) -> Reply {
    Reply::error("platform")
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
        Ok(message) => {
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
        version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        ..reply
    };
    if let Ok(json) = serde_json::to_string(&reply) {
        let _ = frames::write(&mut std::io::stdout().lock(), &json);
    }
}
