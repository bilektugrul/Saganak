//! Runs the helper the way Firefox does: one framed message on standard input, one framed reply on standard output.

#![cfg(windows)]

use std::io::Write;
use std::process::{Command, Stdio};

use saganak_ipc::{Message, Reply, frames, pipe};

fn run_host(data: &std::path::Path, message: &str) -> Reply {
    let mut child = Command::new(env!("CARGO_BIN_EXE_saganak-nmhost"))
        .env("SAGANAK_DATA", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("{e}"));
    let mut stdin = child.stdin.take().unwrap_or_else(|| unreachable!());
    frames::write(&mut stdin, message).unwrap_or_default();
    stdin.flush().unwrap_or_default();
    drop(stdin);
    let out = child.wait_with_output().unwrap_or_else(|e| panic!("{e}"));
    let text = frames::read(&mut out.stdout.as_slice())
        .ok()
        .flatten()
        .unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn forwards_the_extensions_messages() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let data = dir.path().to_path_buf();

    let alone = tokio::task::spawn_blocking({
        let data = data.clone();
        move || run_host(&data, r#"{"type":"ping"}"#)
    })
    .await
    .unwrap_or_default();
    assert!(!alone.ok, "no app is running");
    assert_eq!(alone.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));

    let name = pipe::name(&data);
    let server = pipe::claim(&name)
        .ok()
        .flatten()
        .unwrap_or_else(|| panic!("pipe taken"));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let serving = tokio::spawn(pipe::serve(server, name, move |m| {
        let _ = tx.send(m);
        Reply::ok()
    }));
    let add =
        r#"{"type":"add","items":[{"url":"https://example.com/a.iso","cookies":"k=v"}],"userAgent":"UA","title":null}"#;
    let reply = tokio::task::spawn_blocking({
        let data = data.clone();
        move || run_host(&data, add)
    })
    .await
    .unwrap_or_default();
    assert!(reply.ok);
    let Some(Message::Add(got)) = rx.recv().await else {
        panic!("no add message")
    };
    assert_eq!(got.items[0].cookies.as_deref(), Some("k=v"));
    assert_eq!(got.user_agent.as_deref(), Some("UA"));
    serving.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_without_an_answer_is_sent_once() {
    use tokio::io::AsyncBufReadExt;

    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let data = dir.path().to_path_buf();
    let name = pipe::name(&data);
    let mut server = pipe::claim(&name)
        .ok()
        .flatten()
        .unwrap_or_else(|| panic!("pipe taken"));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let serving = tokio::spawn(async move {
        while server.connect().await.is_ok() {
            let next = tokio::net::windows::named_pipe::ServerOptions::new()
                .create(&name)
                .unwrap_or_else(|e| panic!("{e}"));
            let mut line = String::new();
            let _ = tokio::io::BufReader::new(std::mem::replace(&mut server, next))
                .read_line(&mut line)
                .await;
            let _ = tx.send(line);
        }
    });
    let add = r#"{"type":"add","items":[{"url":"https://example.com/a.iso"}]}"#;
    let reply = tokio::task::spawn_blocking(move || run_host(&data, add))
        .await
        .unwrap_or_default();
    assert_eq!(reply.error.as_deref(), Some("reply"));
    assert!(rx.recv().await.is_some_and(|l| l.contains("a.iso")));
    assert!(rx.try_recv().is_err());
    serving.abort();
}
