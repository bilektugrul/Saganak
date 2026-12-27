#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::download::{Status, StorageKind};
use saganak_domain::log::LogFilter;
use saganak_domain::output::{Container, OutputSpec};
use saganak_domain::queues::Queue;
use saganak_domain::request::PageSource;
use saganak_domain::requests::{IncomingRequest, RequestId, RequestKind, RequestState, Sender, SenderKind};
use saganak_engine::now_ms;
use saganak_ipc::lan::Peer;
use saganak_ipc::message::{Item, ItemStream};
use saganak_ipc::{AddMessage, Message};
use saganak_service::{AcceptHow, AcceptQueue, Notifier, RefusedRequest, RequestPayload, remote};
use saganak_store::{Database, NewRequest};
use saganak_testkit::{Config, TestServer, sample_data};

use crate::service::{OFFLINE, ONLINE, start, start_telling, wait_for};

fn firefox() -> Sender {
    Sender {
        kind: SenderKind::Extension,
        key: "ext:firefox".into(),
        name: "Firefox".into(),
    }
}

fn links(urls: &[&str]) -> RequestPayload {
    RequestPayload {
        add: AddMessage::of_urls(urls.iter().map(|u| (*u).to_owned())),
        ..RequestPayload::default()
    }
}

fn with_cookies(url: &str, cookies: &str) -> RequestPayload {
    let mut p = links(&[url]);
    p.add.items[0].cookies = Some(cookies.into());
    p
}

/// Saves a request before the app opens.
fn saved(dir: &Path, state: RequestState, received_at: i64) -> RequestId {
    let db = Database::open(dir.join("saganak.db")).unwrap();
    let request = IncomingRequest {
        id: RequestId(0),
        sender: firefox(),
        uid: None,
        received_at,
        answered_at: (state != RequestState::Waiting).then_some(received_at),
        state,
        kind: RequestKind::Links,
        title: "old.zip".into(),
        hosts: "example.com".into(),
        items: 1,
        cookies: true,
        choose: false,
    };
    let payload = serde_json::to_string(&with_cookies("https://example.com/old.zip", "secret=1")).unwrap();
    db.requests()
        .insert_all(&[NewRequest {
            request: &request,
            link_key: "old",
            payload: &payload,
        }])
        .unwrap()[0]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_waits_across_a_restart_and_starts_nothing() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let id = {
        let app = start(dir.path(), ONLINE, |_| {});
        let ids = app
            .service
            .receive_request(firefox(), None, with_cookies("https://example.com/a.zip", "secret=1"))
            .unwrap();
        assert_eq!(app.service.downloads().len(), 0);
        app.service.logger().flush().await;
        let log = app.service.logger().query(&LogFilter {
            limit: 100,
            ..LogFilter::default()
        });
        let text = format!("{log:?}");
        assert!(text.contains("Request from Firefox: 1 links, example.com"), "{text}");
        assert!(!text.contains("secret"), "{text}");
        app.service.shutdown().await;
        ids[0]
    };
    let app = start(dir.path(), ONLINE, |_| {});
    let list = app.service.requests();
    assert_eq!((list.len(), list[0].id, list[0].state), (1, id, RequestState::Waiting));
    assert_eq!((list[0].title.as_str(), list[0].cookies), ("a.zip", true));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_downloaded_is_refused() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |s| s.torrent_enabled = false);
    for url in [
        "file:///C:/a.torrent",
        r"\\host\share\x.torrent",
        "magnet:?xt=urn:btih:aaaa",
    ] {
        assert_eq!(
            app.service.receive_request(firefox(), None, links(&[url])),
            Err(RefusedRequest::Items),
            "{url}"
        );
    }
    assert_eq!(app.service.requests().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_link_waits_once_with_its_latest_cookies() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |_| {});
    let send = |p: RequestPayload| app.service.receive_request(firefox(), None, p).unwrap();
    let first = send(with_cookies("https://example.com/a.zip", "a=1"));
    let again = send(with_cookies("https://example.com/a.zip", "a=2"));
    assert_eq!(first, again);
    assert_eq!(app.service.requests().len(), 1);
    let payload = app.service.request_payload(first[0]).unwrap();
    assert_eq!(payload.add.items[0].cookies.as_deref(), Some("a=2"));

    let quality = |bandwidth| RequestPayload {
        add: AddMessage {
            items: vec![Item {
                url: "https://example.com/v.m3u8".into(),
                stream: Some(ItemStream {
                    bandwidth,
                    ..ItemStream::default()
                }),
                ..Item::default()
            }],
            ..AddMessage::default()
        },
        ..RequestPayload::default()
    };
    send(quality(1));
    send(quality(2));
    assert_eq!(app.service.requests().len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_senders_number_is_answered_as_before() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |_| {});
    let send = || {
        let p = links(&["https://www.youtube.com/watch?v=1", "https://example.com/a.zip"]);
        app.service.receive_request(firefox(), Some("u1"), p).unwrap()
    };
    let ids = send();
    assert_eq!(ids.len(), 2);
    app.service.reject_requests(&ids);
    assert_eq!(send(), ids);
    assert_eq!(app.service.request(ids[0]).unwrap().state, RequestState::Rejected);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_so_many_requests_wait() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |_| {});
    let send = |sender: Sender, n: u32| {
        app.service
            .receive_request(sender, None, links(&[&format!("https://example.com/{n}.zip")]))
    };
    let mut ids = Vec::new();
    for n in 0..100 {
        ids.extend(send(firefox(), n).unwrap());
    }
    assert_eq!(send(firefox(), 100), Err(RefusedRequest::Full));
    assert!(send(firefox(), 5).is_ok(), "one that waits already is refreshed");
    let chrome = Sender {
        key: "ext:chrome".into(),
        ..firefox()
    };
    assert!(send(chrome, 100).is_ok());
    assert_eq!(app.service.reject_requests(&ids[..1]), 1);
    assert!(send(firefox(), 101).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_request_can_come_back() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |_| {});
    let payload = with_cookies("https://example.com/a.zip", "a=1");
    let id = app.service.receive_request(firefox(), None, payload.clone()).unwrap()[0];
    assert_eq!(app.service.reject_requests(&[id]), 1);
    assert_eq!(app.service.reject_requests(&[id]), 0);
    assert!(app.service.restore_request(id));
    assert!(!app.service.restore_request(id));
    assert_eq!(app.service.request(id).unwrap().state, RequestState::Waiting);
    assert_eq!(app.service.request_payload(id), Some(payload));
    assert!(app.service.finish_request(id));
    assert!(!app.service.finish_request(id));
    assert_eq!(app.service.request_payload(id), None);
    assert!(!app.service.restore_request(id));
}

#[tokio::test(flavor = "multi_thread")]
async fn old_requests_expire_without_their_cookies_and_can_come_back() {
    const DAY: i64 = 86_400_000;
    let dir = saganak_tempdir::tempdir().unwrap();
    let expired = saved(dir.path(), RequestState::Waiting, now_ms() - 7 * DAY - 1);
    let rejected = saved(dir.path(), RequestState::Rejected, now_ms() - DAY);
    let gone = saved(dir.path(), RequestState::Rejected, now_ms() - 8 * DAY);
    let app = start(dir.path(), ONLINE, |_| {});
    let list = app.service.requests();
    let state = |id| list.iter().find(|r| r.id == id).map(|r| r.state);
    assert_eq!(state(expired), Some(RequestState::Expired));
    let payload = app.service.request_payload(expired).unwrap();
    assert_eq!(payload.add.items[0].url, "https://example.com/old.zip");
    assert_eq!(payload.add.items[0].cookies, None);
    assert!(app.service.restore_request(expired));
    assert_eq!(app.service.requests()[0].state, RequestState::Waiting);

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app.service.request_payload(rejected).is_some() || app.service.request(gone).is_some() {
        assert!(std::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!app.service.restore_request(rejected));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_half_accepted_request_waits_again() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let id = saved(dir.path(), RequestState::Accepted, now_ms());
    let app = start(dir.path(), ONLINE, |_| {});
    let r = app.service.request(id).unwrap();
    assert_eq!((r.state, r.answered_at), (RequestState::Waiting, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_accepted_request_downloads_each_link_with_its_own_cookies() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |s| s.max_concurrent = 2);
    let data = sample_data(20_000);
    let first = TestServer::start(data.clone(), Config::default()).await;
    let second = TestServer::start(data.clone(), Config::default()).await;
    let mut p = links(&[&first.url(), &second.url()]);
    for (item, (name, cookies)) in p.add.items.iter_mut().zip([("one.bin", "a=1"), ("two.bin", "b=2")]) {
        item.cookies = Some(cookies.into());
        item.file_name = Some(name.into());
    }
    let ids = app.service.receive_request(firefox(), None, p).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(first.requests().len() + second.requests().len(), 0);

    let done = app.service.accept_requests(&ids, &AcceptHow::default());
    assert_eq!((done.accepted, done.choose.len()), (1, 0));
    assert_eq!(app.service.accept_requests(&ids, &AcceptHow::default()).accepted, 0);
    assert_eq!(app.service.request(ids[0]).unwrap().state, RequestState::Accepted);
    assert_eq!(app.service.request_payload(ids[0]), None);
    let downloads = app.service.downloads();
    assert_eq!(downloads.len(), 2);
    for d in downloads {
        let d = wait_for(&app, d.id, "download", |d| d.status == Status::Completed).await;
        assert_eq!(std::fs::read(d.file_ref.unwrap()).unwrap(), data);
    }
    for (server, own) in [(&first, "a=1"), (&second, "b=2")] {
        let seen = server.requests();
        assert!(seen.iter().all(|r| r.headers.get("cookie").is_some_and(|c| c == own)));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_needs_a_choice_keeps_waiting() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |_| {});
    let page = links(&["https://www.youtube.com/watch?v=1"]);
    let mut chosen = page.clone();
    chosen.add.items[0].page = Some(PageSource::default());
    let mut ids = app.service.receive_request(firefox(), None, page).unwrap();
    if app.service.ytdlp().is_none() {
        ids.extend(app.service.receive_request(firefox(), None, chosen).unwrap());
    }
    let done = app.service.accept_requests(&ids, &AcceptHow::default());
    assert_eq!((done.accepted, &done.choose), (0, &ids));
    assert_eq!(app.service.downloads().len(), 0);
    assert!(app.service.requests().iter().all(|r| r.state == RequestState::Waiting));
}

#[tokio::test(flavor = "multi_thread")]
async fn accepting_follows_the_settings_and_what_was_chosen() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let folder = dir.path().join("elsewhere").to_string_lossy().into_owned();
    let app = start(dir.path(), OFFLINE, |s| {
        s.queues = vec![Queue::new("Night"), Queue::new("Day")];
        s.default_queue = Some("Night".into());
        s.default_connections = 3;
    });
    let accept = |url: &str, change: &dyn Fn(&mut Item), how: AcceptHow| {
        let mut p = links(&[url]);
        change(&mut p.add.items[0]);
        let ids = app.service.receive_request(firefox(), None, p).unwrap();
        app.service.accept_requests(&ids, &how);
        app.service.downloads().into_iter().max_by_key(|d| d.id).unwrap()
    };
    let plain = accept(
        "https://example.com/a[1-3].jpg?token=1",
        &|i| {
            i.mirrors = vec!["https://mirror.example/a.jpg".into()];
            i.checksum = Some("a".repeat(64));
            i.output = Some(OutputSpec {
                container: Some(Container::Mp3),
                ..OutputSpec::default()
            });
        },
        AcceptHow::default(),
    );
    assert_eq!(app.service.downloads().len(), 1, "a pattern isn't expanded");
    assert_eq!(plain.queue.as_deref(), Some("Night"));
    assert_eq!((plain.connections, plain.user_named), (3, false));
    assert_eq!(plain.mirrors, ["https://mirror.example/a.jpg"]);
    assert!(plain.checksum.is_some());
    assert_eq!(plain.output.container, None, "there is no ffmpeg");

    let changed = accept(
        "https://example.com/b.zip",
        &|i| i.file_name = Some("named.zip".into()),
        AcceptHow {
            paused: true,
            queue: AcceptQueue::Named("Day".into()),
            folder: Some((StorageKind::Path, Some(folder.clone()))),
        },
    );
    assert_eq!((changed.file_name.as_str(), changed.user_named), ("named.zip", true));
    assert_eq!(
        (changed.status, changed.queue.as_deref()),
        (Status::Paused, Some("Day"))
    );
    assert_eq!(changed.storage.dir_ref, Some(folder));

    let main = accept(
        "https://example.com/c.zip",
        &|_| {},
        AcceptHow {
            queue: AcceptQueue::Main,
            ..AcceptHow::default()
        },
    );
    assert_eq!(main.queue, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_setting_starts_what_needs_no_choice_and_stays_off_the_local_network() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), OFFLINE, |_| {});
    let send = |uid: Option<&str>, urls: &[&str]| app.service.receive_request(firefox(), uid, links(urls)).unwrap();
    let state = |id| app.service.request(id).unwrap().state;
    let earlier = send(Some("u1"), &["https://example.com/early.zip"])[0];
    app.service.update_settings(|s| s.accept_requests = true);
    assert_eq!(state(earlier), RequestState::Waiting);
    assert_eq!(send(Some("u1"), &["https://example.com/early.zip"]), [earlier]);
    assert_eq!(
        state(earlier),
        RequestState::Waiting,
        "a repeated number changes nothing"
    );

    let plain = send(None, &["https://example.com/a.zip"])[0];
    assert_eq!(state(plain), RequestState::Accepted);
    assert_eq!(app.service.request_payload(plain), None);
    assert_eq!(app.service.downloads().len(), 1);

    let page = send(None, &["https://www.youtube.com/watch?v=1"])[0];
    let local = send(None, &["https://example.com/b.zip", "http://192.168.1.1/reboot"])[0];
    assert_eq!(
        (state(page), state(local)),
        (RequestState::Waiting, RequestState::Waiting)
    );
    assert_eq!(app.service.downloads().len(), 1);
    assert_eq!(
        app.service
            .receive_request(firefox(), None, links(&["file:///C:/a.zip"])),
        Err(RefusedRequest::Items)
    );
    let mut with_mirror = links(&["https://example.com/c.zip"]);
    with_mirror.add.items[0].mirrors = vec!["http://nas/c.zip".into()];
    let mirrored = app.service.receive_request(firefox(), None, with_mirror).unwrap()[0];
    assert_eq!(state(mirrored), RequestState::Waiting);

    assert_eq!(send(None, &["https://example.com/early.zip"]), [earlier]);
    assert_eq!(state(earlier), RequestState::Accepted, "sent again, it counts as new");
}

#[derive(Default)]
struct Told(std::sync::Mutex<Vec<(String, usize)>>);

impl Notifier for Told {
    fn request_waiting(&self, request: &IncomingRequest, waiting: usize) {
        self.0.lock().unwrap().push((request.title.clone(), waiting));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_another_device_sends_is_notified_and_not_too_often() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let told = Arc::new(Told::default());
    let app = start_telling(dir.path(), ONLINE, None, told.clone(), |_| {});
    let send = |sender: Sender, url: &str| app.service.receive_request(sender, None, links(&[url])).unwrap();
    let lan = || Sender {
        kind: SenderKind::Lan,
        key: "lan:192.168.1.5".into(),
        name: "192.168.1.5".into(),
    };
    send(firefox(), "https://example.com/a.zip");
    assert_eq!(told.0.lock().unwrap().len(), 0);
    send(lan(), "https://example.com/b.zip");
    send(lan(), "https://example.com/c.zip");
    assert_eq!(*told.0.lock().unwrap(), [("b.zip".to_owned(), 2)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn links_from_the_network_wait_and_show_in_the_list_reply() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), OFFLINE, |_| {});
    let peer = Peer {
        ip: "192.168.1.5".parse().unwrap(),
        user_agent: None,
    };
    let mut add = AddMessage::of_urls(["https://example.com/a.zip".to_owned()]);
    add.direct = true;
    let reply = remote::receive(&app.service, add.clone(), &peer);
    assert!(reply.ok && reply.pending);
    assert_eq!(app.service.downloads().len(), 0);
    let sender = &app.service.requests()[0].sender;
    assert_eq!((sender.kind, sender.key.as_str()), (SenderKind::Lan, "lan:192.168.1.5"));
    assert_eq!(sender.name, "Remote control · 192.168.1.5");
    let list = remote::answer(&app.service, &Message::List, &tokio::runtime::Handle::current()).unwrap();
    assert_eq!(list.waiting, Some(1));

    app.service.update_settings(|s| s.accept_requests = true);
    assert!(!remote::receive(&app.service, add, &peer).pending);
    assert_eq!(app.service.downloads().len(), 1);
}
