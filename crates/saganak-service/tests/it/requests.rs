use std::path::Path;

use saganak_domain::log::LogFilter;
use saganak_domain::requests::{IncomingRequest, RequestId, RequestKind, RequestState, Sender, SenderKind};
use saganak_engine::now_ms;
use saganak_ipc::AddMessage;
use saganak_ipc::message::{Item, ItemStream};
use saganak_service::{RefusedRequest, RequestPayload};
use saganak_store::{Database, NewRequest};

use crate::service::{ONLINE, start};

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
        let text: String = log.iter().map(|e| format!("{} {:?}\n", e.message, e.detail)).collect();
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

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.service.request_payload(rejected).is_some() || app.service.request(gone).is_some() {
        assert!(std::time::Instant::now() < deadline);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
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
