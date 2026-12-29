use std::path::{Path, PathBuf};
use std::sync::Arc;

use saganak_domain::download::{Download, Status};
use saganak_domain::network::NetworkState;
use saganak_domain::request::RequestOptions;
use saganak_domain::requests::{RequestId, RequestState, SenderKind};
use saganak_ipc::AddMessage;
use saganak_store::Database;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;

use super::client::{Answered, ClientError};
use super::*;
use crate::{AcceptHow, NoNotifier, PathStorage, Platform, ServiceConfig};

mod files;

const WAIT: Duration = Duration::from_secs(40);

struct TestPlatform(PathBuf);

impl Platform for TestPlatform {
    fn ffmpeg(&self) -> Option<PathBuf> {
        None
    }

    fn cache_dir(&self) -> PathBuf {
        self.0.join("cache")
    }

    fn name(&self) -> &'static str {
        "Windows"
    }

    fn devices_file(&self) -> Option<PathBuf> {
        Some(self.0.join("devices.json"))
    }

    fn local_address(&self) -> Option<std::net::Ipv4Addr> {
        None
    }

    fn device_name(&self) -> String {
        self.0.file_name().map_or_default(|n| n.to_string_lossy().into_owned())
    }

    fn on_hotspot(&self, address: std::net::Ipv4Addr) -> bool {
        address.is_loopback()
    }
}

/// An app that is offline as far as downloads go; `name` is its folder and what it is called.
fn app(dir: &Path, name: &str) -> DownloadService {
    let offline = NetworkState {
        connected: false,
        unmetered: false,
        kind: None,
        public: false,
    };
    app_on(dir, name, offline).0
}

/// An app on a network that can be changed.
fn app_on(dir: &Path, name: &str, state: NetworkState) -> (DownloadService, watch::Sender<NetworkState>) {
    let dir = dir.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let (changes, network) = watch::channel(state);
    let service = DownloadService::start(ServiceConfig {
        db: Arc::new(Database::open(dir.join("saganak.db")).unwrap()),
        storage: Arc::new(PathStorage::new(dir.join("downloads"))),
        notifier: Arc::new(NoNotifier),
        platform: Arc::new(TestPlatform(dir)),
        network,
    });
    (service.unwrap(), changes)
}

async fn until<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    let waited = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(found) = found() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    waited.await.unwrap_or_else(|_| panic!("waited too long for {what}"))
}

async fn open_page(app: &DownloadService) -> SocketAddrV4 {
    let port = app.set_findable(true, "x", "1").await.unwrap().unwrap();
    SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, port)
}

async fn shown(app: &DownloadService) -> String {
    until("the number", || match app.pair_view() {
        PairView::Number { number, .. } => Some(number),
        _ => None,
    })
    .await
}

fn start_pairing(from: &DownloadService, to: SocketAddrV4) -> tokio::task::JoinHandle<Result<(), PairError>> {
    let from = from.clone();
    tokio::spawn(async move {
        tokio::time::timeout(WAIT, from.pair_with(&to.to_string()))
            .await
            .unwrap()
    })
}

async fn pair(a: &DownloadService, b: &DownloadService) -> (SocketAddrV4, SocketAddrV4) {
    let (at_a, at_b) = (open_page(a).await, open_page(b).await);
    let pairing = start_pairing(a, at_b);
    assert_eq!(shown(a).await, shown(b).await);
    b.answer_pairing(true);
    a.answer_pairing(true);
    pairing.await.unwrap().unwrap();
    (at_a, at_b)
}

fn id(app: &DownloadService) -> String {
    app.device_key().unwrap().id
}

fn stranger() -> Identity {
    Identity::load(&Identity::generate().unwrap()).unwrap()
}

async fn call(me: &Identity, to: SocketAddrV4, path: &str, body: Option<serde_json::Value>) -> (u16, String) {
    let body = body.map(|b| serde_json::to_vec(&b).unwrap());
    let Answered { status, body, .. } = client::send(me, to, None, path, body.as_deref(), WAIT).await.unwrap();
    let told: serde_json::Value = serde_json::from_slice(&body).unwrap();
    (status, told["error"].as_str().unwrap_or_default().to_owned())
}

fn start_step() -> serde_json::Value {
    json!({"step": "start", "v": 1, "name": "x", "kind": "phone", "port": 1, "commit": "00".repeat(32)})
}

async fn plain(port: u16, request: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = String::new();
    let _ = tokio::time::timeout(WAIT, s.read_to_string(&mut out)).await.unwrap();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn two_devices_pair_once_both_people_agree() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let (at_a, at_b) = pair(&a, &b).await;
    let (of_a, of_b) = (a.devices(), b.devices());
    assert_eq!((of_a.len(), of_b.len()), (1, 1));
    assert_eq!((of_a[0].name.as_str(), of_a[0].id.clone()), ("Pixel", id(&b)));
    assert_eq!((of_b[0].name.as_str(), of_b[0].id.clone()), ("Desk", id(&a)));
    assert_eq!((of_a[0].address, of_b[0].address), (Some(at_b), Some(at_a)));
    assert_eq!(a.pair_view(), PairView::Done { name: "Pixel".into() });
    assert_eq!(b.pair_view(), PairView::Done { name: "Desk".into() });
    for app in [&a, &b] {
        app.set_findable(false, "x", "1").await.unwrap();
        assert!(app.settings().receive_links && app.receiver_port().is_some());
    }
    pair(&b, &a).await;
    assert_eq!(
        (a.devices().len(), b.devices().len()),
        (1, 1),
        "pairing again renews it"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_kept_unless_both_agree() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    open_page(&a).await;
    let at_b = open_page(&b).await;

    let pairing = start_pairing(&a, at_b);
    shown(&b).await;
    shown(&a).await;
    a.answer_pairing(true);
    b.answer_pairing(false);
    assert_eq!(pairing.await.unwrap(), Err(PairError::Refused));
    assert_eq!(a.pair_view(), PairView::Failed(PairError::Refused));

    let pairing = start_pairing(&a, at_b);
    shown(&b).await;
    shown(&a).await;
    b.answer_pairing(true);
    a.answer_pairing(false);
    assert_eq!(pairing.await.unwrap(), Err(PairError::Refused));
    until("the end at the other device", || {
        matches!(b.pair_view(), PairView::Failed(PairError::Refused)).then_some(())
    })
    .await;
    assert_eq!((a.devices().len(), b.devices().len()), (0, 0));
    assert!(!a.settings().receive_links && !b.settings().receive_links);
}

#[tokio::test(flavor = "multi_thread")]
async fn guessing_the_number_ends_after_a_few_tries() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let b = app(dir.path(), "Pixel");
    let at_b = open_page(&b).await;
    let me = stranger();
    for _ in 0..5 {
        let answer = client::send(&me, at_b, None, PAIR, Some(start_step().to_string().as_bytes()), WAIT)
            .await
            .unwrap();
        let told: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
        let session = told["session"].as_str().unwrap();
        assert_eq!(call(&me, at_b, PAIR, Some(start_step())).await.1, "busy");
        let open = json!({"step": "open", "session": session, "nonce": "11".repeat(32)});
        assert_eq!(call(&stranger(), at_b, PAIR, Some(open.clone())).await.1, "refused");
        assert_eq!(
            call(&me, at_b, PAIR, Some(open.clone())).await.1,
            "refused",
            "it isn't what was committed to"
        );
        assert_eq!(call(&me, at_b, PAIR, Some(open)).await.1, "refused");
        assert_eq!(b.pair_view(), PairView::Idle, "no number is shown for it");
        let done = json!({"step": "done", "session": session});
        assert_eq!(call(&me, at_b, PAIR, Some(done)).await.1, "refused");
    }
    assert_eq!(call(&me, at_b, PAIR, Some(start_step())).await.1, "closed");
    assert!(!b.findable());
    assert_eq!(b.devices().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_cant_finish_without_the_person() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let b = app(dir.path(), "Pixel");
    let at_b = open_page(&b).await;
    let answer = |me: Identity, body: serde_json::Value| async move {
        let sent = client::send(&me, at_b, None, PAIR, Some(body.to_string().as_bytes()), WAIT).await;
        serde_json::from_slice::<serde_json::Value>(&sent.unwrap().body).unwrap()
    };
    let me = stranger();
    let (mine, theirs) = (from_hex(&me.id).unwrap(), from_hex(&id(&b)).unwrap());
    let nonce = [7; 32];
    let mut start = start_step();
    start["commit"] = to_hex(&pair::commitment(&mine, &theirs, &nonce)).into();
    let session = answer(me.clone(), start).await["session"].as_str().unwrap().to_owned();
    let open = json!({"step": "open", "session": session, "nonce": to_hex(&nonce)});
    let opening = tokio::spawn(answer(me.clone(), open.clone()));
    shown(&b).await;
    assert_eq!(answer(me.clone(), open).await["error"], "refused", "it is opened once");
    let done = json!({"step": "done", "session": session});
    assert_eq!(answer(me.clone(), done.clone()).await["error"], "refused");
    assert_eq!(b.devices().len(), 0);
    b.answer_pairing(true);
    assert_eq!(opening.await.unwrap()["ok"], true);
    assert_eq!(answer(stranger(), done.clone()).await["error"], "refused");
    assert_eq!(answer(me.clone(), done.clone()).await["ok"], true);
    assert_eq!(answer(me, done).await["ok"], true, "its last message may come twice");
    assert_eq!(b.devices().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_gets_nothing_but_the_pairing() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let at_b = open_page(&b).await;
    let me = stranger();
    let hello = json!({"v": 1, "type": "hello", "name": "x", "kind": "phone", "port": 1});
    assert_eq!(call(&me, at_b, HELLO, None).await, (200, String::new()));
    assert_eq!(
        call(&me, at_b, MESSAGE, Some(hello.clone())).await,
        (403, "unpaired".into())
    );
    b.update_settings(|s| s.receive_links = true);
    b.set_findable(false, "x", "1").await.unwrap();
    assert_eq!(call(&me, at_b, HELLO, None).await, (403, "unpaired".into()));
    assert_eq!(call(&me, at_b, PAIR, Some(start_step())).await, (403, "closed".into()));
    for path in ["/downloads", "/ping", "/add", "/"] {
        assert_eq!(call(&me, at_b, path, None).await.0, 404, "{path}");
    }
    assert_eq!(a.pair_with(&at_b.to_string()).await, Err(PairError::Closed));
    assert_eq!(a.pair_view(), PairView::Failed(PairError::Closed));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_extensions_code_works_as_before() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let b = app(dir.path(), "Pixel");
    b.update_settings(|s| s.receive_links = true);
    let port = b.start_receiver("Phone", "1.0.0").await.unwrap().unwrap();
    let code = b.receiver_code();
    let ping = format!("GET /ping HTTP/1.1\r\nX-Saganak-Code: {code}\r\n\r\n");
    assert!(plain(port, &ping).await.starts_with("HTTP/1.1 200"));
    let at_b = open_page(&b).await;
    assert_eq!(at_b.port(), port, "the port stays when the key is made");
    assert_eq!(b.receiver_code(), code);
    assert!(plain(port, &ping).await.starts_with("HTTP/1.1 200"));
    let hello = format!("GET /device/hello HTTP/1.1\r\nX-Saganak-Code: {code}\r\n\r\n");
    assert!(plain(port, &hello).await.starts_with("HTTP/1.1 404"));
    assert!(
        plain(port, "GET /ping HTTP/1.1\r\n\r\n")
            .await
            .starts_with("HTTP/1.1 401")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_device_is_a_stranger_again() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let (_, at_b) = pair(&a, &b).await;
    let key_of_a = a.device_key().unwrap();
    let hello = json!({"v": 1, "type": "hello", "name": "Desk 2", "kind": "computer", "port": 5});
    assert_eq!(call(&key_of_a, at_b, MESSAGE, Some(hello.clone())).await.0, 200);
    assert_eq!(b.devices()[0].name, "Desk 2");
    for (kind, known) in [
        ("linux", DeviceKind::Linux),
        ("mac", DeviceKind::Mac),
        ("a later one", DeviceKind::Computer),
    ] {
        let mut hello = hello.clone();
        hello["kind"] = kind.into();
        assert_eq!(call(&key_of_a, at_b, MESSAGE, Some(hello)).await.0, 200);
        assert_eq!(b.devices()[0].kind, known);
    }
    b.rename_device(&id(&a), "My desk");
    assert_eq!(call(&key_of_a, at_b, MESSAGE, Some(hello.clone())).await.0, 200);
    assert_eq!(b.devices()[0].name, "My desk");
    let newer = json!({"v": 2, "type": "other"});
    assert_eq!(call(&key_of_a, at_b, MESSAGE, Some(newer)).await.1, "version");

    b.set_findable(false, "x", "1").await.unwrap();
    b.remove_device(&id(&a));
    assert_eq!(
        call(&key_of_a, at_b, MESSAGE, Some(hello)).await,
        (403, "unpaired".into())
    );
    assert_eq!(call(&key_of_a, at_b, HELLO, None).await, (403, "unpaired".into()));

    pair(&a, &b).await;
    a.forget_device(&id(&b)).await;
    assert_eq!((a.devices().len(), b.devices().len()), (0, 0), "both forget it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_with_another_key_isnt_talked_to() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let old = id(&b);
    b.shutdown().await;
    drop(b);
    let other = app(dir.path(), "Impostor");
    let at_other = open_page(&other).await;
    let me = a.device_key().unwrap();
    let sent = client::send(&me, at_other, Some(&old), MESSAGE, Some(b"{}"), WAIT).await;
    assert_eq!(sent.unwrap_err(), ClientError::Broken);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_devices_are_found_and_named_only_while_they_may_be() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, c) = (
        app(dir.path(), "Desk"),
        app(dir.path(), "Pixel"),
        app(dir.path(), "Tablet"),
    );
    let (at_a, at_b, at_c) = (open_page(&a).await, open_page(&b).await, open_page(&c).await);
    c.update_settings(|s| s.receive_links = true);
    c.set_findable(false, "x", "1").await.unwrap();
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let nobody = SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, silent.local_addr().unwrap().port());
    let mut found = Vec::new();
    let me = a.device_key().unwrap();
    find::scan(&me, [at_a, at_b, at_c, nobody].into_iter(), |f| found.push(f)).await;
    found.sort_by_key(|f| f.name.is_none());
    let seen: Vec<_> = found.iter().map(|f| (f.address, f.name.as_deref())).collect();
    assert_eq!(seen, [(at_b, Some("Pixel")), (at_c, None)]);
    assert_eq!((found[0].id.clone(), found[1].id.clone()), (id(&b), id(&c)));
}

/// Listens with TLS as `me` and answers whatever is asked with `answer`.
async fn answering(me: Identity, answer: Vec<u8>) -> SocketAddrV4 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let acceptor = tokio_rustls::TlsAcceptor::from(me.server().unwrap());
        while let Ok((socket, _)) = listener.accept().await {
            let Ok(mut tls) = acceptor.accept(socket).await else {
                continue;
            };
            let _ = tls.write_all(&answer).await;
            let _ = tls.shutdown().await;
        }
    });
    SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, port)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_or_endless_answer_is_an_error() {
    let me = stranger();
    let half = b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n{".to_vec();
    let huge = b"HTTP/1.1 200 OK\r\nContent-Length: 99999999\r\n\r\n{".to_vec();
    let no_end = vec![b'x'; 64 * 1024];
    for answer in [half, huge, no_end, Vec::new()] {
        let at = answering(stranger(), answer).await;
        let sent = client::send(&me, at, None, HELLO, None, WAIT).await;
        assert_eq!(sent.unwrap_err(), ClientError::Broken);
    }
}

fn link(url: &str) -> AddMessage {
    AddMessage::of_urls([url.to_owned()])
}

async fn sent_is(app: &DownloadService, id: i64, state: SentState) {
    until(state.as_str(), || {
        app.sent().iter().any(|s| s.id == id && s.state == state).then_some(())
    })
    .await;
}

fn waiting(app: &DownloadService) -> Vec<RequestId> {
    let waits = |r: &saganak_domain::requests::IncomingRequest| r.state == RequestState::Waiting;
    app.requests().iter().filter(|r| waits(r)).map(|r| r.id).collect()
}

fn paused() -> AcceptHow {
    AcceptHow {
        paused: true,
        ..AcceptHow::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_sent_waits_there_and_its_answer_comes_back() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let first = a.send_to_device(&id(&b), link("https://example.com/a.zip")).unwrap()[0];
    sent_is(&a, first, SentState::Delivered).await;
    let request = b.requests().remove(0);
    assert_eq!(
        (request.sender.kind, request.sender.name.as_str()),
        (SenderKind::Device, "Desk")
    );
    assert_eq!((request.state, b.downloads().len()), (RequestState::Waiting, 0));
    assert_eq!(
        a.inner.db.sent().payload(first).unwrap(),
        None,
        "it isn't kept after it arrived"
    );

    assert_eq!(b.accept_requests(&[request.id], &paused()).accepted, 1);
    sent_is(&a, first, SentState::Accepted).await;
    assert_eq!(b.downloads()[0].url, "https://example.com/a.zip");
    until("the answer to be confirmed", || {
        b.due_answers(&id(&a)).is_empty().then_some(())
    })
    .await;

    let second = b.send_to_device(&id(&a), link("https://example.com/b.zip")).unwrap()[0];
    sent_is(&b, second, SentState::Delivered).await;
    let there = waiting(&a);
    a.reject_requests(&there);
    sent_is(&b, second, SentState::Rejected).await;
    assert!(a.restore_request(there[0]));
    sent_is(&b, second, SentState::Delivered).await;
    assert_eq!(a.downloads().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_message_makes_one_request() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let (_, at_b) = pair(&a, &b).await;
    let me = a.device_key().unwrap();
    let note = json!({"v": 1, "type": "request", "uid": "abc1", "add": {"items": [
        {"url": "https://example.com/a.zip"},
        {"url": "magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a"},
    ]}});
    let count = b.requests().len();
    for _ in 0..3 {
        assert_eq!(call(&me, at_b, MESSAGE, Some(note.clone())).await.0, 200);
    }
    assert_eq!(
        b.requests().len() - count,
        if cfg!(feature = "torrent") { 2 } else { 1 }
    );
    b.accept_requests(&waiting(&b), &paused());
    b.reject_requests(&waiting(&b));
    let after = b.requests().len();
    let sent = client::send(&me, at_b, None, MESSAGE, Some(note.to_string().as_bytes()), WAIT)
        .await
        .unwrap();
    let told: serde_json::Value = serde_json::from_slice(&sent.body).unwrap();
    assert_eq!(told["state"], "ACCEPTED", "one answer for the parts it was split into");
    assert_eq!((b.requests().len(), waiting(&b).len()), (after, 0));

    for bad in ["", "a#1", "a b"] {
        let mut other = note.clone();
        other["uid"] = bad.into();
        assert_eq!(call(&me, at_b, MESSAGE, Some(other)).await, (400, "message".into()));
    }
    let file = json!({"v": 1, "type": "request", "uid": "abc2", "add": {"items": [{"url": "file:///C:/a.torrent"}]}});
    assert_eq!(call(&me, at_b, MESSAGE, Some(file)).await, (400, "items".into()));
    if cfg!(feature = "torrent") {
        let torrent = json!({"v": 1, "type": "request", "uid": "abc3", "add": {"items": [
            {"url": "magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a", "torrent": "AAAA"},
        ]}});
        assert_eq!(call(&me, at_b, MESSAGE, Some(torrent)).await, (400, "items".into()));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_is_off_gets_it_once_later() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let (_, at_b) = pair(&a, &b).await;
    let id_of_b = id(&b);
    b.shutdown().await;
    drop(b);
    let kept = a.send_to_device(&id_of_b, link("https://example.com/a.zip")).unwrap()[0];
    let dropped = a.send_to_device(&id_of_b, link("https://example.com/b.zip")).unwrap()[0];
    until("a failed try", || {
        a.sent().iter().any(|s| s.id == kept && s.tries > 0).then_some(())
    })
    .await;
    until("taking it back", || a.cancel_sent(dropped).then_some(())).await;
    assert_eq!(a.sent().len(), 1);

    let b = app(dir.path(), "Pixel");
    let port = b.start_receiver("x", "1").await.unwrap().unwrap();
    assert_eq!(id(&b), id_of_b);
    if port != at_b.port() {
        // Another program took its port; the device says where it is now.
        b.refresh_from(&id(&a)).await;
    }
    a.retry_sent(kept);
    sent_is(&a, kept, SentState::Delivered).await;
    assert_eq!(b.requests().len(), 1);
    assert!(!a.cancel_sent(kept), "it already arrived");
}

#[tokio::test(flavor = "multi_thread")]
async fn sending_to_a_device_that_forgot_this_one_fails() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    b.remove_device(&id(&a));
    let sent = a.send_to_device(&id(&b), link("https://example.com/a.zip")).unwrap()[0];
    sent_is(&a, sent, SentState::Failed).await;
    assert_eq!(a.sent()[0].error.as_deref(), Some("unpaired"));
    assert_eq!(b.requests().len(), 0);
    a.remove_device(&id(&b));
    assert_eq!(
        a.send_to_device(&id(&b), link("https://example.com/a.zip")),
        Err(crate::RefusedRequest::Device)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_starts_nothing_unless_the_setting_is_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let send = |add: AddMessage| a.send_to_device(&id(&b), add).unwrap()[0];
    let off = send(link("https://example.com/off.zip"));
    sent_is(&a, off, SentState::Delivered).await;
    assert_eq!(b.downloads().len(), 0);

    b.update_settings(|s| s.accept_requests = true);
    let on = send(link("https://example.com/on.zip"));
    sent_is(&a, on, SentState::Accepted).await;
    let local = send(link("http://192.168.1.1/a.zip"));
    let page = send(link("https://www.youtube.com/watch?v=1"));
    sent_is(&a, local, SentState::Delivered).await;
    sent_is(&a, page, SentState::Delivered).await;
    let started: Vec<String> = b.downloads().into_iter().map(|d| d.url).collect();
    assert_eq!(started, ["https://example.com/on.zip"]);
    assert_eq!(waiting(&b).len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_arrives_with_all_its_options() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let mut d = Download::new("https://example.com/a.zip", "named.zip", 1);
    d.status = Status::Paused;
    d.options = RequestOptions {
        user_agent: Some("Agent".into()),
        referer: Some("https://example.com/".into()),
        cookies: Some("a=1".into()),
        basic_auth: Some("u:p".into()),
        headers: [("X-A".to_owned(), "1".to_owned())].into(),
        browser_tls: false,
    };
    d.mirrors = vec!["https://mirror.example/a.zip".into()];
    a.enqueue(vec![d.clone()]);
    let ids: Vec<_> = a.downloads().iter().map(|d| d.id).collect();
    let sent = a.send_to_device(&id(&b), a.sendable(&ids)).unwrap()[0];
    sent_is(&a, sent, SentState::Delivered).await;
    b.accept_requests(&waiting(&b), &paused());
    let got = b.downloads().remove(0);
    assert_eq!(
        (got.url, got.file_name, got.options, got.mirrors),
        (d.url, d.file_name, d.options, d.mirrors)
    );
}

impl DownloadService {
    /// Tells a device where this one is now, as opening the list of sent requests does.
    async fn refresh_from(&self, id: &str) {
        let device = self.devices().into_iter().find(|d| d.id == id).unwrap();
        assert!(self.write(&device, self.hello(), true).await.is_ok());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_lets_nothing_else_in() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let at_b = open_page(&b).await;
    let ping = format!("GET /ping HTTP/1.1\r\nX-Saganak-Code: {}\r\n\r\n", b.receiver_code());
    assert_eq!(plain(at_b.port(), &ping).await, "");
    assert_eq!(plain(at_b.port(), "GET / HTTP/1.1\r\n\r\n").await, "");
    pair(&a, &b).await;
    assert!(b.settings().receive_links, "the person agreed to receive");
    assert!(plain(at_b.port(), &ping).await.starts_with("HTTP/1.1 200"));
    b.update_settings(|s| s.receive_links = false);
    assert_eq!(plain(at_b.port(), &ping).await, "");
}

/// Someone between two devices with a key of their own, who passes on what each says with a commitment that holds for
/// that key.
async fn between(to: SocketAddrV4, to_id: String) -> SocketAddrV4 {
    use saganak_ipc::device_server::{read_body, read_head};
    let me = stranger();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let nonce = [9; 32];
    let commit = pair::commitment(&from_hex(&me.id).unwrap(), &from_hex(&to_id).unwrap(), &nonce);
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let me = me.clone();
            tokio::spawn(async move {
                let acceptor = tokio_rustls::TlsAcceptor::from(me.server().unwrap());
                let mut tls = tokio::io::BufReader::new(acceptor.accept(socket).await.unwrap());
                let (first, headers) = read_head(&mut tls).await.unwrap();
                let path = first.split(' ').nth(1).unwrap().to_owned();
                let body = read_body(&mut tls, &headers, 4096).await.ok().map(|body| {
                    let mut step: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    if step["commit"].is_string() {
                        step["commit"] = to_hex(&commit).into();
                    }
                    if step["nonce"].is_string() {
                        step["nonce"] = to_hex(&nonce).into();
                    }
                    step.to_string()
                });
                let body = body.as_ref().map(String::as_bytes);
                let wait = Duration::from_mins(1);
                let Ok(told) = client::send(&me, to, None, &path, body, wait).await else {
                    return;
                };
                let head = format!(
                    "HTTP/1.1 {} x\r\nContent-Length: {}\r\n\r\n",
                    told.status,
                    told.body.len()
                );
                let _ = tls.write_all(&[head.as_bytes(), &told.body].concat()).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, port)
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_in_between_gives_two_different_numbers() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    open_page(&a).await;
    let at_b = open_page(&b).await;
    let middle = between(at_b, id(&b)).await;
    let pairing = start_pairing(&a, middle);
    let (on_a, on_b) = (shown(&a).await, shown(&b).await);
    assert_ne!(on_a, on_b);
    b.answer_pairing(false);
    a.answer_pairing(false);
    assert_eq!(pairing.await.unwrap(), Err(PairError::Refused));
    assert_eq!((a.devices().len(), b.devices().len()), (0, 0));
    assert!(!a.settings().receive_links && !b.settings().receive_links);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_without_a_name_is_called_by_its_address() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let b = app(dir.path(), "Pixel");
    let at_b = open_page(&b).await;
    let me = stranger();
    let nonce = [7; 32];
    let mut start = start_step();
    start["name"] = " ".into();
    let commit = pair::commitment(&from_hex(&me.id).unwrap(), &from_hex(&id(&b)).unwrap(), &nonce);
    start["commit"] = to_hex(&commit).into();
    let sent = client::send(&me, at_b, None, PAIR, Some(start.to_string().as_bytes()), WAIT).await;
    let told: serde_json::Value = serde_json::from_slice(&sent.unwrap().body).unwrap();
    let open = json!({"step": "open", "session": told["session"], "nonce": to_hex(&nonce)});
    let opening = tokio::spawn(async move { call(&me, at_b, PAIR, Some(open)).await });
    shown(&b).await;
    assert!(matches!(b.pair_view(), PairView::Number { name, .. } if name == "127.0.0.1"));
    b.answer_pairing(false);
    assert_eq!(opening.await.unwrap().1, "refused");
}
