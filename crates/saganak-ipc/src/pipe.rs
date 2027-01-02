//! The running app's local channel: one JSON message per line, answered with one JSON reply line. On Windows it is a
//! named pipe, elsewhere a Unix socket. Its name comes from the data folder, so a test copy with its own folder runs
//! beside the installed app.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use crate::{Message, Reply};

#[cfg(unix)]
pub use self::unix::{Server, claim, send, serve};
#[cfg(windows)]
pub use self::windows::{Server, claim, send, serve};

fn hash(data: &Path) -> u64 {
    let text = data.to_string_lossy().to_lowercase();
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(windows)]
pub fn name(data: &Path) -> String {
    format!(r"\\.\pipe\saganak-{:016x}", hash(data))
}

#[cfg(unix)]
pub fn name(data: &Path) -> String {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    dir.join(format!("saganak-{:016x}.sock", hash(data)))
        .to_string_lossy()
        .into_owned()
}

/// Whether the app may have acted on a message although `send` failed, so it must not be sent again.
pub fn delivered(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::BrokenPipe)
}

/// Writes `message` and reads the reply on a connected stream.
async fn exchange(stream: impl AsyncRead + AsyncWrite + Unpin, message: &Message) -> io::Result<Reply> {
    let mut line = serde_json::to_string(message).map_err(io::Error::other)?;
    line.push('\n');
    let mut stream = BufReader::new(stream);
    stream
        .get_mut()
        .write_all(line.as_bytes())
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::ConnectionAborted, e))?;
    let mut reply = String::new();
    tokio::time::timeout(message.wait(), stream.read_line(&mut reply))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no reply"))?
        .map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e))?;
    serde_json::from_str(reply.trim()).map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e))
}

/// Has the copy running with `data` quit and waits until it is gone; false when it stays.
#[cfg(windows)]
pub fn quit_running(data: &Path) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return false;
    };
    let pipe = name(data);
    let reply = rt.block_on(send(&pipe, &Message::Quit));
    // An older copy doesn't know the message.
    if reply.is_ok_and(|r| r.error.is_some()) {
        return false;
    }
    let _guard = rt.enter();
    let until = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < until {
        if matches!(claim(&pipe), Ok(Some(_))) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

type Handler = Arc<dyn Fn(Message) -> Reply + Send + Sync>;

/// Reads one message from an accepted stream and writes its reply.
async fn answer(stream: impl AsyncRead + AsyncWrite + Unpin, on_message: Handler) {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read_line(&mut line)).await;
    if !matches!(read, Ok(Ok(n)) if n > 0) {
        return;
    }
    let reply = match serde_json::from_str::<Message>(line.trim()) {
        Ok(message) => on_message(message),
        Err(_) => Reply::error("message"),
    };
    if let Ok(mut text) = serde_json::to_string(&reply) {
        text.push('\n');
        let _ = stream.get_mut().write_all(text.as_bytes()).await;
        let _ = stream.get_mut().flush().await;
    }
}

#[cfg(windows)]
mod windows {
    use super::{Arc, Duration, Handler, Message, Reply, answer, exchange, io};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

    const PIPE_BUSY: i32 = 231;

    pub type Server = NamedPipeServer;

    /// The pipe when this is the first copy; `None` when another copy owns it.
    pub fn claim(name: &str) -> io::Result<Option<Server>> {
        match ServerOptions::new().first_pipe_instance(true).create(name) {
            Ok(server) => Ok(Some(server)),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Sends `message` to the running app and lets it bring its window to front; `Err` when no app is running.
    pub async fn send(name: &str, message: &Message) -> io::Result<Reply> {
        let client = loop {
            match ClientOptions::new().open(name) {
                Ok(c) => break c,
                Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => tokio::time::sleep(Duration::from_millis(50)).await,
                Err(e) => return Err(e),
            }
        };
        #[allow(unsafe_code)]
        unsafe {
            AllowSetForegroundWindow(ASFW_ANY);
        }
        exchange(client, message).await
    }

    /// Answers messages for as long as the program runs.
    pub async fn serve(
        mut server: Server,
        name: String,
        on_message: impl Fn(Message) -> Reply + Send + Sync + 'static,
    ) {
        let on_message: Handler = Arc::new(on_message);
        loop {
            if server.connect().await.is_err() {
                break;
            }
            let Ok(next) = ServerOptions::new().create(&name) else {
                break;
            };
            let connected = std::mem::replace(&mut server, next);
            tokio::spawn(answer(connected, Arc::clone(&on_message)));
        }
    }
}

#[cfg(unix)]
mod unix {
    use super::{Arc, Handler, Message, Reply, answer, exchange, io};
    use tokio::net::{UnixListener, UnixStream};

    pub type Server = UnixListener;

    /// The socket when this is the first copy; `None` when another copy answers on it.
    pub fn claim(name: &str) -> io::Result<Option<Server>> {
        if std::os::unix::net::UnixStream::connect(name).is_ok() {
            return Ok(None);
        }
        let _ = std::fs::remove_file(name);
        UnixListener::bind(name).map(Some)
    }

    /// Sends `message` to the running app; `Err` when no app is running.
    pub async fn send(name: &str, message: &Message) -> io::Result<Reply> {
        exchange(UnixStream::connect(name).await?, message).await
    }

    /// Answers messages for as long as the program runs.
    pub async fn serve(server: Server, _name: String, on_message: impl Fn(Message) -> Reply + Send + Sync + 'static) {
        let on_message: Handler = Arc::new(on_message);
        while let Ok((stream, _)) = server.accept().await {
            tokio::spawn(answer(stream, Arc::clone(&on_message)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_folder() {
        assert_ne!(name(Path::new("C:/a")), name(Path::new("C:/b")));
    }

    #[tokio::test]
    async fn a_lost_reply_is_told_from_a_closed_app() {
        let (near, far) = tokio::io::duplex(1024);
        let app = tokio::spawn(async move {
            let mut line = String::new();
            let _ = BufReader::new(far).read_line(&mut line).await;
            line
        });
        let lost = exchange(near, &Message::Show).await.unwrap_err();
        assert!(delivered(&lost), "{lost}");
        assert_eq!(app.await.unwrap().trim(), r#"{"type":"show"}"#);
        let closed = send(&name(Path::new("saganak-closed-app")), &Message::Show)
            .await
            .unwrap_err();
        assert!(!delivered(&closed), "{closed}");
    }

    #[tokio::test]
    async fn a_message_gets_its_reply() {
        let pipe = name(Path::new("saganak-ipc-test"));
        let server = claim(&pipe).ok().flatten();
        assert!(server.is_some());
        assert!(matches!(claim(&pipe), Ok(None)));
        let serving = tokio::spawn(serve(server.unwrap_or_else(|| unreachable!()), pipe.clone(), |m| {
            if m == Message::Ping {
                Reply::ok()
            } else {
                Reply::error("other")
            }
        }));
        let reply = send(&pipe, &Message::Ping).await.ok();
        assert_eq!(reply, Some(Reply::ok()));
        let reply = send(&pipe, &Message::Show).await.ok();
        assert_eq!(reply.map(|r| r.ok), Some(false));
        serving.abort();
        assert!(send(&name(Path::new("saganak-no-app")), &Message::Ping).await.is_err());
    }
}
