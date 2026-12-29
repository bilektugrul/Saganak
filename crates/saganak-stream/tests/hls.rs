#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::format_push_string,
    clippy::items_after_statements
)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aes::Aes128;
use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockEncryptMut, KeyIvInit};
use saganak_domain::request::RequestOptions;
use saganak_engine::{EngineEvent, HostLimits, MemorySink, Patience, RateGate, Sink, Throttle};
use saganak_net::{ClientConfig, DownloadError, HttpClient};
use saganak_stream::hls::{self, Playlist};
use saganak_stream::{
    Media, Segment, SegmentStatus, StreamChoice, StreamDownloader, StreamHooks, StreamOptions, StreamProgress,
    Subtitle, load_media, load_stream,
};
use saganak_testkit::{Config, Fault, FileServer, Reply, TestServer, sample_data};

fn client() -> HttpClient {
    HttpClient::new(&ClientConfig {
        read_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    })
    .unwrap()
}

struct Random(u64);

impl Random {
    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len)
            .map(|_| {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                self.0.to_le_bytes()[0]
            })
            .collect()
    }
}

/// A realistic TS segment: each 188-byte packet starts with 0x47.
fn ts_segment(random: &mut Random, packets: usize) -> Vec<u8> {
    let mut b = random.bytes(packets * 188);
    for p in 0..packets {
        b[p * 188] = 0x47;
    }
    b
}

struct Fixture {
    server: FileServer,
    base: String,
    key: [u8; 16],
    png: Vec<u8>,
    plain: Vec<Vec<u8>>,
}

impl Fixture {
    async fn new() -> Self {
        let server = FileServer::start().await;
        let base = server.base();
        let mut random = Random(5);
        let key: [u8; 16] = random.bytes(16).try_into().unwrap();
        let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend(random.bytes(300));
        let plain = (0..6).map(|i| ts_segment(&mut random, 200 + i)).collect();
        Self {
            server,
            base,
            key,
            png,
            plain,
        }
    }

    fn joined(&self, which: impl Fn(usize) -> bool) -> Vec<u8> {
        self.plain
            .iter()
            .enumerate()
            .filter(|(i, _)| which(*i))
            .flat_map(|(_, s)| s.clone())
            .collect()
    }

    fn encrypt(&self, data: &[u8], sequence: u64) -> Vec<u8> {
        let mut iv = [0u8; 16];
        iv[8..].copy_from_slice(&sequence.to_be_bytes());
        cbc::Encryptor::<Aes128>::new(&self.key.into(), &iv.into()).encrypt_padded_vec_mut::<Pkcs7>(data)
    }

    /// The master is ".txt"; the quality playlist and segments look like images; segments are AES-128 encrypted.
    fn publish(&self) {
        self.server.put("/key.bin", self.key.to_vec());
        self.server.put(
            "/master.txt",
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow/list.txt\n\
             #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,CODECS=\"avc1.640028,mp4a.40.2\"\nhigh/list.txt\n",
        );
        self.server
            .put("/low/list.txt", "#EXTM3U\n#EXTINF:4,\nnope.png\n#EXT-X-ENDLIST\n");
        let mut list = String::from(
            "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:10\n#EXT-X-KEY:METHOD=AES-128,URI=\"/key.bin\"\n",
        );
        for (i, seg) in self.plain.iter().enumerate() {
            list.push_str(&format!("#EXTINF:4.0,\nseg{i}.png\n"));
            let mut body = self.png.clone();
            body.extend(self.encrypt(seg, 10 + i as u64));
            self.server.put(&format!("/high/seg{i}.png"), body);
        }
        list.push_str("#EXT-X-ENDLIST\n");
        self.server.put("/high/list.txt", list);
    }

    /// A plain playlist whose segments in `absent` are listed but missing on the server.
    fn publish_with_missing(&self, dir: &str, absent: &[usize]) {
        let mut list = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
        for (i, seg) in self.plain.iter().enumerate() {
            list.push_str(&format!("#EXTINF:4.0,\nseg{i}.ts\n"));
            if !absent.contains(&i) {
                self.server.put(&format!("/{dir}/seg{i}.ts"), seg.clone());
            }
        }
        list.push_str("#EXT-X-ENDLIST\n");
        self.server.put(&format!("/{dir}/list.txt"), list);
    }

    async fn media(&self, path: &str) -> saganak_stream::Media {
        load_media(&client(), &format!("{}{path}", self.base), &RequestOptions::default())
            .await
            .unwrap()
            .unwrap()
            .1
    }
}

fn downloader(
    media: saganak_stream::Media,
    sink: &Arc<MemorySink>,
    options: StreamOptions,
    hooks: StreamHooks,
) -> StreamDownloader {
    StreamDownloader::new(client(), media, RequestOptions::default(), sink.clone(), options, hooks)
}

type Saved = Arc<Mutex<Vec<StreamProgress>>>;

fn saving() -> (StreamHooks, Saved) {
    let saved: Saved = Arc::default();
    let log = Arc::clone(&saved);
    (
        StreamHooks {
            on_checkpoint: Box::new(move |p| log.lock().unwrap().push(p.clone())),
            ..StreamHooks::default()
        },
        saved,
    )
}

type Events = Arc<Mutex<Vec<EngineEvent>>>;

fn recording() -> (StreamHooks, Events) {
    let events: Events = Arc::default();
    let log = Arc::clone(&events);
    (
        StreamHooks {
            on_event: Box::new(move |e| log.lock().unwrap().push(e.clone())),
            ..StreamHooks::default()
        },
        events,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disguised_encrypted_stream_is_joined_byte_exact() {
    let f = Fixture::new().await;
    f.publish();
    let (url, media) = load_media(&client(), &format!("{}/master.txt", f.base), &RequestOptions::default())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(url, format!("{}/high/list.txt", f.base));
    let dir = saganak_tempdir::tempdir().unwrap();
    let sink = Arc::new(MemorySink::default());
    let (hooks, saved) = saving();
    let options = StreamOptions {
        checkpoint_interval: Duration::ZERO,
        ..StreamOptions::new(4, dir.path().join("s"))
    };
    let d = downloader(media, &sink, options, hooks);
    let result = d.run().await.unwrap();
    let expected = f.joined(|_| true);
    assert_eq!(sink.bytes(), expected);
    assert_eq!(
        result,
        StreamProgress {
            segments: 6,
            bytes: expected.len() as u64,
            ..StreamProgress::default()
        }
    );
    assert_eq!(d.total_bytes(), Some(expected.len() as u64));
    assert_eq!(saved.lock().unwrap().last(), Some(&result));
}

#[tokio::test(flavor = "multi_thread")]
async fn segments_join_while_downloading_up_to_the_first_gap() {
    let f = Fixture::new().await;
    f.publish_with_missing("gap", &[3]);
    let media = f.media("/gap/list.txt").await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let segments = dir.path().join("s");
    let sink = Arc::new(MemorySink::default());
    let (hooks, _) = saving();
    let options = StreamOptions {
        join_early: true,
        ..StreamOptions::new(1, &segments)
    };
    let d = downloader(media, &sink, options, hooks);
    assert_eq!(d.download().await.unwrap(), 1);
    use SegmentStatus::{Done, Failed, Merged};
    assert_eq!(
        d.stream_segments().iter().map(|s| s.status).collect::<Vec<_>>(),
        [Merged, Merged, Merged, Failed, Done, Done]
    );
    assert_eq!(sink.bytes(), f.joined(|i| i < 3));
    d.merge().await.unwrap();
    assert_eq!(sink.bytes(), f.joined(|i| i != 3));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_segment_file_is_downloaded_again() {
    let f = Fixture::new().await;
    f.publish_with_missing("crash", &[]);
    let media = f.media("/crash/list.txt").await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let segments = dir.path().join("s");
    std::fs::create_dir_all(&segments).unwrap();
    std::fs::write(segments.join("000001.seg"), b"").unwrap();
    let sink = Arc::new(MemorySink::default());
    downloader(media, &sink, StreamOptions::new(3, &segments), StreamHooks::default())
        .run()
        .await
        .unwrap();
    assert!(sink.bytes() == f.joined(|_| true));
}

/// A disk that takes 300 ms to sync.
#[derive(Default)]
struct SlowSink(MemorySink);

impl Sink for SlowSink {
    fn write_at(&self, position: u64, data: &[u8]) -> std::io::Result<()> {
        self.0.write_at(position, data)
    }

    fn read_at(&self, position: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.0.read_at(position, buf)
    }

    fn sync(&self) -> std::io::Result<()> {
        std::thread::sleep(Duration::from_millis(300));
        Ok(())
    }

    fn truncate(&self, size: u64) -> std::io::Result<()> {
        self.0.truncate(size)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_joined_or_saved_after_a_download_stopped() {
    let f = Fixture::new().await;
    f.publish_with_missing("stop", &[]);
    let media = f.media("/stop/list.txt").await;
    f.server.route("/stop/", |path, file| Reply {
        delay: match path {
            "/stop/seg0.ts" => Duration::from_millis(300),
            "/stop/seg5.ts" => Duration::from_secs(60),
            _ => Duration::from_millis(200),
        },
        ..Reply::ok(file.unwrap())
    });
    let dir = saganak_tempdir::tempdir().unwrap();
    let sink = Arc::new(SlowSink::default());
    let (hooks, saved) = saving();
    let options = StreamOptions {
        join_early: true,
        checkpoint_interval: Duration::ZERO,
        ..StreamOptions::new(2, dir.path().join("s"))
    };
    let d = StreamDownloader::new(client(), media, RequestOptions::default(), sink.clone(), options, hooks);
    let task = tokio::spawn(async move { d.download().await });
    let waited = tokio::time::timeout(Duration::from_secs(20), async {
        while saved.lock().unwrap().iter().all(|p| p.segments == 0) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "nothing was joined: {:?}", saved.lock().unwrap());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let (count, joined) = (saved.lock().unwrap().len(), sink.0.bytes().len() as u64);
    assert_eq!(saved.lock().unwrap().last().unwrap().bytes, joined);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(saved.lock().unwrap().len(), count);
    assert_eq!(sink.0.bytes().len() as u64, joined);
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_segments_wait_in_their_files_until_merge_skips_them() {
    let f = Fixture::new().await;
    f.publish_with_missing("tail", &[1, 4, 5]);
    let media = f.media("/tail/list.txt").await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let segments = dir.path().join("s");
    let sink = Arc::new(MemorySink::default());
    let (hooks, saved) = saving();
    let first = downloader(media.clone(), &sink, StreamOptions::new(4, &segments), hooks);
    assert_eq!(first.download().await.unwrap(), 3);
    assert_eq!(sink.bytes(), [] as [u8; 0]);
    let statuses = first.stream_segments();
    use SegmentStatus::{Done, Failed};
    assert_eq!(
        statuses.iter().map(|s| s.status).collect::<Vec<_>>(),
        [Done, Failed, Done, Done, Failed, Failed]
    );
    assert_eq!(statuses[4].error.as_deref(), Some("404"));
    assert!((statuses[4].start - 16.0).abs() < 0.001);
    let last = saved.lock().unwrap().last().cloned().unwrap();
    let missing: BTreeMap<usize, String> = [1, 4, 5].map(|i| (i, "404".to_owned())).into();
    assert_eq!(last.failed, missing);
    assert_eq!(StreamProgress::decode(&last.encode()), Some(last.clone()));

    f.server.reset_hits();
    let (hooks, events) = recording();
    let options = StreamOptions {
        resume: Some(last),
        retry: Some(BTreeSet::new()),
        ..StreamOptions::new(4, &segments)
    };
    let second = downloader(media, &sink, options, hooks);
    assert_eq!(second.download().await.unwrap(), 3);
    assert_eq!(f.server.hits(), 0, "downloaded segments aren't asked for again");
    let result = second.merge().await.unwrap();
    let expected = f.joined(|i| [0, 2, 3].contains(&i));
    assert_eq!(sink.bytes(), expected);
    assert_eq!(
        result,
        StreamProgress {
            segments: 6,
            bytes: expected.len() as u64,
            skipped: vec![1, 4, 5],
            failed: BTreeMap::new()
        }
    );
    let skipped: Vec<EngineEvent> = events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, EngineEvent::SegmentsSkipped { .. }))
        .cloned()
        .collect();
    assert_eq!(skipped, [EngineEvent::SegmentsSkipped { count: 3, seconds: 12 }]);
    assert!(!segments.exists(), "segment files are deleted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_fetches_only_the_chosen_failed_segment() {
    let f = Fixture::new().await;
    f.publish_with_missing("middle", &[2, 3]);
    let media = f.media("/middle/list.txt").await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let segments = dir.path().join("s");
    let sink = Arc::new(MemorySink::default());
    let (hooks, saved) = saving();
    assert_eq!(
        downloader(media.clone(), &sink, StreamOptions::new(4, &segments), hooks)
            .download()
            .await
            .unwrap(),
        2
    );
    f.server.put("/middle/seg2.ts", f.plain[2].clone());
    f.server.put("/middle/seg3.ts", f.plain[3].clone());
    f.server.reset_hits();
    let resume = saved.lock().unwrap().last().cloned();
    let (hooks, saved) = saving();
    let options = StreamOptions {
        resume,
        retry: Some(BTreeSet::from([2])),
        ..StreamOptions::new(4, &segments)
    };
    let retried = downloader(media.clone(), &sink, options, hooks);
    assert_eq!(retried.download().await.unwrap(), 1);
    assert_eq!(f.server.hits(), 1);
    assert_eq!(retried.stream_segments()[2].status, SegmentStatus::Done);
    let resume = saved.lock().unwrap().last().cloned();
    let all = downloader(
        media,
        &sink,
        StreamOptions {
            resume,
            ..StreamOptions::new(4, &segments)
        },
        StreamHooks::default(),
    );
    assert_eq!(all.download().await.unwrap(), 0);
    all.merge().await.unwrap();
    assert_eq!(sink.bytes(), f.joined(|_| true));
}

#[tokio::test(flavor = "multi_thread")]
async fn merging_resumes_after_an_interruption() {
    let f = Fixture::new().await;
    f.publish_with_missing("merge", &[]);
    let media = f.media("/merge/list.txt").await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let segments = dir.path().join("s");
    downloader(
        media.clone(),
        &Arc::new(MemorySink::default()),
        StreamOptions::new(4, &segments),
        StreamHooks::default(),
    )
    .download()
    .await
    .unwrap();
    let first_three = f.joined(|i| i < 3);
    for i in 0..3 {
        std::fs::remove_file(segments.join(format!("{i:06}.seg"))).unwrap();
    }
    let mut leftover = first_three.clone();
    leftover.extend([0u8; 999]);
    let sink = Arc::new(MemorySink::with_bytes(leftover));
    f.server.reset_hits();
    let resume = StreamProgress {
        segments: 3,
        bytes: first_three.len() as u64,
        ..StreamProgress::default()
    };
    let d = downloader(
        media,
        &sink,
        StreamOptions {
            resume: Some(resume),
            ..StreamOptions::new(4, &segments)
        },
        StreamHooks::default(),
    );
    assert_eq!(d.download().await.unwrap(), 0);
    d.merge().await.unwrap();
    assert_eq!(f.server.hits(), 0);
    assert_eq!(sink.bytes(), f.joined(|_| true));
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_segments_that_fail_again_keep_waiting_for_review() {
    let f = Fixture::new().await;
    f.publish_with_missing("again", &[1, 2, 3, 4]);
    let media = f.media("/again/list.txt").await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let segments = dir.path().join("s");
    let sink = Arc::new(MemorySink::default());
    let (hooks, saved) = saving();
    assert_eq!(
        downloader(media.clone(), &sink, StreamOptions::new(4, &segments), hooks)
            .download()
            .await
            .unwrap(),
        4
    );
    let resume = saved.lock().unwrap().last().cloned();
    let options = StreamOptions {
        resume,
        ..StreamOptions::new(4, &segments)
    };
    assert_eq!(
        downloader(media, &sink, options, StreamHooks::default())
            .download()
            .await
            .unwrap(),
        4
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn every_segment_failing_means_an_expired_link() {
    let f = Fixture::new().await;
    f.publish_with_missing("expired", &[0, 1, 2, 3, 4, 5]);
    let media = f.media("/expired/list.txt").await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let error = downloader(
        media,
        &Arc::new(MemorySink::default()),
        StreamOptions::new(4, dir.path()),
        StreamHooks::default(),
    )
    .download()
    .await
    .unwrap_err();
    assert_eq!(error.http_code(), 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn resumes_after_joined_segments() {
    let f = Fixture::new().await;
    f.publish();
    let media = f.media("/high/list.txt").await;
    let first_two = f.joined(|i| i < 2);
    let mut leftover = first_two.clone();
    leftover.extend([0u8; 1234]);
    let sink = Arc::new(MemorySink::with_bytes(leftover));
    f.server.reset_hits();
    let dir = saganak_tempdir::tempdir().unwrap();
    let resume = StreamProgress {
        segments: 2,
        bytes: first_two.len() as u64,
        ..StreamProgress::default()
    };
    downloader(
        media,
        &sink,
        StreamOptions {
            resume: Some(resume),
            ..StreamOptions::new(2, dir.path().join("s"))
        },
        StreamHooks::default(),
    )
    .run()
    .await
    .unwrap();
    assert_eq!(sink.bytes(), f.joined(|_| true));
    assert_eq!(f.server.hits(), 5, "only the 4 remaining segments and the key");
}

#[tokio::test(flavor = "multi_thread")]
async fn backs_off_when_the_server_limits_requests() {
    let f = Fixture::new().await;
    let mut random = Random(11);
    let segs: Vec<Vec<u8>> = (0..40).map(|_| ts_segment(&mut random, 50)).collect();
    let mut list = String::from("#EXTM3U\n");
    for (i, s) in segs.iter().enumerate() {
        list.push_str(&format!("#EXTINF:2,\nr{i}.ts\n"));
        f.server.put(&format!("/rate/r{i}.ts"), s.clone());
    }
    list.push_str("#EXT-X-ENDLIST\n");
    let Playlist::Media(media) = hls::parse(&list, &format!("{}/rate/list.m3u8", f.base)) else {
        panic!()
    };
    // Like Cloudflare: more than 6 requests within 300 ms get everyone a 429 for a second.
    let times = Arc::new(Mutex::new((VecDeque::<Instant>::new(), None::<Instant>)));
    let refused = Arc::new(AtomicUsize::new(0));
    let (window, count) = (Arc::clone(&times), Arc::clone(&refused));
    f.server.route("/rate/", move |_, file| {
        let now = Instant::now();
        let mut w = window.lock().unwrap();
        w.0.push_back(now);
        while w
            .0
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_millis(300))
        {
            w.0.pop_front();
        }
        if w.0.len() > 6 {
            w.1 = Some(now + Duration::from_secs(1));
        }
        match file {
            Some(body) if w.1.is_none_or(|until| now >= until) => Reply {
                delay: Duration::from_millis(30),
                ..Reply::ok(body)
            },
            _ => {
                count.fetch_add(1, Ordering::SeqCst);
                Reply::status(429)
            }
        }
    });
    let learned: Arc<Mutex<Vec<HostLimits>>> = Arc::default();
    let log = Arc::clone(&learned);
    let gate = Arc::new(RateGate::with(
        8,
        None,
        300,
        20,
        Box::new(move |l| log.lock().unwrap().push(*l)),
    ));
    let (hooks, events) = recording();
    let dir = saganak_tempdir::tempdir().unwrap();
    let options = StreamOptions {
        max_retries: 2,
        gate_for: Arc::new(move |_| Arc::clone(&gate)),
        ..StreamOptions::new(8, dir.path().join("s"))
    };
    let sink = Arc::new(MemorySink::default());
    downloader(media, &sink, options, hooks).run().await.unwrap();
    assert_eq!(sink.bytes(), segs.concat());
    assert!(refused.load(Ordering::SeqCst) > 0, "the limit was hit");
    let first = learned.lock().unwrap()[0];
    assert!(first.concurrent < 8, "connections drop after the limit: {first:?}");
    assert!(first.interval_ms >= 20, "requests are spaced: {first:?}");
    assert!(
        !events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, EngineEvent::SegmentRetry { .. })),
        "request-limit tries don't use up retries"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_banned_mirror_is_replaced_by_another() {
    let f = Fixture::new().await;
    let bodies: Vec<Vec<u8>> = (0..6u8)
        .map(|i| (0..188 * 3).map(|b| if b % 188 == 0 { 0x47 } else { i + 1 }).collect())
        .collect();
    for (i, b) in bodies.iter().enumerate() {
        f.server.put(&format!("/m2/f/{i}.jpg"), b.clone());
        f.server.put(&format!("/m3/f/{i}.jpg"), b.clone());
    }
    let banned = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&banned);
    f.server.route("/m1/", move |_, _| {
        count.fetch_add(1, Ordering::SeqCst);
        Reply::status(429)
    });
    let base = &f.base;
    let mut list = format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#NP-HOSTS:{base}/m1/f|{base}/m2/f\n#NP-FB:{base}/m3/f\n");
    for i in 0..bodies.len() {
        list.push_str(&format!(
            "#EXTINF:4,\n{base}/m{}/f/{i}.jpg\n",
            if i % 2 == 0 { 1 } else { 2 }
        ));
    }
    list.push_str("#EXT-X-ENDLIST\n");
    f.server.put("/mirrors.txt", list);
    let media = f.media("/mirrors.txt").await;
    assert_eq!(
        media.mirrors,
        [format!("{base}/m1/f"), format!("{base}/m2/f"), format!("{base}/m3/f")]
    );
    let gates: Arc<Mutex<BTreeMap<String, Arc<RateGate>>>> = Arc::default();
    let prefix = base.clone();
    let gate_for = Arc::new(move |url: &str| {
        let key = url
            .strip_prefix(prefix.as_str())
            .unwrap_or(url)
            .chars()
            .take(3)
            .collect::<String>();
        Arc::clone(
            gates
                .lock()
                .unwrap()
                .entry(key)
                .or_insert_with(|| Arc::new(RateGate::new(4, None))),
        )
    });
    let (hooks, events) = recording();
    let dir = saganak_tempdir::tempdir().unwrap();
    let sink = Arc::new(MemorySink::default());
    downloader(
        media,
        &sink,
        StreamOptions {
            gate_for,
            ..StreamOptions::new(4, dir.path().join("s"))
        },
        hooks,
    )
    .run()
    .await
    .unwrap();
    assert_eq!(sink.bytes(), bodies.concat());
    assert!(
        (1..=3).contains(&banned.load(Ordering::SeqCst)),
        "only requests sent before the first refusal reach the banned mirror: {banned:?}"
    );
    let events = events.lock().unwrap();
    assert!(
        events.iter().any(|e| matches!(e, EngineEvent::MirrorLimited { .. })),
        "{events:?}"
    );
    assert!(!events.iter().any(|e| matches!(e, EngineEvent::RequestLimit { .. })));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_known_limited_server_gets_one_connection_from_the_start() {
    let f = Fixture::new().await;
    f.publish_with_missing("one", &[]);
    let media = f.media("/one/list.txt").await;
    f.server.route("/one/", |_, file| Reply {
        delay: Duration::from_millis(40),
        ..Reply::ok(file.unwrap())
    });
    f.server.reset_peak();
    let gate = Arc::new(RateGate::new(8, HostLimits::decode("1:0")));
    let dir = saganak_tempdir::tempdir().unwrap();
    let options = StreamOptions {
        gate_for: Arc::new(move |_| Arc::clone(&gate)),
        ..StreamOptions::new(8, dir.path().join("s"))
    };
    downloader(media, &Arc::new(MemorySink::default()), options, StreamHooks::default())
        .run()
        .await
        .unwrap();
    assert_eq!(f.server.peak_concurrent(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn ranges_are_cut_out_when_the_server_sends_the_whole_file() {
    let f = Fixture::new().await;
    let mut list = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    let mut at = 0;
    for seg in &f.plain {
        list.push_str(&format!("#EXTINF:4.0,\n#EXT-X-BYTERANGE:{}@{at}\nall.ts\n", seg.len()));
        at += seg.len();
    }
    list.push_str("#EXT-X-ENDLIST\n");
    f.server.route("/whole/all.ts", |_, file| Reply {
        whole: true,
        ..Reply::ok(file.unwrap())
    });
    for from in ["cut", "whole"] {
        f.server.put(&format!("/{from}/list.txt"), list.clone());
        f.server.put(&format!("/{from}/all.ts"), f.joined(|_| true));
        let media = f.media(&format!("/{from}/list.txt")).await;
        let dir = saganak_tempdir::tempdir().unwrap();
        let sink = Arc::new(MemorySink::default());
        downloader(
            media,
            &sink,
            StreamOptions::new(3, dir.path().join("s")),
            StreamHooks::default(),
        )
        .run()
        .await
        .unwrap();
        assert!(sink.bytes() == f.joined(|_| true), "{from}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_segment_whose_connection_goes_quiet_is_asked_again() {
    let f = Fixture::new().await;
    f.publish_with_missing("quiet", &[]);
    let media = f.media("/quiet/list.txt").await;
    let quiet = AtomicUsize::new(0);
    f.server.route("/quiet/", move |path, file| Reply {
        stall_after: (path.ends_with("seg2.ts") && quiet.fetch_add(1, Ordering::SeqCst) == 0).then_some(20_000),
        ..Reply::ok(file.unwrap())
    });
    let dir = saganak_tempdir::tempdir().unwrap();
    let sink = Arc::new(MemorySink::default());
    let (hooks, events) = recording();
    let options = StreamOptions {
        patience: Patience {
            among_others: Duration::from_secs(1),
            alone: Duration::from_secs(2),
        },
        ..StreamOptions::new(3, dir.path().join("s"))
    };
    let started = Instant::now();
    downloader(media, &sink, options, hooks).run().await.unwrap();
    assert!(sink.bytes() == f.joined(|_| true));
    let took = started.elapsed();
    let events = events.lock().unwrap();
    assert!(took < Duration::from_secs(9), "{took:?}: {events:?}");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, EngineEvent::SegmentRetry { message, .. } if message.contains("quiet"))),
        "{events:?}"
    );
}

const PART: u64 = 320 * 1024;

/// Downloads a file of two parts over one connection and returns the ranges it asked for, and how many slow parts
/// moved to a new connection.
async fn two_parts(config: Config, options: impl FnOnce(StreamOptions) -> StreamOptions) -> (Vec<String>, usize) {
    let data = sample_data(2 * PART as usize);
    let server = TestServer::start(data.clone(), config).await;
    let part = |i: u64| Segment {
        url: server.url(),
        duration: 1.0,
        sequence: i,
        key: None,
        range: Some((i * PART, (i + 1) * PART - 1)),
    };
    let media = Media {
        segments: vec![part(0), part(1)],
        end_list: true,
        init: None,
        extension: "m4a".into(),
        mirrors: Vec::new(),
    };
    let dir = saganak_tempdir::tempdir().unwrap();
    let sink = Arc::new(MemorySink::default());
    let options = options(StreamOptions::new(1, dir.path().join("s")));
    let (hooks, events) = recording();
    downloader(media, &sink, options, hooks).run().await.unwrap();
    assert!(sink.bytes() == data);
    let ranges = server.requests().iter().map(|r| r.headers["range"].clone()).collect();
    let moved = events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, EngineEvent::SlowPartMoved { .. }))
        .count();
    (ranges, moved)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rest_of_a_crawling_part_is_asked_for_again() {
    let crawling = || Config {
        faults: vec![(1, Fault::SlowAfter(32 * 1024, Duration::from_millis(200)))],
        ..Config::default()
    };
    let crawl_after = Duration::from_millis(300);
    let (ranges, moved) = two_parts(crawling(), |o| StreamOptions { crawl_after, ..o }).await;
    assert_eq!((ranges.len(), moved), (3, 1), "{ranges:?}");
    let (first, last) = ranges[2]
        .strip_prefix("bytes=")
        .and_then(|r| r.split_once('-'))
        .unwrap();
    assert!(
        first.parse::<u64>().unwrap() >= PART + 32 * 1024,
        "what had arrived is kept: {ranges:?}"
    );
    assert_eq!(last.parse::<u64>().unwrap(), 2 * PART - 1);

    let (limited, moved) = two_parts(crawling(), |o| StreamOptions {
        crawl_after,
        throttles: vec![Arc::new(Throttle::new(1 << 30))],
        ..o
    })
    .await;
    assert_eq!(
        (limited.len(), moved),
        (2, 0),
        "under a speed limit it goes on: {limited:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_asked_again_when_every_part_is_slow() {
    let slow = Config {
        chunk_delay: Duration::from_millis(50),
        ..Config::default()
    };
    let (ranges, moved) = two_parts(slow, |o| StreamOptions {
        crawl_after: Duration::from_millis(200),
        ..o
    })
    .await;
    assert_eq!((ranges.len(), moved), (2, 0), "{ranges:?}");
}

/// Some sites write "mp4a" for silent video too; separate audio tracks with their own playlists are used.
#[tokio::test(flavor = "multi_thread")]
async fn separate_audio_is_used_even_when_the_quality_claims_audio_and_the_choice_is_honoured() {
    let f = Fixture::new().await;
    let base = &f.base;
    f.server.put(
        "/m.txt",
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"g\",NAME=\"Turkish\",DEFAULT=YES,URI=\"aud1.txt\"\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"g\",NAME=\"Original Audio\",DEFAULT=NO,URI=\"aud2.txt\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1920x1080,CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"g\"\nv1080.txt\n\
         #EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=854x480,CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"g\"\nv480.txt\n",
    );
    for name in ["aud1", "aud2", "v1080", "v480"] {
        f.server.put(
            &format!("/{name}.txt"),
            format!("#EXTM3U\n#EXTINF:4,\n{name}.ts\n#EXT-X-ENDLIST\n"),
        );
    }
    let subs = vec![
        Subtitle {
            url: format!("{base}/tr.vtt"),
            label: Some("Turkish".into()),
            ..Subtitle::default()
        },
        Subtitle {
            url: format!("{base}/en.vtt"),
            label: Some("English".into()),
            ..Subtitle::default()
        },
    ];
    let (c, url, opts) = (client(), format!("{base}/m.txt"), RequestOptions::default());
    let names = |s: &saganak_stream::Stream| s.audio.iter().map(|t| t.name.clone().unwrap()).collect::<Vec<_>>();

    let all = load_stream(&c, &url, &opts, true, &StreamChoice::default())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(all.video.url, format!("{base}/v1080.txt"));
    assert_eq!(names(&all), ["Turkish", "Original Audio"]);
    assert_eq!(all.audio_options, ["Turkish", "Original Audio"]);

    let choice = StreamChoice {
        video: Some(format!("{base}/v480.txt")),
        audio: Some(vec!["Original Audio".into()]),
        subtitles: subs[..1].to_vec(),
        ..StreamChoice::default()
    };
    let chosen = load_stream(&c, &url, &opts, true, &choice).await.unwrap().unwrap();
    assert_eq!(chosen.video.url, format!("{base}/v480.txt"));
    assert_eq!(names(&chosen), ["Original Audio"]);
    assert_eq!(chosen.audio_options, ["Turkish", "Original Audio"]);
    assert_eq!(chosen.subtitles, subs[..1]);
    assert_eq!(chosen.extension(), "mp4");

    let by_bandwidth = StreamChoice {
        video: Some("gone".into()),
        video_bandwidth: 900_000,
        ..StreamChoice::default()
    };
    let picked = load_stream(&c, &url, &opts, true, &by_bandwidth)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(picked.video.url, format!("{base}/v480.txt"));

    let no_ffmpeg = StreamChoice {
        subtitles: subs,
        ..StreamChoice::default()
    };
    let plain = load_stream(&c, &url, &opts, false, &no_ffmpeg).await.unwrap().unwrap();
    assert!(plain.audio.is_empty() && plain.subtitles.is_empty() && !plain.needs_mux());
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_files_are_not_playlists() {
    let f = Fixture::new().await;
    f.server.put("/doc.txt", "hello");
    assert!(
        load_media(&client(), &format!("{}/doc.txt", f.base), &RequestOptions::default())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn live_streams_are_rejected() {
    let Playlist::Media(media) = hls::parse("#EXTM3U\n#EXTINF:4,\na.ts\n", "http://127.0.0.1:1/live.m3u8") else {
        panic!()
    };
    let dir = saganak_tempdir::tempdir().unwrap();
    let error = downloader(
        media,
        &Arc::new(MemorySink::default()),
        StreamOptions::new(1, dir.path()),
        StreamHooks::default(),
    )
    .run()
    .await
    .unwrap_err();
    assert!(matches!(error, DownloadError::Unknown(_)), "{error:?}");
}
