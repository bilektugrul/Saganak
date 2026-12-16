//! One running copy per data folder: the first copy owns a named pipe; later copies send it their request and exit.

use std::io;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

const PIPE_BUSY: i32 = 231;

/// What a later copy asks the running one to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Message {
    Show,
    Add { urls: Vec<String> },
}

impl Message {
    pub fn from_args(args: &[String]) -> Self {
        let urls = crate::add::links(&args.join("\n"));
        if urls.is_empty() {
            Self::Show
        } else {
            Self::Add { urls }
        }
    }
}

/// The pipe's name, unique to the data folder so a test copy with its own folder runs beside the installed one.
pub fn pipe_name(data: &Path) -> String {
    let text = data.to_string_lossy().to_lowercase();
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!(r"\\.\pipe\saganak-{hash:016x}")
}

/// The pipe when this is the first copy; `None` when another copy owns it.
pub fn claim(name: &str) -> io::Result<Option<NamedPipeServer>> {
    match ServerOptions::new().first_pipe_instance(true).create(name) {
        Ok(server) => Ok(Some(server)),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(None),
        Err(e) => Err(e),
    }
}

/// Hands `message` to the running copy and lets it bring its window to front.
pub async fn forward(name: &str, message: &Message) -> io::Result<()> {
    let mut client = loop {
        match ClientOptions::new().open(name) {
            Ok(c) => break c,
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(e) => return Err(e),
        }
    };
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let mut line = serde_json::to_string(message).map_err(io::Error::other)?;
    line.push('\n');
    client.write_all(line.as_bytes()).await?;
    client.flush().await
}

/// Takes requests from later copies for as long as the program runs.
pub async fn serve(mut server: NamedPipeServer, name: String, on_message: impl Fn(Message) + Send + Sync + 'static) {
    let on_message = std::sync::Arc::new(on_message);
    loop {
        if server.connect().await.is_err() {
            break;
        }
        let Ok(next) = ServerOptions::new().create(&name) else {
            break;
        };
        let connected = std::mem::replace(&mut server, next);
        let on_message = std::sync::Arc::clone(&on_message);
        tokio::spawn(async move {
            let mut line = String::new();
            let mut reader = BufReader::new(connected);
            let read = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await;
            if let Ok(Ok(_)) = read
                && let Ok(message) = serde_json::from_str(line.trim())
            {
                on_message(message);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let add = Message::from_args(&["saganak.exe".into(), "https://example.com/a.iso".into()]);
        assert_eq!(
            add,
            Message::Add {
                urls: vec!["https://example.com/a.iso".into()]
            }
        );
        assert_eq!(Message::from_args(&["--background".into()]), Message::Show);
        let json = serde_json::to_string(&add).unwrap_or_default();
        assert_eq!(serde_json::from_str::<Message>(&json).ok(), Some(add));
        assert_ne!(pipe_name(Path::new("C:/a")), pipe_name(Path::new("C:/b")));
        assert_eq!(pipe_name(Path::new("C:/A")), pipe_name(Path::new("c:/a")));
    }

    #[tokio::test]
    async fn a_second_copy_reaches_the_first() {
        let name = pipe_name(Path::new("saganak-instance-test"));
        let server = claim(&name).ok().flatten();
        assert!(server.is_some());
        assert!(matches!(claim(&name), Ok(None)));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let serving = tokio::spawn(serve(
            server.unwrap_or_else(|| unreachable!()),
            name.clone(),
            move |m| {
                let _ = tx.send(m);
            },
        ));
        forward(&name, &Message::Show).await.ok();
        let got = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .ok()
            .flatten();
        assert_eq!(got, Some(Message::Show));
        serving.abort();
    }
}
