//! Runs against the real yt-dlp and `YouTube`: `SAGANAK_YTDLP=<path to yt-dlp> cargo test -p saganak-ytdlp --test real -- --ignored`.

use saganak_domain::request::RequestOptions;
use saganak_net::tunnel::Tunnel;
use saganak_net::{ClientConfig, HttpClient};
use saganak_ytdlp::{Extractor, FormatKind, Page, ProbeOptions, stream};

#[tokio::test]
#[ignore = "needs yt-dlp and the internet"]
async fn reads_youtube_through_the_local_proxy_and_fetches_a_range() {
    let program = std::env::var("SAGANAK_YTDLP").expect("SAGANAK_YTDLP");
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let tunnel = Tunnel::start(client.resolver(), None).await.unwrap();
    let options = ProbeOptions {
        proxy: Some(tunnel.proxy_url()),
        ..ProbeOptions::default()
    };
    let page = Extractor::new(program)
        .probe("https://www.youtube.com/watch?v=jNQXAC9IVRw", &options)
        .await
        .unwrap();
    let Page::Video(video) = page else { panic!("a video") };
    let audio = video
        .formats
        .iter()
        .filter(|f| f.kind == FormatKind::Audio && f.url.is_some() && f.size.is_some())
        .max_by(|a, b| a.bitrate.partial_cmp(&b.bitrate).unwrap())
        .expect("an audio format");
    let mut request = RequestOptions::default();
    request.headers.extend(audio.headers.clone());
    let track = stream::track(&client, audio, video.duration, &request).await.unwrap();
    let segment = &track.media.segments[0];
    let (start, end) = segment.range.unwrap();
    let mut ranged = request.clone();
    ranged.headers.insert("Range".into(), format!("bytes={start}-{end}"));
    let response = client.send(client.get(&segment.url, &ranged, None)).await.unwrap();
    assert_eq!(response.status().as_u16(), 206);
    let body = response.bytes().await.unwrap();
    assert_eq!(body.len() as u64, end - start + 1);
}

#[tokio::test]
#[ignore = "needs yt-dlp and the internet"]
async fn streams_a_channel_entry_by_entry() {
    use saganak_ytdlp::ListEvent;
    let program = std::env::var("SAGANAK_YTDLP").expect("SAGANAK_YTDLP");
    let extractor = Extractor::new(program);
    let started = std::time::Instant::now();
    let mut stream = extractor
        .stream_list(
            "https://www.youtube.com/@YouTube/videos",
            &ProbeOptions::default(),
            1,
            120,
        )
        .unwrap();
    let Some(ListEvent::List { title, .. }) = stream.next().await.unwrap() else {
        panic!("the list first")
    };
    let first = started.elapsed();
    let mut entries = 0;
    while let Some(event) = stream.next().await.unwrap() {
        assert!(matches!(event, ListEvent::Entry(_)));
        entries += 1;
    }
    stream.finish().await.unwrap();
    eprintln!(
        "{title}: first entry after {first:?}, {entries} entries after {:?}",
        started.elapsed()
    );
    assert_eq!(entries, 120);
}
