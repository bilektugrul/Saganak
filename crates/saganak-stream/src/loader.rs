use saganak_domain::request::RequestOptions;
use saganak_net::headers::{self, content_range};
use saganak_net::{DownloadError, HttpClient, RangeRequest};

use crate::dash::{self, Adaptation, Representation};
use crate::hls::{self, Master, Playlist};
use crate::model::{Media, Segment, Stream, StreamChoice, Subtitle, Track, VideoOption, chosen};

const HEAD_BYTES: usize = 2048;
const TEXT_LIMIT: usize = 8 << 20;
/// Size of the ranges a single-file DASH representation is split into.
const DASH_CHUNK: u64 = 2 << 20;

fn unknown(message: impl Into<String>) -> DownloadError {
    DownloadError::Unknown(message.into())
}

/// Reads the text at the address; `None` when its start fails `accept` (it isn't a playlist).
pub async fn fetch_text(
    client: &HttpClient,
    url: &str,
    options: &RequestOptions,
    accept: impl Fn(&str) -> bool,
) -> Result<Option<String>, DownloadError> {
    let mut response = client.send(client.get_compressed(url, options)).await?;
    if !response.status().is_success() {
        return Err(headers::error_from_response(response).await);
    }
    response.decode_body();
    let mut body = Vec::new();
    let mut checked = false;
    while let Some(chunk) = response.chunk().await? {
        body.extend_from_slice(&chunk);
        if !checked && body.len() >= HEAD_BYTES {
            if !accept(&String::from_utf8_lossy(&body[..HEAD_BYTES])) {
                return Ok(None);
            }
            checked = true;
        }
        if body.len() >= TEXT_LIMIT {
            body.truncate(TEXT_LIMIT);
            break;
        }
    }
    let text = String::from_utf8_lossy(&body).into_owned();
    if body.len() < 7 || (!checked && !accept(&text)) {
        return Ok(None);
    }
    Ok(Some(text))
}

async fn fetch_media(client: &HttpClient, url: &str, options: &RequestOptions) -> Result<Media, DownloadError> {
    match fetch_text(client, url, options, hls::is_playlist).await? {
        Some(text) => match hls::parse(&text, url) {
            Playlist::Media(media) => Ok(media),
            Playlist::Master(_) => Err(unknown(format!("Could not read the quality playlist: {url}"))),
        },
        None => Err(unknown(format!("Could not read the quality playlist: {url}"))),
    }
}

fn track(url: &str, media: Media, name: Option<String>, language: Option<String>) -> Track {
    Track {
        name,
        language,
        ..Track::new(url, media)
    }
}

/// Turns the stream at the address into tracks; `None` when it's neither HLS nor DASH. With `can_mux` (ffmpeg),
/// a quality with separate audio gets its chosen audio tracks and subtitles are embedded; without it only
/// qualities holding their own audio are usable.
pub async fn load_stream(
    client: &HttpClient,
    url: &str,
    options: &RequestOptions,
    can_mux: bool,
    choice: &StreamChoice,
) -> Result<Option<Stream>, DownloadError> {
    let Some(text) = fetch_text(client, url, options, |t| hls::is_playlist(t) || dash::is_manifest(t)).await? else {
        return Ok(None);
    };
    if !hls::is_playlist(&text) {
        return load_dash(client, &text, url, options, can_mux, choice).await.map(Some);
    }
    let subtitles = if can_mux { choice.subtitles.clone() } else { Vec::new() };
    let master = match hls::parse(&text, url) {
        Playlist::Media(media) => {
            return Ok(Some(Stream {
                video: Track::new(url, media),
                audio: Vec::new(),
                dash: false,
                subtitles,
                audio_options: Vec::new(),
                subtitle_options: Vec::new(),
                video_options: Vec::new(),
                can_mux,
                offsets: Vec::new(),
                chapters: Vec::new(),
            }));
        }
        Playlist::Master(master) => master,
    };
    let picked = chosen_variant(&master, choice)
        .or_else(|| master.variants.iter().max_by_key(|v| v.bandwidth))
        .ok_or_else(|| unknown("The playlist has no qualities"))?
        .clone();
    let mut offered: Vec<Subtitle> = Vec::new();
    for r in master.renditions.iter().filter(|r| r.kind == "SUBTITLES") {
        if let Some(u) = &r.url
            && !offered.iter().any(|o| &o.url == u)
        {
            offered.push(Subtitle {
                url: u.clone(),
                label: r.name.clone(),
                language: r.language.clone(),
                is_default: r.is_default,
            });
        }
    }
    let (variant, audio, audio_options) = if can_mux && hls::has_separate_audio(&picked, &master) {
        let all = hls::audio_tracks(&picked, &master);
        let options_list = all
            .iter()
            .filter_map(|r| r.name.clone().or_else(|| r.language.clone()))
            .collect();
        let mut audio = Vec::new();
        for r in chosen(&all, choice.audio.as_deref(), |r| r.name.as_deref()) {
            let Some(audio_url) = &r.url else { continue };
            let media = fetch_media(client, audio_url, options).await?;
            audio.push(track(audio_url, media, r.name.clone(), r.language.clone()));
        }
        (picked, audio, options_list)
    } else {
        let v = if hls::needs_separate_audio(&picked, &master) {
            hls::best_variant(&master)
                .ok_or_else(|| unknown("ffmpeg is needed for streams with separate audio and video"))?
                .clone()
        } else {
            picked
        };
        (v, Vec::new(), Vec::new())
    };
    let mut video_options: Vec<VideoOption> = master
        .variants
        .iter()
        .map(|v| VideoOption {
            url: v.url.clone(),
            bandwidth: v.bandwidth,
            resolution: v.resolution.clone(),
        })
        .collect();
    video_options.sort_by_key(|v| std::cmp::Reverse(v.bandwidth));
    video_options.dedup_by(|a, b| a.url == b.url);
    let media = fetch_media(client, &variant.url, options).await?;
    let video = Track {
        bandwidth: variant.bandwidth,
        resolution: variant.resolution.clone(),
        ..Track::new(&variant.url, media)
    };
    Ok(Some(Stream {
        video,
        audio,
        dash: false,
        subtitles,
        audio_options,
        subtitle_options: offered,
        video_options,
        can_mux,
        offsets: Vec::new(),
        chapters: Vec::new(),
    }))
}

fn chosen_variant<'a>(master: &'a Master, choice: &StreamChoice) -> Option<&'a hls::Variant> {
    choice
        .video
        .as_ref()
        .and_then(|u| master.variants.iter().find(|v| &v.url == u))
        .or_else(|| {
            (choice.video_bandwidth > 0)
                .then(|| master.variants.iter().find(|v| v.bandwidth == choice.video_bandwidth))
                .flatten()
        })
}

/// The media playlist to download at the address: the playlist itself, or the best quality of a master.
pub async fn load_media(
    client: &HttpClient,
    url: &str,
    options: &RequestOptions,
) -> Result<Option<(String, Media)>, DownloadError> {
    let Some(text) = fetch_text(client, url, options, hls::is_playlist).await? else {
        return Ok(None);
    };
    match hls::parse(&text, url) {
        Playlist::Media(media) => Ok(Some((url.to_owned(), media))),
        Playlist::Master(master) => {
            let v = hls::best_variant(&master).ok_or_else(|| {
                unknown(if master.variants.is_empty() {
                    "The playlist has no qualities"
                } else {
                    "Streams with separate audio and video need ffmpeg"
                })
            })?;
            let media = fetch_media(client, &v.url, options).await?;
            Ok(Some((v.url.clone(), media)))
        }
    }
}

/// The file's size, or `None` when the server doesn't serve ranges (it's then fetched in one piece).
async fn size_of(client: &HttpClient, url: &str, options: &RequestOptions) -> Result<Option<u64>, DownloadError> {
    let response = client
        .send(client.get(url, options, Some(&RangeRequest::closed(0, 0))))
        .await?;
    if !response.status().is_success() {
        return Err(headers::error_from_response(response).await);
    }
    if response.status().as_u16() != 206 {
        return Ok(None);
    }
    Ok(content_range(response.headers()).and_then(|r| r.total))
}

async fn dash_media(
    client: &HttpClient,
    rep: &Representation,
    options: &RequestOptions,
) -> Result<Media, DownloadError> {
    let extension = if rep.mime_type.as_deref().unwrap_or_default().contains("webm") {
        "webm"
    } else {
        "mp4"
    }
    .to_owned();
    let Some(file) = &rep.file else {
        return Ok(Media {
            segments: rep.segments.clone(),
            end_list: true,
            init: rep.init.clone(),
            extension,
            mirrors: Vec::new(),
        });
    };
    let segments = match size_of(client, file, options).await? {
        Some(size) if size > 0 => (0..size.div_ceil(DASH_CHUNK))
            .map(|i| {
                let from = i * DASH_CHUNK;
                let to = size.min(from + DASH_CHUNK) - 1;
                #[allow(clippy::cast_precision_loss)]
                let duration = rep.duration * (to - from + 1) as f64 / size as f64;
                Segment {
                    url: file.clone(),
                    duration,
                    sequence: i,
                    key: None,
                    range: Some((from, to)),
                }
            })
            .collect(),
        _ => vec![Segment {
            url: file.clone(),
            duration: rep.duration,
            sequence: 0,
            key: None,
            range: None,
        }],
    };
    Ok(Media {
        segments,
        end_list: true,
        init: rep.init.clone(),
        extension,
        mirrors: Vec::new(),
    })
}

fn label_of(set: &Adaptation) -> Option<&str> {
    set.label.as_deref().or(set.language.as_deref())
}

/// The best video and the chosen audio sets of a DASH manifest. Video and audio always come apart in DASH, so both
/// need ffmpeg. Periods after the first are appended while they share the init segment (ads in between stop it).
pub async fn load_dash(
    client: &HttpClient,
    text: &str,
    url: &str,
    options: &RequestOptions,
    can_mux: bool,
    choice: &StreamChoice,
) -> Result<Stream, DownloadError> {
    let manifest = dash::parse(text, url).map_err(DownloadError::Unknown)?;
    if manifest.dynamic {
        return Err(unknown("Live streams can't be downloaded yet"));
    }
    let no_tracks = || unknown("The DASH manifest has no video or audio");
    let periods: Vec<_> = manifest
        .periods
        .iter()
        .map(dash::pick)
        .filter(|(v, a)| v.is_some() || !a.is_empty())
        .map(|(v, a)| (v, chosen(&a, choice.audio.as_deref(), |(_, set)| label_of(set))))
        .collect();
    let (video, audio) = periods.first().ok_or_else(no_tracks)?;
    let audio_options: Vec<String> = manifest.periods.first().map_or_default(|p| {
        dash::pick(p)
            .1
            .iter()
            .filter_map(|(_, set)| label_of(set).map(str::to_owned))
            .collect()
    });
    let picks: Vec<(&Representation, &Adaptation)> = match (video, audio.is_empty()) {
        (None, true) => return Err(no_tracks()),
        (None, false) => vec![audio[0]],
        (Some(v), true) => vec![*v],
        (Some(v), false) if can_mux => std::iter::once(*v).chain(audio.iter().copied()).collect(),
        (Some(_), false) => return Err(unknown("ffmpeg is needed for streams with separate audio and video")),
    };
    if picks.iter().any(|(r, _)| r.protected) {
        return Err(unknown("DRM-protected streams can't be downloaded"));
    }
    let mut medias = Vec::new();
    for (rep, _) in &picks {
        medias.push(dash_media(client, rep, options).await?);
    }
    for (v, a) in periods.iter().skip(1) {
        let tracks: Vec<&Representation> = if video.is_none() {
            a.iter().take(1).map(|(r, _)| *r).collect()
        } else {
            v.iter()
                .map(|(r, _)| *r)
                .chain(if picks.len() > 1 {
                    a.iter().map(|(r, _)| *r).collect()
                } else {
                    Vec::new()
                })
                .collect()
        };
        let matches = tracks.len() == picks.len()
            && tracks
                .iter()
                .zip(&medias)
                .all(|(t, m)| !t.protected && t.file.is_none() && t.init.is_some() && t.init == m.init);
        if !matches {
            break;
        }
        for (t, m) in tracks.iter().zip(medias.iter_mut()) {
            m.segments.extend(t.segments.iter().cloned());
        }
    }
    let mut all: Vec<Track> = picks
        .iter()
        .zip(medias)
        .map(|((rep, set), media)| Track {
            url: url.to_owned(),
            media,
            name: set.label.clone(),
            language: set.language.clone(),
            bandwidth: rep.bandwidth,
            resolution: (rep.width > 0 && rep.height > 0).then(|| format!("{}x{}", rep.width, rep.height)),
        })
        .collect();
    let first = all.remove(0);
    let with_video = video.is_some();
    Ok(Stream {
        video: first,
        audio: all,
        dash: true,
        subtitles: if can_mux && with_video {
            choice.subtitles.clone()
        } else {
            Vec::new()
        },
        audio_options,
        subtitle_options: Vec::new(),
        video_options: Vec::new(),
        can_mux: can_mux && with_video,
        offsets: Vec::new(),
        chapters: Vec::new(),
    })
}
