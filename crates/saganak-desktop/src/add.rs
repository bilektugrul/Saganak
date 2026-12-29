//! The add form's logic: links in the text, request options, and the downloads to queue.

use std::collections::BTreeMap;

use saganak_domain::checksum::{Checksum, ChecksumType};
use saganak_domain::download::{Download, NetworkChoice, ResumeSupport, Status, StorageKind, StorageTarget};
use saganak_domain::files;
use saganak_domain::network::{NetworkRule, TransferKind};
use saganak_domain::output::OutputSpec;
use saganak_domain::patterns;
use saganak_domain::request::{PageSource, RequestOptions, StreamChoice, Subtitle};
use saganak_domain::settings::{Settings, UserAgentPreset};
use saganak_ipc::{AddMessage, Item};
use saganak_net::ProbeResult;
use saganak_service::sendable_item;
use saganak_stream::{Stream, dash, hls};

/// Every address in the text: one per line, batch patterns expanded, addresses picked out of other text.
pub fn links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let found = if patterns::is_download_url(line) && patterns::has_pattern(line) {
            patterns::expand(line)
        } else if patterns::is_download_url(line) {
            vec![line.to_owned()]
        } else {
            patterns::extract_urls(line)
        };
        for url in found {
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

/// Why only one connection can be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SingleReason {
    NoRange,
    UnknownSize,
    Encoded,
}

pub fn single_reason(p: &ProbeResult) -> Option<SingleReason> {
    if p.resume_support != ResumeSupport::Supported {
        Some(SingleReason::NoRange)
    } else if p.content_length.is_none_or(|n| n == 0) {
        Some(SingleReason::UnknownSize)
    } else if p.content_encoding.as_deref().is_some_and(|e| !e.is_empty()) {
        Some(SingleReason::Encoded)
    } else {
        None
    }
}

pub fn is_stream_link(p: &ProbeResult) -> bool {
    hls::looks_like_hls(&p.final_url, p.mime_type.as_deref())
        || dash::looks_like_dash(&p.final_url, p.mime_type.as_deref())
}

/// `name` with its extension replaced.
pub fn with_extension(name: &str, ext: &str) -> String {
    let base = match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    };
    format!("{}.{ext}", if base.trim().is_empty() { "video" } else { base })
}

/// The stream's estimated size from its bandwidth and duration, with the chosen audio tracks.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
pub fn stream_estimate(stream: &Stream, audio: Option<&[String]>) -> Option<u64> {
    let seconds = stream.video.media.duration();
    let audio_bw: u64 = stream
        .audio
        .iter()
        .filter(|t| audio.is_none_or(|names| track_name(t).is_some_and(|n| names.iter().any(|w| w == n))))
        .map(|t| t.bandwidth)
        .sum();
    let bandwidth = stream.video.bandwidth + audio_bw;
    (bandwidth > 0 && seconds > 0.0).then(|| (bandwidth as f64 / 8.0 * seconds) as u64)
}

/// A stream's subtitle as the download records it.
pub fn domain_subtitle(s: &saganak_stream::Subtitle) -> Subtitle {
    Subtitle {
        url: s.url.clone(),
        label: s.label.clone(),
        language: s.language.clone(),
        is_default: s.is_default,
    }
}

fn track_name(t: &saganak_stream::Track) -> Option<&str> {
    t.name.as_deref().or(t.language.as_deref())
}

/// What the user entered; plain data the view edits.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug)]
pub struct Form {
    pub text: String,
    pub file_name: String,
    pub name_edited: bool,
    pub connections: u16,
    pub kind: StorageKind,
    pub dir_ref: Option<String>,
    pub speed_limit_kb: u64,
    pub schedule_at: Option<i64>,
    pub start_paused: bool,
    pub network_edited: bool,
    pub rule: NetworkRule,
    /// Index into the identities; `agents.len()` for a custom one.
    pub agent: usize,
    pub custom_agent: String,
    pub referer: String,
    pub cookies: String,
    pub auth_user: String,
    pub auth_pass: String,
    pub headers: String,
    pub checksum: String,
    /// Other addresses for the same file, one per line.
    pub mirrors: String,
    /// 0 for the main queue, otherwise the named queue at this place plus one.
    pub queue: usize,
    pub own_folder: bool,
    /// Quality and the subtitles the browser sent.
    pub choice: Option<StreamChoice>,
    /// Chosen audio track names; `None` means all.
    pub audio: Option<Vec<String>>,
    pub subtitles: Vec<Subtitle>,
    pub output: OutputSpec,
    /// A ZIP's entries to fetch on their own; empty for the whole file.
    pub zip_pick: Vec<String>,
    /// For a video page read with yt-dlp: the formats picked.
    pub page: Option<saganak_domain::request::PageSource>,
}

impl Form {
    pub fn new(settings: &Settings, platform_agent: &str, text: &str) -> Self {
        let effective = settings.effective_user_agent(platform_agent);
        let agent = settings
            .user_agents
            .iter()
            .position(|a| a.value == effective)
            .unwrap_or(settings.user_agents.len());
        Self {
            text: text.to_owned(),
            file_name: String::new(),
            name_edited: false,
            connections: settings.default_connections,
            kind: settings.storage_kind,
            dir_ref: settings.storage_dir.clone(),
            speed_limit_kb: 0,
            schedule_at: None,
            start_paused: false,
            network_edited: false,
            rule: settings.rule(TransferKind::Web),
            agent,
            custom_agent: if agent == settings.user_agents.len() {
                effective.to_owned()
            } else {
                String::new()
            },
            referer: String::new(),
            cookies: String::new(),
            auth_user: String::new(),
            auth_pass: String::new(),
            headers: String::new(),
            checksum: String::new(),
            mirrors: String::new(),
            queue: settings
                .default_queue
                .as_deref()
                .and_then(|name| settings.queues.iter().position(|q| q.name == name))
                .map_or(0, |i| i + 1),
            own_folder: settings.own_folders,
            choice: None,
            audio: None,
            subtitles: Vec::new(),
            output: OutputSpec::default(),
            zip_pick: Vec::new(),
            page: None,
        }
    }

    pub fn options(&self, agents: &[UserAgentPreset]) -> RequestOptions {
        let blank = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_owned());
        let user_agent = agents
            .get(self.agent)
            .map_or_else(|| blank(&self.custom_agent), |a| Some(a.value.clone()));
        let headers: BTreeMap<String, String> = self
            .headers
            .lines()
            .filter_map(|line| {
                let (name, value) = line.split_once(':')?;
                let name = name.trim();
                (!name.is_empty()).then(|| (name.to_owned(), value.trim().to_owned()))
            })
            .collect();
        RequestOptions {
            user_agent,
            referer: blank(&self.referer),
            cookies: blank(&self.cookies),
            basic_auth: blank(&self.auth_user).map(|u| format!("{u}:{}", self.auth_pass)),
            headers,
            browser_tls: false,
        }
    }

    /// The choice to probe a stream with: the quality, all audio tracks, every offered subtitle.
    pub fn probe_choice(&self) -> StreamChoice {
        let c = self.choice.clone().unwrap_or_default();
        StreamChoice {
            video: c.video,
            video_bandwidth: c.video_bandwidth,
            audio: None,
            subtitles: c.subtitles,
        }
    }

    fn stream_choice(&self, stream: &Stream) -> Option<StreamChoice> {
        let c = self.choice.clone().unwrap_or_default();
        let audio = self.audio.as_ref().and_then(|names| {
            let kept: Vec<String> = names
                .iter()
                .filter(|n| stream.audio_options.contains(n))
                .cloned()
                .collect();
            (!kept.is_empty() && kept.len() < stream.audio_options.len()).then_some(kept)
        });
        let choice = StreamChoice {
            video: c.video,
            video_bandwidth: c.video_bandwidth,
            audio,
            subtitles: if stream.can_mux {
                self.subtitles.clone()
            } else {
                Vec::new()
            },
        };
        (!choice.is_default()).then_some(choice)
    }

    fn checksum(&self) -> Option<Checksum> {
        let expected = self.checksum.trim();
        let kind = ChecksumType::guess(expected)?;
        Some(Checksum {
            kind,
            expected: expected.to_owned(),
            actual: None,
        })
    }

    /// The same form for one video of a playlist: its page, name and picked quality.
    pub fn of_list(&self, (url, name, page): (String, String, PageSource)) -> Self {
        Self {
            text: url,
            file_name: name,
            name_edited: true,
            page: Some(page),
            ..self.clone()
        }
    }

    /// The links to send to another device, which picks the folder, the queue and unknown names itself.
    pub fn message(&self, settings: &Settings, probe: Option<&ProbeResult>, stream: Option<&Stream>) -> AddMessage {
        let downloads = self.downloads(settings, probe, stream, 0);
        let named = downloads.len() == 1 && (self.name_edited || probe.is_some() || self.page.is_some());
        let items = downloads.into_iter().map(|d| {
            let item = sendable_item(d);
            Item {
                file_name: item.file_name.filter(|_| named),
                ..item
            }
        });
        AddMessage {
            items: items.collect(),
            ..AddMessage::default()
        }
    }

    /// The downloads to queue. A single link carries what the probe found.
    pub fn downloads(
        &self,
        settings: &Settings,
        probe: Option<&ProbeResult>,
        stream: Option<&Stream>,
        now: i64,
    ) -> Vec<Download> {
        let urls = links(&self.text);
        let single = urls.len() == 1;
        let options = self.options(&settings.user_agents);
        let status = match self.schedule_at {
            Some(at) if at > now => Status::Scheduled,
            _ if self.start_paused => Status::Paused,
            _ => Status::Queued,
        };
        let network = if self.network_edited {
            NetworkChoice::Own(self.rule.clone())
        } else {
            NetworkChoice::default()
        };
        urls.iter()
            .map(|url| {
                let name =
                    files::from_url(url).map_or_else(|| "download".to_owned(), |n| files::sanitize(&n, "download"));
                let mut d = Download::new(url.clone(), name, now);
                d.connections = self.connections.clamp(1, 32);
                d.speed_limit = self.speed_limit_kb * 1024;
                d.network = network.clone();
                d.storage = StorageTarget {
                    kind: self.kind,
                    dir_ref: self.dir_ref.clone(),
                    sub_dir: None,
                    category_subfolder: settings.category_subfolders && self.kind != StorageKind::Vault,
                    own_folder: self.own_folder,
                };
                d.options = options.clone();
                d.output = self.output.clone();
                d.file_name = d.output.file_name(&d.file_name);
                d.queue = self
                    .queue
                    .checked_sub(1)
                    .and_then(|i| settings.queues.get(i))
                    .map(|q| q.name.clone());
                d.status = status;
                d.scheduled_at = (status == Status::Scheduled).then_some(self.schedule_at).flatten();
                if single {
                    d.checksum = self.checksum();
                    d.mirrors = d.parse_mirrors(&self.mirrors);
                    if self.name_edited && !self.file_name.trim().is_empty() {
                        d.file_name = d.output.file_name(&files::sanitize(&self.file_name, "download"));
                        d.user_named = true;
                    }
                    if let Some(page) = &self.page {
                        d.page = Some(page.clone());
                        if !d.user_named {
                            d.file_name = d.output.file_name(&files::sanitize(&self.file_name, "video"));
                        }
                    } else if let Some(p) = probe {
                        self.apply_probe(&mut d, p, stream);
                    }
                    d.zip_pick.clone_from(&self.zip_pick);
                }
                d
            })
            .collect()
    }

    fn apply_probe(&self, d: &mut Download, p: &ProbeResult, stream: Option<&Stream>) {
        d.final_url = Some(p.final_url.clone());
        if !d.user_named {
            let name = if self.file_name.trim().is_empty() {
                &p.file_name
            } else {
                &self.file_name
            };
            d.file_name = d.output.file_name(&files::sanitize(name, "download"));
        }
        d.etag.clone_from(&p.etag);
        d.last_modified.clone_from(&p.last_modified);
        d.probed = true;
        if let Some(s) = stream {
            d.mime_type = Some(if s.dash { dash::MIME } else { hls::MIME }.to_owned());
            d.resume_support = ResumeSupport::Supported;
            d.stream = self.stream_choice(s);
        } else {
            d.mime_type.clone_from(&p.mime_type);
            d.total_bytes = p.content_length;
            d.resume_support = p.resume_support;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn links_expand_patterns_and_pick_addresses_out_of_text() {
        let text = "https://x.com/a[1-3].jpg\n\nsee https://y.com/b.zip, thanks\nhttps://x.com/a1.jpg";
        assert_eq!(
            links(text),
            [
                "https://x.com/a1.jpg",
                "https://x.com/a2.jpg",
                "https://x.com/a3.jpg",
                "https://y.com/b.zip"
            ]
        );
    }

    #[test]
    fn a_device_gets_the_options_but_no_guessed_name() {
        let settings = Settings::default();
        let mut form = Form::new(&settings, "agent", "https://x.com/get?id=1");
        form.referer = "https://x.com/".into();
        form.cookies = "a=1".into();
        form.auth_user = "u".into();
        form.auth_pass = "p".into();
        form.headers = "X-A: 1".into();
        form.mirrors = "https://y.com/a.zip".into();
        let sent = form.message(&settings, None, None);
        let item = &sent.items[0];
        assert_eq!((sent.items.len(), item.url.as_str()), (1, "https://x.com/get?id=1"));
        assert_eq!(item.file_name, None);
        assert_eq!(item.referer.as_deref(), Some("https://x.com/"));
        assert_eq!(item.cookies.as_deref(), Some("a=1"));
        assert_eq!(item.basic_auth.as_deref(), Some("u:p"));
        assert_eq!(item.headers["X-A"], "1");
        assert_eq!(item.mirrors, ["https://y.com/a.zip"]);
        form.name_edited = true;
        form.file_name = "mine.zip".into();
        let sent = form.message(&settings, None, None);
        assert_eq!(sent.items[0].file_name.as_deref(), Some("mine.zip"));
        form.text = "https://x.com/1.zip https://x.com/2.zip".into();
        let sent = form.message(&settings, None, None);
        assert_eq!(sent.items.len(), 2);
        assert!(sent.items.iter().all(|i| i.file_name.is_none()));
    }

    #[test]
    fn a_touched_network_rule_becomes_the_downloads_own() {
        use saganak_domain::network::NetColumn;
        let mut settings = Settings::default();
        settings.set_cell(TransferKind::Web, NetColumn::Cellular, false);
        let mut form = Form::new(&settings, "agent", "https://x.com/a.zip");
        let network = |form: &Form| form.downloads(&settings, None, None, 0).remove(0).network;
        assert_eq!(network(&form), NetworkChoice::default());
        form.rule.set(NetColumn::Public, false);
        form.network_edited = true;
        let NetworkChoice::Own(rule) = network(&form) else {
            panic!("it follows the settings");
        };
        assert!(!rule.allows(NetColumn::Public) && rule.allows(NetColumn::Metered));
        assert!(
            !rule.allows(NetColumn::Cellular),
            "what has no box stays as in the settings"
        );
    }

    #[test]
    fn the_default_queue_is_picked_and_its_downloads_go_there() {
        use saganak_domain::queues::Queue;
        let mut settings = Settings {
            queues: vec![Queue::new("Day"), Queue::new("Night")],
            default_queue: Some("Night".into()),
            ..Settings::default()
        };
        let form = Form::new(&settings, "Platform/1", "https://x.com/a.zip");
        assert_eq!(form.queue, 2);
        let d = form.downloads(&settings, None, None, 0);
        assert_eq!(d[0].queue.as_deref(), Some("Night"));
        settings.default_queue = Some("Gone".into());
        assert_eq!(Form::new(&settings, "Platform/1", "").queue, 0);
    }

    #[test]
    fn options_read_the_fields() {
        let settings = Settings::default();
        let mut form = Form::new(&settings, "Platform/1", "");
        form.agent = settings.user_agents.len();
        form.custom_agent = " My/1 ".into();
        form.auth_user = "ali".into();
        form.auth_pass = "pw".into();
        form.headers = "X-Token: abc\nbad line\n: no name".into();
        let o = form.options(&settings.user_agents);
        assert_eq!(o.user_agent.as_deref(), Some("My/1"));
        assert_eq!(o.basic_auth.as_deref(), Some("ali:pw"));
        assert_eq!(o.headers.len(), 1);
        assert_eq!(o.headers["X-Token"], "abc");
        assert_eq!(o.referer, None);
    }

    #[test]
    fn one_link_carries_the_probe_and_several_do_not() {
        let settings = Settings::default();
        let probe = ProbeResult {
            request_url: "https://x.com/f".into(),
            final_url: "https://cdn.x.com/f.bin".into(),
            http_code: 200,
            content_length: Some(42),
            resume_support: ResumeSupport::Supported,
            file_name: "file.bin".into(),
            mime_type: Some("application/octet-stream".into()),
            etag: Some("\"v1\"".into()),
            last_modified: None,
            content_encoding: None,
            decoded: false,
            user_agent: None,
            bounded_ranges: false,
            dropped_referer: false,
            browser_tls: false,
            added_referer: None,
        };
        let mut form = Form::new(&settings, "P", "https://x.com/f");
        form.checksum = "a".repeat(64);
        form.start_paused = true;
        let one = form.downloads(&settings, Some(&probe), None, 1000);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].file_name, "file.bin");
        assert_eq!(one[0].total_bytes, Some(42));
        assert_eq!(one[0].status, Status::Paused);
        assert_eq!(one[0].checksum.as_ref().unwrap().kind, ChecksumType::Sha256);
        assert!(single_reason(&probe).is_none());

        form.text = "https://x.com/a.zip\nhttps://x.com/b.zip".into();
        form.schedule_at = Some(5000);
        let many = form.downloads(&settings, Some(&probe), None, 1000);
        assert_eq!(many.len(), 2);
        assert_eq!(many[1].file_name, "b.zip");
        assert!(!many[1].probed && many[1].checksum.is_none());
        assert_eq!(many[1].status, Status::Scheduled);
        assert_eq!(many[1].scheduled_at, Some(5000));
    }

    #[test]
    fn stream_names_get_the_container_extension() {
        assert_eq!(with_extension("master.m3u8", "mp4"), "master.mp4");
        assert_eq!(with_extension("", "ts"), "video.ts");
        assert_eq!(with_extension("clip", "mp4"), "clip.mp4");
    }
}
