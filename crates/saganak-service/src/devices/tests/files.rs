//! Files offered to a paired device.

use std::time::Instant;

use saganak_domain::download::{DownloadId, ErrorKind, Failure};
use saganak_domain::network::{NetColumn, NetType, NetworkRule};
use saganak_domain::queues::WhenDone;
use saganak_domain::requests::{FileState, RequestKind, SentRequest};
use saganak_domain::settings::DeleteMode;
use saganak_testkit::sample_data;

use super::*;
use crate::{Hold, RefusedFiles, ServiceEvent, ShareFile};

const KB: u64 = 1024;
/// A file that takes minutes under [`slowly`].
const LARGE: usize = 8 << 20;

/// Writes a file to send.
fn file(dir: &Path, name: &str, bytes: &[u8]) -> ShareFile {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    share(&path)
}

fn share(path: &Path) -> ShareFile {
    ShareFile {
        place: path.to_string_lossy().into_owned(),
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
    }
}

/// Offers the files to the other device and waits until it has the request.
async fn offer(from: &DownloadService, to: &DownloadService, files: Vec<ShareFile>) -> (i64, RequestId) {
    let known = waiting(to);
    let sent = from.send_files(&id(to), files).unwrap();
    let request = until("the offer", || waiting(to).into_iter().find(|r| !known.contains(r))).await;
    (sent, request)
}

/// How fast files go between two devices on one computer, which is as fast as the program can be. Run by the Bench
/// workflow.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes minutes and only measures"]
async fn speed_between_devices() {
    const SIZE: usize = 2 << 30;
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let path = dir.path().join("large.bin");
    {
        use std::io::Write as _;
        let block: Vec<u8> = (0..1_usize << 20)
            .map(|i| u8::try_from(i * 31 % 251).unwrap())
            .collect();
        let mut file = std::fs::File::create(&path).unwrap();
        for _ in 0..SIZE / block.len() {
            file.write_all(&block).unwrap();
        }
        file.sync_all().unwrap();
    }
    for connections in [1, 2, 4] {
        let before: Vec<DownloadId> = b.downloads().iter().map(|d| d.id).collect();
        let (_, request) = offer(&a, &b, vec![share(&path)]).await;
        assert_eq!(b.accept_requests(&[request], &paused()).accepted, 1);
        let file = b
            .downloads()
            .into_iter()
            .map(|d| d.id)
            .find(|id| !before.contains(id))
            .unwrap();
        b.set_connections(file, connections);
        let started = Instant::now();
        b.resume(&[file]);
        let done = tokio::time::timeout(Duration::from_mins(5), async {
            loop {
                let d = b.download(file).unwrap();
                assert_ne!(d.status, Status::Failed, "{:?}", d.failure);
                if d.status == Status::Completed {
                    return d;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let done = done.await.unwrap();
        let took = started.elapsed().as_millis().max(1);
        println!("BENCH | {connections} | {} |", SIZE as u128 / took / 1000);
        std::fs::remove_file(done.file_ref.unwrap()).unwrap();
    }
    a.shutdown().await;
    b.shutdown().await;
}

fn sent_of(app: &DownloadService, id: i64) -> SentRequest {
    app.sent().into_iter().find(|s| s.id == id).unwrap()
}

/// A question for a file by whoever holds `me`: the status, and what was sent of it.
async fn ask(me: &Identity, to: (SocketAddrV4, &str), path: &str, headers: &str) -> (u16, Vec<u8>) {
    let head = format!("GET /device/file/{path} HTTP/1.1\r\n{headers}");
    let (status, _, mut body) = client::fetch(me, to.0, to.1, &head).await.unwrap();
    let mut bytes = Vec::new();
    let _ = body.read_to_end(&mut bytes).await;
    (status, bytes)
}

/// The same, for the reason of a refusal.
async fn refusal(me: &Identity, to: (SocketAddrV4, &str), path: &str, headers: &str) -> (u16, String) {
    let (status, body) = ask(me, to, path, headers).await;
    let told: serde_json::Value = serde_json::from_slice(&body).unwrap();
    (status, told["error"].as_str().unwrap().to_owned())
}

/// The headers that ask for `range` of the first file of something sent.
fn wanted(from: &DownloadService, sent: i64, range: &str) -> String {
    format!("Range: bytes={range}\r\nIf-Range: {}\r\n", from.sent_files(sent)[0].tag)
}

fn no(code: u16, error: &str) -> (u16, String) {
    (code, error.to_owned())
}

fn failure_of(d: &Download) -> Option<(ErrorKind, Option<&str>)> {
    d.failure.as_ref().map(|f| (f.kind, f.message.as_deref()))
}

async fn becomes(app: &DownloadService, id: DownloadId, status: Status) -> Download {
    until(status.as_str(), || app.download(id).filter(|d| d.status == status)).await
}

/// Pairs two apps and has the second one fetch a large file, which goes slowly until the limit is lifted.
async fn slowly(dir: &Path) -> (DownloadService, DownloadService, i64, DownloadId) {
    let (a, b) = (app(dir, "Desk"), app(dir, "Pixel"));
    pair(&a, &b).await;
    a.update_settings(|s| s.local_send_limit = 64 * KB);
    let (sent, request) = offer(&a, &b, vec![file(dir, "large.bin", &sample_data(LARGE))]).await;
    assert_eq!(b.accept_requests(&[request], &AcceptHow::default()).accepted, 1);
    until("the first bytes", || {
        a.sending().borrow().get(&sent).filter(|s| s.done >= 128 * KB).copied()
    })
    .await;
    let id = b.downloads()[0].id;
    (a, b, sent, id)
}

fn is_large(d: &Download) -> bool {
    std::fs::read(d.file_ref.as_ref().unwrap()).unwrap() == sample_data(LARGE)
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_wait_while_receiving_is_off() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    b.update_settings(|s| s.receive_links = false);
    let sent = a.send_to_device(&id(&b), link("https://example.com/a.zip")).unwrap()[0];
    until("a failed try", || (sent_of(&a, sent).tries > 0).then_some(())).await;
    assert_eq!((sent_of(&a, sent).state, b.requests().len()), (SentState::Queued, 0));
    b.update_settings(|s| s.receive_links = true);
    a.retry_sent(sent);
    sent_is(&a, sent, SentState::Delivered).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_says_whether_it_takes_files() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let (at_a, _) = pair(&a, &b).await;
    a.refresh_from(&id(&b)).await;
    assert_eq!(a.devices()[0].files, Some(true), "it said so in its answer");
    let (me, id_of_b) = (b.device_key().unwrap(), id(&b));
    b.shutdown().await;
    drop(b);
    let text = file(dir.path(), "a.txt", b"text");
    let mut hello = json!({"v": 1, "type": "hello", "name": "Pixel", "kind": "phone", "port": 1});
    assert_eq!(call(&me, at_a, MESSAGE, Some(hello.clone())).await.0, 200);
    assert_eq!(a.devices()[0].files, Some(false), "an older version says nothing of it");
    assert_eq!(a.send_files(&id_of_b, vec![text.clone()]), Err(RefusedFiles::Old));
    hello["features"] = json!(["something later", "files"]);
    assert_eq!(call(&me, at_a, MESSAGE, Some(hello)).await.0, 200);
    assert_eq!(a.devices()[0].files, Some(true));
    assert!(a.send_files(&id_of_b, vec![text]).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_to_an_older_version_fails() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let (key, id_of_b) = (b.device_key().unwrap(), id(&b));
    b.shutdown().await;
    drop(b);
    let old = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}".to_vec();
    let at = answering(key, old).await;
    assert!(a.change_book(|b| (b.devices[0].address, b.devices[0].files) = (Some(at), None)));
    let sent = a
        .send_files(&id_of_b, vec![file(dir.path(), "a.txt", b"text")])
        .unwrap();
    sent_is(&a, sent, SentState::Failed).await;
    assert_eq!(sent_of(&a, sent).error.as_deref(), Some("old"));
}

#[tokio::test(flavor = "multi_thread")]
async fn files_that_cant_be_read_arent_offered() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let good = file(dir.path(), "a.txt", b"text");
    let named = |name: &str| share(&dir.path().join(name));
    for bad in [named("missing.txt"), named("Desk")] {
        let name = bad.name.clone();
        let refused = a.send_files(&id(&b), vec![good.clone(), bad]);
        assert_eq!(refused, Err(RefusedFiles::Unreadable(name)));
    }
    assert_eq!(
        a.send_files(&id(&b), vec![good.clone(); 101]),
        Err(RefusedFiles::TooMany)
    );
    assert_eq!(a.send_files("ab", vec![good]), Err(RefusedFiles::Device));
    assert_eq!((a.sent().len(), b.requests().len()), (0, 0), "all of them or none");
}

#[tokio::test(flavor = "multi_thread")]
async fn offered_files_wait_until_their_own_setting_is_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    b.update_settings(|s| s.accept_requests = true);
    let files = vec![
        file(dir.path(), "a.txt", b"first"),
        file(dir.path(), "b.txt", b"second"),
    ];
    let (sent, request) = offer(&a, &b, files.clone()).await;
    let waits = b.request(request).unwrap();
    assert_eq!(
        (waits.kind, waits.items, waits.title.as_str()),
        (RequestKind::Files, 2, "a.txt")
    );
    assert_eq!(b.downloads().len(), 0);
    assert!(a.stop_sent(sent) && !a.stop_sent(sent));
    until("the offer to be taken back", || {
        b.request(request).filter(|r| r.state == RequestState::Expired)
    })
    .await;
    assert_eq!(b.accept_requests(&[request], &AcceptHow::default()).accepted, 0);

    b.update_settings(|s| (s.accept_requests, s.accept_files) = (false, true));
    let sent = a.send_files(&id(&b), files).unwrap();
    sent_is(&a, sent, SentState::Done).await;
    assert_eq!((b.downloads().len(), waiting(&b).len()), (2, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_is_checked_before_it_is_kept() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let (at_a, at_b) = pair(&a, &b).await;
    let me = a.device_key().unwrap();
    let file = json!({"no": 0, "name": "../a.txt", "size": 4, "tag": "\"4-1\""});
    let note = json!({"v": 1, "type": "offer", "uid": "abc1", "port": at_a.port(), "files": [file]});
    for _ in 0..3 {
        assert_eq!(call(&me, at_b, MESSAGE, Some(note.clone())).await.0, 200);
    }
    let requests = b.requests();
    assert_eq!((requests.len(), requests[0].title.as_str()), (1, "_a.txt"));
    let changed = |at: &str, value: serde_json::Value| {
        let mut note = note.clone();
        note["uid"] = "abc2".into();
        *note.pointer_mut(at).unwrap() = value;
        note
    };
    for (bad, error) in [
        (changed("/uid", "a/../b".into()), "message"),
        (changed("/files", json!([])), "files"),
        (changed("/files/0/no", 1.into()), "files"),
        (changed("/files/0/tag", "\"4-1\"\r\nX: 1".into()), "files"),
        (changed("/files/0/size", (-1).into()), "message"),
    ] {
        assert_eq!(call(&me, at_b, MESSAGE, Some(bad)).await, no(400, error));
    }

    let huge = changed("/files/0/size", (1_u64 << 62).into());
    b.update_settings(|s| s.accept_files = true);
    assert_eq!(call(&me, at_b, MESSAGE, Some(huge)).await.0, 200);
    let request = b
        .requests()
        .into_iter()
        .find(|r| r.uid.as_deref() == Some("abc2"))
        .unwrap();
    assert_eq!(request.state, RequestState::Waiting, "there is no room for it");
    let done = b.accept_requests(&[request.id], &AcceptHow::default());
    assert_eq!(
        (done.accepted, done.no_room.len(), done.no_room[0].0),
        (0, 1, request.id)
    );
    assert!(done.no_room[0].1 > 0);

    b.update_settings(|s| s.receive_links = false);
    let off = changed("/uid", "abc3".into());
    assert_eq!(call(&me, at_b, MESSAGE, Some(off)).await, no(503, "off"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_tells_whether_its_sender_can_be_reached() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let (at_a, at_b) = pair(&a, &b).await;
    let me = a.device_key().unwrap();
    let nobody = {
        let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        taken.local_addr().unwrap().port()
    };
    let file = json!({"no": 0, "name": "a.txt", "size": 4, "tag": "\"4-1\""});
    for (uid, port, reachable) in [("abc1", at_a.port(), true), ("abc2", nobody, false)] {
        let note = json!({"v": 1, "type": "offer", "uid": uid, "port": port, "files": [file]});
        let sent = client::send(&me, at_b, None, MESSAGE, Some(note.to_string().as_bytes()), WAIT).await;
        let told: serde_json::Value = serde_json::from_slice(&sent.unwrap().body).unwrap();
        assert_eq!(
            (&told["reachable"], &told["state"]),
            (&json!(reachable), &json!("WAITING"))
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_device_it_is_for_gets_a_file() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, c) = (
        app(dir.path(), "Desk"),
        app(dir.path(), "Pixel"),
        app(dir.path(), "Tablet"),
    );
    pair(&a, &c).await;
    let (at_a, _) = pair(&a, &b).await;
    file(dir.path(), "secret.txt", b"not offered");
    let (sent, _) = offer(&a, &b, vec![file(dir.path(), "a.txt", b"0123456789")]).await;
    sent_is(&a, sent, SentState::Delivered).await;
    let uid = sent_of(&a, sent).uid;
    let path = format!("{uid}/0");
    let (good, id_of_a) = (wanted(&a, sent, "2-5"), id(&a));
    let to = (at_a, id_of_a.as_str());
    let (me, other) = (b.device_key().unwrap(), c.device_key().unwrap());

    for path in [path.as_str(), "abc/0", "../secret.txt", ""] {
        assert_eq!(refusal(&stranger(), to, path, &good).await, no(403, "unpaired"));
        assert_eq!(refusal(&other, to, path, &good).await, no(404, "ended"));
    }
    for path in [&format!("{uid}/1"), &format!("{uid}/0/../../secret.txt"), &uid] {
        assert_eq!(refusal(&me, to, path, &good).await, no(404, "ended"), "{path}");
    }
    for range in ["10-", "5-2", "-3", "0-1,3-4"] {
        let headers = wanted(&a, sent, range);
        assert_eq!(refusal(&me, to, &path, &headers).await, no(416, "range"), "{range}");
    }
    assert_eq!(refusal(&me, to, &path, "").await, no(416, "range"));
    let old = "Range: bytes=0-\r\nIf-Range: \"1-1\"\r\n";
    assert_eq!(refusal(&me, to, &path, old).await, no(410, "changed"));
    assert_eq!(sent_of(&a, sent).state, SentState::Delivered, "nothing of it was given");

    assert_eq!(ask(&me, to, &path, &good).await, (206, b"2345".to_vec()));
    let much = wanted(&a, sent, "8-") + "X-Saganak-Have: 99999999999\r\n";
    assert_eq!(ask(&me, to, &path, &much).await, (206, b"89".to_vec()));
    assert_eq!(sent_of(&a, sent).state, SentState::Accepted);
    let stats = until("the figures", || a.sending().borrow().get(&sent).copied()).await;
    assert!(stats.done <= stats.total && stats.total == 10, "{stats:?}");

    assert!(a.stop_sent(sent));
    assert_eq!(refusal(&me, to, &path, &good).await, no(410, "stopped"));
    a.remove_device(&id(&b));
    assert_eq!(refusal(&me, to, &path, &good).await, no(403, "unpaired"));
}

#[tokio::test(flavor = "multi_thread")]
async fn offered_files_arrive_as_they_are() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    for app in [&a, &b] {
        // The limit for downloads is not for these.
        app.update_settings(|s| s.global_speed_limit = KB);
    }
    let large = sample_data(3 * 1024 * 1024 + 123);
    let list = b"#EXTM3U\n#EXTINF:5,\nhttps://example.com/a.ts\n".to_vec();
    let all = [("large.bin", large), ("empty.txt", Vec::new()), ("list.m3u8", list)];
    let files = all.iter().map(|(name, bytes)| file(dir.path(), name, bytes)).collect();
    let folder = dir.path().join("Pixel").join("downloads");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("large.bin"), "mine").unwrap();
    let (sent, request) = offer(&a, &b, files).await;
    assert_eq!(b.accept_requests(&[request], &AcceptHow::default()).accepted, 1);
    sent_is(&a, sent, SentState::Done).await;
    let offer = sent_of(&a, sent).offer.unwrap();
    assert_eq!((offer.files, offer.done), (3, offer.size));
    assert_eq!(
        std::fs::read(folder.join("large.bin")).unwrap(),
        b"mine",
        "it isn't replaced"
    );
    let got = b.downloads();
    for (name, bytes) in &all {
        let d = got
            .iter()
            .find(|d| d.file_name.starts_with(&name[..4]))
            .unwrap_or_else(|| panic!("{name}"));
        assert_eq!(d.status, Status::Completed, "{name}");
        assert!(std::fs::read(d.file_ref.as_ref().unwrap()).unwrap() == *bytes, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_changed_or_went_away_isnt_sent() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let mut offers = Vec::new();
    for (name, reason) in [("a.txt", "changed"), ("b.txt", "gone")] {
        let (sent, request) = offer(&a, &b, vec![file(dir.path(), name, b"text")]).await;
        offers.push((name, reason, sent, request));
    }
    // A letter about the ended offer could stop the download before the answer to it gives the reason.
    a.close_outbox();
    for (name, reason, sent, request) in offers {
        let path = dir.path().join(name);
        if reason == "gone" {
            std::fs::remove_file(path).unwrap();
        } else {
            std::fs::write(path, "another text").unwrap();
        }
        assert_eq!(b.accept_requests(&[request], &AcceptHow::default()).accepted, 1);
        let d = until("the failure", || {
            let named = |d: &Download| d.file_name == name && d.status == Status::Failed;
            b.downloads().into_iter().find(named)
        })
        .await;
        assert_eq!(failure_of(&d), Some((ErrorKind::OfferEnded, Some(reason))));
        sent_is(&a, sent, SentState::Failed).await;
        assert_eq!(sent_of(&a, sent).error.as_deref(), Some(reason));
        assert_eq!(a.sent_files(sent)[0].state, FileState::Lost);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_there_shows_here_and_it_goes_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, sent, id) = slowly(dir.path()).await;
    let offer = || sent_of(&a, sent).offer.unwrap();
    assert_eq!(
        (offer().size, a.sending().borrow()[&sent].total),
        (LARGE as u64, LARGE as u64)
    );
    b.pause(&[id]);
    until("the pause", || offer().paused.then_some(())).await;
    b.resume(&[id]);
    until("going on", || (!offer().paused).then_some(())).await;
    a.set_when_done(WhenDone::Quit);
    let mut events = a.subscribe();
    a.inner.check_done();
    assert_eq!(a.when_done(), WhenDone::Quit, "a file is on its way");
    a.update_settings(|s| s.local_send_limit = 0);
    assert!(is_large(&becomes(&b, id, Status::Completed).await));
    let done = tokio::time::timeout(WAIT, async {
        while !matches!(events.recv().await, Ok(ServiceEvent::AllDone(_))) {}
    });
    done.await.unwrap();
    sent_is(&a, sent, SentState::Done).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_deleted_there_ends_here() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, sent, id) = slowly(dir.path()).await;
    b.delete(&[id], DeleteMode::RecordAndFiles).await;
    sent_is(&a, sent, SentState::Failed).await;
    assert_eq!(sent_of(&a, sent).error.as_deref(), Some("cancelled"));
    assert_eq!(a.sent_files(sent)[0].state, FileState::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn files_taken_back_stop_there() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, sent, id) = slowly(dir.path()).await;
    assert!(a.stop_sent(sent));
    let d = becomes(&b, id, Status::Failed).await;
    assert_eq!(failure_of(&d), Some((ErrorKind::OfferEnded, Some("stopped"))));
    assert_eq!(sent_of(&a, sent).state, SentState::Stopped);
    until("the device to know", || {
        a.due_ends(&super::id(&b)).is_empty().then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_the_device_ends_what_goes_to_it() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, sent, id) = slowly(dir.path()).await;
    a.remove_device(&super::id(&b));
    let d = becomes(&b, id, Status::Failed).await;
    assert_eq!(failure_of(&d), Some((ErrorKind::OfferEnded, Some("unpaired"))));
    let sent = sent_of(&a, sent);
    assert_eq!(
        (sent.state, sent.error.as_deref()),
        (SentState::Failed, Some("unpaired"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_the_sender_ends_what_comes_from_it() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, _, id) = slowly(dir.path()).await;
    b.remove_device(&super::id(&a));
    let d = becomes(&b, id, Status::Failed).await;
    assert_eq!(failure_of(&d), Some((ErrorKind::OfferEnded, Some("unpaired"))));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_waits_for_its_device_and_goes_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, sent, id) = slowly(dir.path()).await;
    a.shutdown().await;
    drop(a);
    let d = until("waiting for the device", || {
        b.download(id).filter(Download::waits_for_device)
    })
    .await;
    assert!(d.downloaded_bytes > 0, "what arrived is kept");

    let a = app(dir.path(), "Desk");
    a.update_settings(|s| s.local_send_limit = 0);
    a.start_receiver("x", "1").await.unwrap().unwrap();
    // Its port may be another one now, and hearing from it wakes the download.
    a.refresh_from(&super::id(&b)).await;
    assert!(is_large(&becomes(&b, id, Status::Completed).await));
    sent_is(&a, sent, SentState::Done).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_gave_up_starts_once_its_device_is_heard_from() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let (sent, request) = offer(&a, &b, vec![file(dir.path(), "a.txt", b"text")]).await;
    assert_eq!(b.accept_requests(&[request], &paused()).accepted, 1);
    until("the pause", || sent_of(&a, sent).offer.unwrap().paused.then_some(())).await;
    let id = b.downloads()[0].id;
    b.inner.repo.update(id, |d| {
        d.status = Status::WaitingNetwork;
        d.failure = Some(Failure {
            kind: ErrorKind::Network,
            message: None,
        });
    });
    assert!(b.download(id).unwrap().waits_for_device());
    a.refresh_from(&super::id(&b)).await;
    becomes(&b, id, Status::Completed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_receiver_tells_how_far_its_files_are() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, c) = (
        app(dir.path(), "Desk"),
        app(dir.path(), "Pixel"),
        app(dir.path(), "Tablet"),
    );
    let (_, at_c) = pair(&a, &c).await;
    let (at_a, at_b) = pair(&a, &b).await;
    let (sent, _) = offer(&a, &b, vec![file(dir.path(), "a.txt", b"text")]).await;
    let uid = sent_of(&a, sent).uid;
    let news = |port: u16, no: u32, state: &str| {
        json!({"v": 1, "type": "hello", "name": "x", "kind": "phone", "port": port, "features": ["files"],
            "news": [{"uid": uid, "no": no, "state": state}]})
    };
    let state = || a.sent_files(sent)[0].state;
    let (me, other) = (b.device_key().unwrap(), c.device_key().unwrap());
    assert_eq!(
        call(&other, at_a, MESSAGE, Some(news(at_c.port(), 0, "DONE"))).await.0,
        200
    );
    for (no, word) in [(0, "LOST"), (0, "WAITING"), (0, "SOMETHING"), (7, "DONE")] {
        assert_eq!(call(&me, at_a, MESSAGE, Some(news(at_b.port(), no, word))).await.0, 200);
        assert_eq!(state(), FileState::Waiting, "{word}");
    }
    assert_eq!(
        call(&me, at_a, MESSAGE, Some(news(at_b.port(), 0, "DONE"))).await.0,
        200
    );
    assert_eq!((state(), sent_of(&a, sent).state), (FileState::Done, SentState::Done));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_kept_open_is_closed_after_its_last_offer() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, c) = (
        app(dir.path(), "Desk"),
        app(dir.path(), "Pixel"),
        app(dir.path(), "Tablet"),
    );
    pair(&a, &c).await;
    pair(&a, &b).await;
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "text").unwrap();
    let held = ShareFile {
        place: a.hold_file(std::fs::File::open(&path).unwrap()),
        name: "a.txt".into(),
    };
    let (first, _) = offer(&a, &c, vec![held.clone()]).await;
    let (second, request) = offer(&a, &b, vec![held.clone()]).await;
    assert!(a.stop_sent(first));
    assert!(
        a.inner.open_to_send(&held.place).is_ok(),
        "the other one still needs it"
    );
    b.accept_requests(&[request], &AcceptHow::default());
    sent_is(&a, second, SentState::Done).await;
    until("the file to be closed", || {
        a.inner.open_to_send(&held.place).is_err().then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_kept_open_has_to_be_picked_again_after_a_restart() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let named = file(dir.path(), "b.txt", b"named");
    let held = ShareFile {
        place: a.hold_file(std::fs::File::open(&named.place).unwrap()),
        name: "a.txt".into(),
    };
    let (alone, _) = offer(&a, &b, vec![held.clone()]).await;
    let (both, _) = offer(&a, &b, vec![held, named]).await;
    sent_is(&a, both, SentState::Delivered).await;
    a.shutdown().await;
    drop(a);
    let a = app(dir.path(), "Desk");
    let ended = sent_of(&a, alone);
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (SentState::Failed, Some("reselect"))
    );
    assert!(a.must_pick(&ended));
    let left = sent_of(&a, both);
    assert_eq!(left.state, SentState::Delivered);
    assert!(!a.must_pick(&left));
    let states: Vec<FileState> = a.sent_files(both).iter().map(|f| f.state).collect();
    assert_eq!(states, [FileState::Lost, FileState::Waiting]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_offer_can_be_made_again() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let text = file(dir.path(), "a.txt", b"text");
    let (sent, request) = offer(&a, &b, vec![text.clone()]).await;
    b.reject_requests(&[request]);
    sent_is(&a, sent, SentState::Rejected).await;
    let again = a.send_again(sent).unwrap();
    let request = until("the new offer", || waiting(&b).pop()).await;
    assert_eq!(b.request(request).unwrap().title, "a.txt");
    assert_eq!(sent_of(&a, sent).state, SentState::Rejected);
    sent_is(&a, again, SentState::Delivered).await;
    std::fs::remove_file(&text.place).unwrap();
    assert_eq!(a.send_again(again), Err(RefusedFiles::Unreadable("a.txt".into())));
    assert_eq!(
        sent_of(&a, again).state,
        SentState::Delivered,
        "it isn't lost for nothing"
    );
}

const WIFI: NetworkState = NetworkState {
    connected: true,
    unmetered: true,
    kind: Some(NetType::Wifi),
    public: false,
};

fn no_wifi() -> NetworkRule {
    let mut rule = NetworkRule::default();
    rule.set(NetColumn::Wifi, false);
    rule
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rule_for_sending_holds_files_back() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let ((a, network), b) = (app_on(dir.path(), "Desk", WIFI), app(dir.path(), "Pixel"));
    let (at_a, _) = pair(&a, &b).await;
    a.update_settings(|s| s.local_send_limit = 64 * KB);
    let (sent, _) = offer(&a, &b, vec![file(dir.path(), "large.bin", &sample_data(LARGE))]).await;
    let (me, id_of_a, id_of_b) = (b.device_key().unwrap(), id(&a), id(&b));
    let path = format!("{}/0", sent_of(&a, sent).uid);
    let (part, all) = (wanted(&a, sent, "0-3"), wanted(&a, sent, "0-"));
    let to = (at_a, id_of_a.as_str());
    assert!(!a.sending_held(&id_of_b));
    let whole = ask(&me, to, &path, &all);
    let ruled = async {
        until("the first bytes", || {
            a.sending().borrow().get(&sent).filter(|s| s.done > 0).copied()
        })
        .await;
        a.update_settings(|s| s.network_send = Some(no_wifi()));
    };
    let ((status, bytes), ()) = tokio::join!(whole, ruled);
    assert_eq!(status, 206);
    assert!(bytes.len() < LARGE, "it was cut");
    assert!(a.sending_held(&id_of_b));
    assert_eq!(refusal(&me, to, &path, &part).await, no(503, "network"));
    a.update_settings(|s| s.local_over_hotspot = true);
    assert!(!a.sending_held(&id_of_b), "it is on the hotspot");
    assert_eq!(ask(&me, to, &path, &part).await.0, 206);
    a.update_settings(|s| s.local_over_hotspot = false);
    assert_eq!(refusal(&me, to, &path, &part).await, no(503, "network"));
    network.send_replace(NetworkState {
        kind: Some(NetType::Wired),
        ..WIFI
    });
    assert_eq!(ask(&me, to, &path, &part).await.0, 206);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rule_for_receiving_holds_files_back() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, (b, _network)) = (app(dir.path(), "Desk"), app_on(dir.path(), "Pixel", WIFI));
    pair(&a, &b).await;
    b.update_settings(|s| s.network_receive = Some(no_wifi()));
    let (sent, request) = offer(&a, &b, vec![file(dir.path(), "a.txt", b"text")]).await;
    assert_eq!(b.accept_requests(&[request], &AcceptHow::default()).accepted, 1);
    let id = b.downloads()[0].id;
    let d = becomes(&b, id, Status::WaitingNetwork).await;
    assert!(!d.waits_for_device());
    assert_eq!(b.network_hold(id), Hold::Rule(vec![NetColumn::Wifi]));
    b.update_settings(|s| s.network_receive = None);
    becomes(&b, id, Status::Completed).await;
    sent_is(&a, sent, SentState::Done).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_here_holds_the_files_until_they_are_resumed() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, sent, id) = slowly(dir.path()).await;
    assert!(
        a.sent_files(sent)[0].done >= 128 * KB,
        "a file shows what already went out"
    );
    assert!(!a.resume_sent(sent), "it isn't paused");
    assert!(a.pause_sent(sent) && !a.pause_sent(sent));
    assert!(sent_of(&a, sent).offer.unwrap().on_hold);
    until("waiting for the device", || {
        b.download(id).filter(Download::waits_for_device)
    })
    .await;
    let (me, id_of_a) = (b.device_key().unwrap(), super::id(&a));
    let to = (b.devices()[0].address.unwrap(), id_of_a.as_str());
    let path = format!("{}/0", sent_of(&a, sent).uid);
    assert_eq!(
        refusal(&me, to, &path, &wanted(&a, sent, "0-3")).await,
        no(503, "paused")
    );

    a.update_settings(|s| s.local_send_limit = 0);
    assert!(a.resume_sent(sent));
    assert!(!sent_of(&a, sent).offer.unwrap().on_hold);
    assert!(is_large(&becomes(&b, id, Status::Completed).await));
    sent_is(&a, sent, SentState::Done).await;
    assert!(!a.pause_sent(sent), "it is over");
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_all_holds_what_is_sent_too() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let (accepted, request) = offer(&a, &b, vec![file(dir.path(), "a.txt", b"first")]).await;
    assert_eq!(b.accept_requests(&[request], &paused()).accepted, 1);
    sent_is(&a, accepted, SentState::Accepted).await;
    let (waits, _) = offer(&a, &b, vec![file(dir.path(), "b.txt", b"second")]).await;
    sent_is(&a, waits, SentState::Delivered).await;
    let held = || [accepted, waits].map(|id| sent_of(&a, id).offer.unwrap().on_hold);
    a.pause_all(false);
    assert_eq!(held(), [true, false], "the other one isn't accepted yet");
    let id = b.downloads()[0].id;
    b.inner.repo.update(id, |d| {
        d.status = Status::WaitingNetwork;
        d.failure = Some(Failure {
            kind: ErrorKind::Network,
            message: None,
        });
    });
    a.resume_all();
    assert_eq!(held(), [false, false]);
    becomes(&b, id, Status::Completed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_what_is_sent_stops_it_and_keeps_the_file() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b, sent, id) = slowly(dir.path()).await;
    let (uid, id_of_b) = (sent_of(&a, sent).uid, super::id(&b));
    a.remove_sent(&[sent]);
    assert_eq!(a.sent().len(), 0);
    let d = becomes(&b, id, Status::Failed).await;
    assert_eq!(d.failure.map(|f| f.kind), Some(ErrorKind::OfferEnded));
    until("the device to know", || a.due_ends(&id_of_b).is_empty().then_some(())).await;
    a.inner.devices.wake.notify_one();
    until("the record to go", || {
        a.inner
            .db
            .sent()
            .offered(&id_of_b, &uid)
            .unwrap()
            .is_none()
            .then_some(())
    })
    .await;
    assert_eq!(std::fs::read(dir.path().join("large.bin")).unwrap().len(), LARGE);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_sent_files_are_removed_and_a_refused_offer_stays_refused() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    let (at_a, _) = pair(&a, &b).await;
    let text = file(dir.path(), "a.txt", b"text");
    let (refused, request) = offer(&a, &b, vec![text.clone()]).await;
    b.reject_requests(&[request]);
    sent_is(&a, refused, SentState::Rejected).await;
    let (path, headers) = (format!("{}/0", sent_of(&a, refused).uid), wanted(&a, refused, "0-3"));
    // Nothing is told or dropped from here on.
    a.close_outbox();
    let queued = a.send_files(&id(&b), vec![text]).unwrap();
    let links = a.send_to_device(&id(&b), link("https://example.com/a.zip")).unwrap()[0];
    let uid = sent_of(&a, queued).uid;
    a.remove_sent(&[refused, queued, links]);
    let left: Vec<i64> = a.sent().iter().map(|s| s.id).collect();
    assert_eq!(left, [links]);
    assert_eq!(a.inner.db.sent().offered(&id(&b), &uid).unwrap(), None, "it never left");
    let (me, id_of_a) = (b.device_key().unwrap(), id(&a));
    let answer = refusal(&me, (at_a, id_of_a.as_str()), &path, &headers).await;
    assert_eq!(answer, no(410, "stopped"));
}
