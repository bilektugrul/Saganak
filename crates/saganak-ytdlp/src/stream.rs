//! Turning the formats picked from a page into a stream the segment downloader fetches: a plain file becomes
//! byte ranges of one file, an HLS format its playlist, a DASH format the segments yt-dlp listed.

use saganak_domain::request::RequestOptions;
use saganak_net::{DownloadError, HttpClient};
use saganak_stream::{Init, Media, Segment, Stream, Subtitle, Track, load_media};

use crate::model::{Format, Protocol};

/// The size of one byte range of a plain file.
pub const PART_SIZE: u64 = 10 * 1024 * 1024;

fn unusable(format: &Format, why: &str) -> DownloadError {
    DownloadError::Http {
        code: 0,
        message: format!("format {} can't be downloaded: {why}", format.id),
    }
}

/// The video's chapters in milliseconds, without empty or backwards ones.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn chapters(info: &crate::VideoInfo) -> Vec<saganak_domain::output::Chapter> {
    info.chapters
        .iter()
        .filter(|c| c.end > c.start && c.start >= 0.0)
        .map(|c| saganak_domain::output::Chapter {
            start_ms: (c.start * 1000.0).round() as u64,
            end_ms: (c.end * 1000.0).round() as u64,
            title: c.title.clone(),
        })
        .collect()
}

/// A plain file split into byte ranges, each given its share of `duration` so a part can be cut out.
pub fn ranged_media(url: &str, ext: &str, size: Option<u64>, duration: Option<f64>) -> Media {
    let segments = match size.filter(|&s| s > 0) {
        Some(size) => {
            let count = size.div_ceil(PART_SIZE);
            (0..count)
                .map(|i| {
                    let start = i * PART_SIZE;
                    let end = (start + PART_SIZE).min(size) - 1;
                    #[allow(clippy::cast_precision_loss)]
                    let share = duration.map_or(0.0, |d| d * (end + 1 - start) as f64 / size as f64);
                    Segment {
                        url: url.to_owned(),
                        duration: share,
                        sequence: i,
                        key: None,
                        range: Some((start, end)),
                    }
                })
                .collect()
        }
        None => vec![Segment {
            url: url.to_owned(),
            duration: duration.unwrap_or(0.0),
            sequence: 0,
            key: None,
            range: None,
        }],
    };
    Media {
        segments,
        end_list: true,
        init: None,
        extension: ext.to_owned(),
        mirrors: Vec::new(),
    }
}

fn dash_media(format: &Format) -> Media {
    let mut fragments = format.fragments.iter().peekable();
    let init = fragments.next_if(|f| f.duration.is_none()).map(|f| Init {
        url: f.url.clone(),
        range: None,
    });
    let segments = fragments
        .enumerate()
        .map(|(i, f)| Segment {
            url: f.url.clone(),
            duration: f.duration.unwrap_or(0.0),
            sequence: i as u64,
            key: None,
            range: None,
        })
        .collect();
    Media {
        segments,
        end_list: true,
        init,
        extension: format.ext.clone(),
        mirrors: Vec::new(),
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn kbps_to_bps(kbps: f64) -> u64 {
    (kbps.max(0.0) * 1000.0) as u64
}

/// The track that downloads `format`.
pub async fn track(
    client: &HttpClient,
    format: &Format,
    duration: Option<f64>,
    options: &RequestOptions,
) -> Result<Track, DownloadError> {
    let url = format.url.as_deref().ok_or_else(|| unusable(format, "no address"))?;
    let media = match format.protocol {
        Protocol::Https => ranged_media(
            url,
            &format.ext,
            format.size.filter(|_| !format.size_estimated),
            duration,
        ),
        Protocol::Dash if !format.fragments.is_empty() => dash_media(format),
        Protocol::Hls => match load_media(client, url, options).await? {
            Some((_, media)) => media,
            None => return Err(unusable(format, "not an HLS playlist")),
        },
        Protocol::Dash | Protocol::Other => return Err(unusable(format, "a protocol only yt-dlp can fetch")),
    };
    Ok(Track {
        name: format.note.clone(),
        language: format.language.clone(),
        bandwidth: format.bitrate.map_or(0, kbps_to_bps),
        resolution: format.width.zip(format.height).map(|(w, h)| format!("{w}x{h}")),
        ..Track::new(url, media)
    })
}

/// The stream of `video` (which may hold its own sound) and the separate `audio` formats, with `subtitles` to
/// embed. `can_mux` says ffmpeg is there to put separate tracks together.
pub async fn build(
    client: &HttpClient,
    video: &Format,
    audio: &[&Format],
    subtitles: Vec<Subtitle>,
    duration: Option<f64>,
    options: &RequestOptions,
    can_mux: bool,
) -> Result<Stream, DownloadError> {
    let video_track = track(client, video, duration, options).await?;
    let mut audio_tracks = Vec::new();
    if can_mux {
        for format in audio {
            audio_tracks.push(track(client, format, duration, options).await?);
        }
    }
    let audio_options = audio_tracks.iter().filter_map(|t| t.name.clone()).collect();
    Ok(Stream {
        video: video_track,
        audio: audio_tracks,
        dash: false,
        subtitles: if can_mux { subtitles } else { Vec::new() },
        audio_options,
        subtitle_options: Vec::new(),
        video_options: Vec::new(),
        can_mux,
        offsets: Vec::new(),
        chapters: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_plain_file_into_ranges() {
        let size = 25 * 1024 * 1024 + 7;
        let media = ranged_media("https://v/f", "webm", Some(size), Some(100.0));
        let ranges: Vec<_> = media.segments.iter().map(|s| s.range.unwrap()).collect();
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0], (0, PART_SIZE - 1));
        assert_eq!(ranges[2], (2 * PART_SIZE, size - 1));
        let total: f64 = media.segments.iter().map(|s| s.duration).sum();
        assert!((total - 100.0).abs() < 1e-6);
        assert_eq!(media.extension, "webm");
        let one = ranged_media("https://v/f", "mp4", None, Some(9.0));
        assert_eq!(one.segments.len(), 1);
        assert_eq!(one.segments[0].range, None);
    }

    #[test]
    fn turns_listed_dash_fragments_into_segments() {
        let page = crate::parse(r#"{"id":"x","formats":[{"format_id":"d","ext":"mp4","protocol":"http_dash_segments","vcodec":"avc1","acodec":"none","height":720,"url":"https://cdn/v/m.mpd",
            "fragment_base_url":"https://cdn/v/","fragments":[{"path":"init.mp4"},{"path":"s1.m4s","duration":4.0},{"path":"s2.m4s","duration":3.5}]}]}"#).unwrap();
        let crate::Page::Video(v) = page else { panic!() };
        let media = dash_media(&v.formats[0]);
        assert_eq!(media.init.as_ref().unwrap().url, "https://cdn/v/init.mp4");
        assert_eq!(media.segments.len(), 2);
        assert!((media.duration() - 7.5).abs() < 1e-9);
    }
}
