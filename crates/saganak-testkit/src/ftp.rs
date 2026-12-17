//! A minimal passive-mode FTP server for tests: one file, `REST`, `SIZE`, `MDTM`, and a login to check.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub struct FtpServer {
    port: u16,
    accept: JoinHandle<()>,
    sessions: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

struct Shared {
    path: String,
    data: Vec<u8>,
    login: Option<(String, String)>,
    chunk_delay: Duration,
    active: AtomicUsize,
}

impl FtpServer {
    /// Serves `data` at `path`; with `login`, only that user and password get in.
    pub async fn start(path: &str, data: Vec<u8>, login: Option<(&str, &str)>, chunk_delay: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a local port");
        let port = listener.local_addr().expect("local address").port();
        let shared = Arc::new(Shared {
            path: path.to_owned(),
            data,
            login: login.map(|(u, p)| (u.to_owned(), p.to_owned())),
            chunk_delay,
            active: AtomicUsize::new(0),
        });
        let sessions = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let (count, top) = (Arc::clone(&sessions), Arc::clone(&peak));
        let accept = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                let shared = Arc::clone(&shared);
                let top = Arc::clone(&top);
                tokio::spawn(async move {
                    let now = shared.active.fetch_add(1, Ordering::SeqCst) + 1;
                    top.fetch_max(now, Ordering::SeqCst);
                    let _ = session(&shared, socket).await;
                    shared.active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Self {
            port,
            accept,
            sessions,
            peak,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("ftp://127.0.0.1:{}{path}", self.port)
    }

    /// Control connections opened so far.
    pub fn sessions(&self) -> usize {
        self.sessions.load(Ordering::SeqCst)
    }

    pub fn peak_concurrent(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

impl Drop for FtpServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn session(shared: &Shared, socket: TcpStream) -> std::io::Result<()> {
    let (reader, mut writer) = socket.into_split();
    let mut reader = BufReader::new(reader);
    writer.write_all(b"220-Saganak test FTP\r\n220 Ready\r\n").await?;
    let mut user = String::new();
    let mut logged_in = false;
    let mut rest = 0u64;
    let mut passive: Option<TcpListener> = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let text = line.trim_end();
        let (command, arg) = text.split_once(' ').unwrap_or((text, ""));
        let reply: String = match command.to_ascii_uppercase().as_str() {
            "USER" => {
                user = arg.to_owned();
                "331 Password please".into()
            }
            "PASS" => {
                logged_in = shared.login.as_ref().is_none_or(|(u, p)| *u == user && p == arg);
                if logged_in {
                    "230 Logged in".into()
                } else {
                    "530 Login incorrect".into()
                }
            }
            _ if !logged_in => "530 Not logged in".into(),
            "TYPE" => "200 Binary".into(),
            "SIZE" if arg == shared.path => format!("213 {}", shared.data.len()),
            "MDTM" if arg == shared.path => "213 20261217093000".into(),
            "SIZE" | "MDTM" => "550 No such file".into(),
            "EPSV" => {
                let listener = TcpListener::bind("127.0.0.1:0").await?;
                let port = listener.local_addr()?.port();
                passive = Some(listener);
                format!("229 Entering Extended Passive Mode (|||{port}|)")
            }
            "REST" => {
                rest = arg.parse().unwrap_or(0);
                format!("350 Restarting at {rest}")
            }
            "RETR" if arg != shared.path => "550 No such file".into(),
            "RETR" => {
                let Some(listener) = passive.take() else {
                    writer.write_all(b"425 Use EPSV first\r\n").await?;
                    continue;
                };
                writer.write_all(b"150 Opening data connection\r\n").await?;
                let (mut data, _) = listener.accept().await?;
                let from = usize::try_from(rest).unwrap_or(usize::MAX).min(shared.data.len());
                rest = 0;
                let mut sent_ok = true;
                for chunk in shared.data[from..].chunks(16 * 1024) {
                    if data.write_all(chunk).await.is_err() {
                        sent_ok = false;
                        break;
                    }
                    if !shared.chunk_delay.is_zero() {
                        tokio::time::sleep(shared.chunk_delay).await;
                    }
                }
                drop(data);
                if sent_ok {
                    "226 Transfer complete".into()
                } else {
                    "426 Transfer aborted".into()
                }
            }
            "QUIT" => {
                writer.write_all(b"221 Bye\r\n").await?;
                return Ok(());
            }
            _ => "502 Not implemented".into(),
        };
        writer.write_all(format!("{reply}\r\n").as_bytes()).await?;
    }
}
