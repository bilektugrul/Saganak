#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::format_push_string,
    clippy::items_after_statements
)]

use std::sync::Arc;
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_engine::MemorySink;
use saganak_net::{ClientConfig, HttpClient};
use saganak_stream::dash::{self, fill_template, is_manifest, looks_like_dash, parse_duration};
use saganak_stream::{
    Init, StreamChoice, StreamDownloader, StreamHooks, StreamOptions, StreamProgress, load_dash, load_stream,
};
use saganak_testkit::FileServer;

fn client() -> HttpClient {
    HttpClient::new(&ClientConfig {
        read_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    })
    .unwrap()
}

fn bytes(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed))
        .collect()
}

fn mpd(body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- sample -->\n\
         <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" mediaPresentationDuration=\"PT9.5S\">\n{body}\n</MPD>"
    )
}

#[test]
fn detects_manifests() {
    assert!(is_manifest(&mpd("<Period/>")));
    assert!(is_manifest("<dash:MPD xmlns:dash=\"urn:mpeg:dash:schema:mpd:2011\"/>"));
    assert!(!is_manifest("#EXTM3U\n"));
    assert!(looks_like_dash("https://a.example/v/manifest.mpd?token=1", None));
    assert!(looks_like_dash(
        "https://a.example/v/manifest",
        Some("application/dash+xml; charset=utf-8")
    ));
    assert_eq!(parse_duration(Some("PT1H2M3.5S")), Some(3723.5));
    assert_eq!(
        fill_template(
            "$RepresentationID$-$Bandwidth$-$Number%05d$-$Time$.m4s",
            Some("v-1"),
            128_000,
            Some(42),
            Some(9000)
        ),
        "v-1-128000-00042-9000.m4s"
    );
    assert_eq!(fill_template("a$$b", None, 0, None, None), "a$b");
}

#[test]
fn parses_a_number_template_with_base_urls() {
    let m = dash::parse(
        &mpd(
            r#"<BaseURL>https://cdn.example/root/</BaseURL>
            <Period>
              <BaseURL>p1/</BaseURL>
              <AdaptationSet mimeType="video/mp4">
                <BaseURL>video/</BaseURL>
                <SegmentTemplate timescale="1000" duration="4000" startNumber="5" initialization="$RepresentationID$/init.mp4" media="$RepresentationID$/$Number%03d$.m4s"/>
                <Representation id="low" bandwidth="500000" width="640" height="360"/>
                <Representation id="hd" bandwidth="3000000" width="1920" height="1080"><BaseURL>/abs/</BaseURL></Representation>
              </AdaptationSet>
            </Period>"#,
        ),
        "https://origin.example/x/manifest.mpd",
    )
    .unwrap();
    let reps = &m.periods[0].adaptations[0].representations;
    let low = &reps[0];
    assert_eq!(
        low.init.as_ref().unwrap().url,
        "https://cdn.example/root/p1/video/low/init.mp4"
    );
    assert_eq!(low.segments.len(), 3);
    assert_eq!(low.segments[0].url, "https://cdn.example/root/p1/video/low/005.m4s");
    assert_eq!(low.segments[2].url, "https://cdn.example/root/p1/video/low/007.m4s");
    assert!((low.segments[0].duration - 4.0).abs() < 0.001);
    assert_eq!(reps[1].segments[1].url, "https://cdn.example/abs/hd/006.m4s");
    assert_eq!(reps[1].height, 1080);
}

#[test]
fn parses_a_timeline_with_repeats() {
    let m = dash::parse(
        &mpd(
            r#"<Period duration="PT15S">
              <AdaptationSet contentType="audio" lang="tr">
                <SegmentTemplate timescale="10" presentationTimeOffset="100" media="a/$Time$.m4s" initialization="a/init.mp4">
                  <SegmentTimeline><S t="100" d="20" r="1"/><S d="30"/><S t="200" d="25" r="-1"/></SegmentTimeline>
                </SegmentTemplate>
                <Representation id="a" bandwidth="128000" codecs="mp4a.40.2"/>
              </AdaptationSet>
            </Period>"#,
        ),
        "https://cdn.example/m.mpd",
    )
    .unwrap();
    let set = &m.periods[0].adaptations[0];
    assert_eq!(set.kind.as_deref(), Some("audio"));
    assert_eq!(set.language.as_deref(), Some("tr"));
    let names: Vec<&str> = set.representations[0]
        .segments
        .iter()
        .map(|s| s.url.rsplit('/').next().unwrap())
        .collect();
    assert_eq!(names, ["100.m4s", "120.m4s", "140.m4s", "200.m4s", "225.m4s"]);
}

#[test]
fn parses_a_segment_list_and_segment_base() {
    let m = dash::parse(
        &mpd(
            r#"<Period>
              <AdaptationSet mimeType="video/mp4">
                <Representation id="v" bandwidth="1000">
                  <BaseURL>v.mp4</BaseURL>
                  <SegmentList timescale="1" duration="2">
                    <Initialization range="0-99"/>
                    <SegmentURL mediaRange="100-199"/>
                    <SegmentURL media="other.m4s"/>
                  </SegmentList>
                </Representation>
              </AdaptationSet>
              <AdaptationSet mimeType="audio/mp4">
                <Representation id="a" bandwidth="1000"><BaseURL>sound/a.m4a</BaseURL><SegmentBase indexRange="700-800"/></Representation>
              </AdaptationSet>
            </Period>"#,
        ),
        "https://cdn.example/dir/m.mpd",
    )
    .unwrap();
    let v = &m.periods[0].adaptations[0].representations[0];
    assert_eq!(
        v.init,
        Some(Init {
            url: "https://cdn.example/dir/v.mp4".into(),
            range: Some((0, 99))
        })
    );
    assert_eq!(v.segments[0].range, Some((100, 199)));
    assert_eq!(v.segments[0].url, "https://cdn.example/dir/v.mp4");
    assert_eq!(v.segments[1].url, "https://cdn.example/dir/other.m4s");
    assert_eq!(v.segments[1].range, None);
    let a = &m.periods[0].adaptations[1].representations[0];
    assert_eq!(a.file.as_deref(), Some("https://cdn.example/dir/sound/a.m4a"));
    assert!((a.duration - 9.5).abs() < 0.001);
}

#[tokio::test]
async fn rejects_live_and_protected_streams() {
    let (c, opts, choice) = (client(), RequestOptions::default(), StreamChoice::default());
    let live = mpd("<Period/>").replace("type=\"static\"", "type=\"dynamic\"");
    let error = load_dash(&c, &live, "http://127.0.0.1:1/l.mpd", &opts, true, &choice)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Live"), "{error}");
    let drm = mpd(r#"<Period><AdaptationSet mimeType="video/mp4">
          <ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/>
          <SegmentTemplate duration="2" media="$Number$.m4s"/>
          <Representation id="v" bandwidth="1"/>
        </AdaptationSet></Period>"#);
    let error = load_dash(&c, &drm, "http://127.0.0.1:1/d.mpd", &opts, true, &choice)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("DRM"), "{error}");
}

async fn download(
    media: saganak_stream::Media,
    connections: u16,
    sink: &Arc<MemorySink>,
    resume: Option<StreamProgress>,
) {
    let dir = saganak_tempdir::tempdir().unwrap();
    let options = StreamOptions {
        resume,
        ..StreamOptions::new(connections, dir.path().join("s"))
    };
    StreamDownloader::new(
        client(),
        media,
        RequestOptions::default(),
        sink.clone(),
        options,
        StreamHooks::default(),
    )
    .run()
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_template_tracks_and_a_chunked_single_file() {
    let server = FileServer::start().await;
    let base = server.base();
    let video_init = bytes(1, 300);
    let video_segs: Vec<Vec<u8>> = (0..5).map(|i| bytes(10 + i as u8, 1000 + i)).collect();
    server.put("/v/hd/init.mp4", video_init.clone());
    for (i, s) in video_segs.iter().enumerate() {
        server.put(&format!("/v/hd/{}.m4s", i + 1), s.clone());
    }
    server.put("/v/sd/init.mp4", vec![0; 10]);
    let whole = bytes(3, (5 << 20) + 123);
    server.put("/a/en.mp4", whole.clone());
    server.put(
        "/stream.mpd",
        mpd(r#"<Period>
          <AdaptationSet contentType="video">
            <SegmentTemplate timescale="1" duration="2" initialization="v/$RepresentationID$/init.mp4" media="v/$RepresentationID$/$Number$.m4s"/>
            <Representation id="sd" bandwidth="100" height="360"/>
            <Representation id="hd" bandwidth="900" height="720"/>
          </AdaptationSet>
          <AdaptationSet contentType="audio" lang="en"><Label>English</Label>
            <Representation id="en" bandwidth="128000"><BaseURL>a/en.mp4</BaseURL><SegmentBase/></Representation>
          </AdaptationSet>
          <AdaptationSet contentType="audio" lang="tr"><Role schemeIdUri="urn:mpeg:dash:role:2011" value="main"/>
            <SegmentTemplate timescale="1" duration="5" initialization="a/tr-init.mp4" media="a/tr-$Number$.m4s"/>
            <Representation id="tr" bandwidth="96000"/>
          </AdaptationSet>
        </Period>"#),
    );
    let tr_init = bytes(7, 50);
    let tr_segs: Vec<Vec<u8>> = (0..2).map(|i| bytes(20 + i, 400)).collect();
    server.put("/a/tr-init.mp4", tr_init.clone());
    for (i, s) in tr_segs.iter().enumerate() {
        server.put(&format!("/a/tr-{}.m4s", i + 1), s.clone());
    }
    let (c, url, opts) = (client(), format!("{base}/stream.mpd"), RequestOptions::default());
    let stream = load_stream(&c, &url, &opts, true, &StreamChoice::default())
        .await
        .unwrap()
        .unwrap();
    assert!(stream.dash && stream.needs_mux());
    assert_eq!(stream.extension(), "mp4");
    let languages: Vec<&str> = stream.audio.iter().map(|t| t.language.as_deref().unwrap()).collect();
    assert_eq!(languages, ["tr", "en"]);
    assert_eq!(stream.audio[1].name.as_deref(), Some("English"));
    assert_eq!(stream.audio[1].media.segments.len(), 3);
    let expected = [
        [video_init, video_segs.concat()].concat(),
        [tr_init, tr_segs.concat()].concat(),
        whole,
    ];
    for (track, want) in stream.tracks().zip(&expected) {
        let sink = Arc::new(MemorySink::default());
        download(track.media.clone(), 3, &sink, None).await;
        assert_eq!(&sink.bytes(), want);
    }
    let error = load_stream(&c, &url, &opts, false, &StreamChoice::default())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("ffmpeg"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn resumes_a_dash_track() {
    let server = FileServer::start().await;
    let init = bytes(2, 100);
    let segs: Vec<Vec<u8>> = (0..4).map(|i| bytes(30 + i, 500)).collect();
    server.put("/r/init.mp4", init.clone());
    for (i, s) in segs.iter().enumerate() {
        server.put(&format!("/r/{}.m4s", i + 1), s.clone());
    }
    server.put(
        "/r.mpd",
        mpd(r#"<Period><AdaptationSet mimeType="audio/mp4"><SegmentTemplate duration="2" initialization="r/init.mp4" media="r/$Number$.m4s"/><Representation id="a" bandwidth="1"/></AdaptationSet></Period>"#)
            .replace("PT9.5S", "PT8S"),
    );
    let stream = load_stream(
        &client(),
        &format!("{}/r.mpd", server.base()),
        &RequestOptions::default(),
        false,
        &StreamChoice::default(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!stream.needs_mux());
    let done = [init.clone(), segs[0].clone()].concat();
    let sink = Arc::new(MemorySink::with_bytes([done.clone(), vec![0; 77]].concat()));
    let resume = StreamProgress {
        segments: 1,
        bytes: done.len() as u64,
        ..StreamProgress::default()
    };
    download(stream.video.media, 2, &sink, Some(resume)).await;
    assert_eq!(sink.bytes(), [init, segs.concat()].concat());
}

#[tokio::test]
async fn joins_periods_sharing_the_init_segment() {
    let period = |start: u32| {
        format!(
            r#"<Period duration="PT4S"><AdaptationSet mimeType="video/mp4"><SegmentTemplate duration="2" startNumber="{start}" initialization="init.mp4" media="$Number$.m4s"/><Representation id="v" bandwidth="1"/></AdaptationSet></Period>"#
        )
    };
    let base = "http://127.0.0.1:1";
    let text = mpd(&format!("{}{}", period(1), period(3))).replace("PT9.5S", "PT8S");
    let stream = load_dash(
        &client(),
        &text,
        &format!("{base}/p.mpd"),
        &RequestOptions::default(),
        true,
        &StreamChoice::default(),
    )
    .await
    .unwrap();
    let urls: Vec<String> = stream.video.media.segments.iter().map(|s| s.url.clone()).collect();
    assert_eq!(urls, (1..=4).map(|i| format!("{base}/{i}.m4s")).collect::<Vec<_>>());
}
