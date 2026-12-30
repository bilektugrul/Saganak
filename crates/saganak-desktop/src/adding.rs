//! Runs the add window: checks the link as it is typed, keeps the choices, queues the downloads.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

use saganak_domain::agents;
use saganak_domain::checksum::ChecksumType;
use saganak_domain::download::{DownloadId, StorageKind};
use saganak_domain::format;
use saganak_domain::network::{NetColumn, NetworkRule};
use saganak_domain::output::Container;
use saganak_domain::output::OutputSpec;
use saganak_domain::request::{RequestOptions, StreamChoice, Subtitle};
use saganak_domain::requests::RequestId;
use saganak_domain::settings::Settings;
use saganak_ipc::AddMessage;
use saganak_net::{DownloadError, NetCause, ProbeResult};
use saganak_service::{DownloadService, RefusedRequest};
use saganak_stream::{Stream, VideoOption};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

#[cfg(feature = "torrent")]
pub mod file_rows;
#[cfg(feature = "torrent")]
pub mod file_tree;
mod output;
mod playlist;
#[cfg(feature = "torrent")]
mod shorten;
#[cfg(feature = "torrent")]
pub mod torrent;
pub mod video;
pub mod waiting;
mod zip;

use output::strings;

use crate::add::{self, Form, SingleReason};
use crate::add_window::Shape;
use crate::app::pick::{self, Ask};
use crate::app::{Presenter, keep_rows, later};
use crate::{AddState, AddWindow, CollectorState, Pick};

/// What `AddState.probe-error-kind` says about an error, and the status the server sent.
fn error_kind(e: &DownloadError) -> (i32, u16) {
    let kind = match e {
        DownloadError::Challenge { .. } => 1,
        DownloadError::Http {
            code: 401 | 403 | 404 | 410,
            ..
        } => 2,
        DownloadError::Http { .. } | DownloadError::Network { http_code: 1.., .. } => 3,
        DownloadError::Quota { .. } => 4,
        DownloadError::Network { cause, .. } => match cause {
            NetCause::Connect => 5,
            NetCause::Timeout => 6,
            _ => 7,
        },
        _ => 0,
    };
    (kind, e.http_code())
}

/// What a link check found.
enum Found {
    File(ProbeResult),
    Stream(ProbeResult, Box<Stream>),
    Failed(DownloadError),
    /// A video page read with yt-dlp.
    Video(Box<saganak_ytdlp::VideoInfo>),
    VideoFailed(saganak_ytdlp::ExtractError),
    /// A video page, but yt-dlp isn't installed.
    NeedsYtdlp,
    /// A playlist or channel read with yt-dlp.
    Playlist(saganak_ytdlp::Playlist),
}

impl Found {
    /// Whether the link can only be added as a video; `now` is what was thought before it was checked.
    const fn needs_video(&self, now: bool) -> bool {
        match self {
            Self::File(_) | Self::Stream(..) => false,
            Self::VideoFailed(_) => true,
            _ => now,
        }
    }
}

/// A download offered from outside the window: the browser extension or a dropped link.
#[derive(Default)]
pub struct Request {
    pub text: String,
    pub file_name: Option<String>,
    pub source: Option<String>,
    pub choice: Option<StreamChoice>,
    pub options: RequestOptions,
    /// Subtitles found on the page, which can still be chosen.
    pub page_subtitles: Vec<Subtitle>,
    pub output: OutputSpec,
    /// The page, when the window opens as "download from a page".
    pub page: Option<String>,
    /// Open with the part picker on.
    pub focus_clip: bool,
    pub thumbnail: Option<String>,
    pub duration_ms: Option<u64>,
    /// The incoming request this answers once it is added.
    pub incoming: Option<RequestId>,
}

impl From<saganak_ipc::AddRequest> for Request {
    fn from(r: saganak_ipc::AddRequest) -> Self {
        Self {
            text: r.text,
            file_name: r.file_name,
            source: r.source,
            choice: r.stream,
            options: r.options,
            page_subtitles: r.subtitle_options,
            output: r.output.unwrap_or_default(),
            page: None,
            focus_clip: false,
            thumbnail: r.thumbnail,
            duration_ms: r.duration_ms,
            incoming: None,
        }
    }
}

/// A box for each network the system tells apart, and for each that the rule in settings already stops.
fn show_rule(a: &AddState<'_>, rule: &NetworkRule) {
    a.set_wired(rule.allows(NetColumn::Wired));
    a.set_wifi(rule.allows(NetColumn::Wifi));
    a.set_on_public(rule.allows(NetColumn::Public));
    a.set_on_metered(rule.allows(NetColumn::Metered));
    a.set_has_public(crate::os::network::tells_public() || rule.avoid_public);
    a.set_has_metered(crate::os::network::tells_metered() || rule.avoid_metered);
}

/// What the boxes say; the networks without one stay as they were.
fn picked_rule(a: &AddState<'_>, kept: &NetworkRule) -> NetworkRule {
    let mut rule = kept.clone();
    rule.set(NetColumn::Wired, a.get_wired());
    rule.set(NetColumn::Wifi, a.get_wifi());
    rule.set(NetColumn::Public, a.get_on_public());
    rule.set(NetColumn::Metered, a.get_on_metered());
    rule
}

struct State {
    probe: Option<ProbeResult>,
    stream: Option<Stream>,
    name_edited: bool,
    network_edited: bool,
    /// The rule it began with; the boxes change what they show of it.
    rule: NetworkRule,
    kind: StorageKind,
    dir_ref: Option<String>,
    schedule_at: Option<i64>,
    choice: Option<StreamChoice>,
    audio: Option<Vec<String>>,
    subtitles: Vec<Subtitle>,
    subtitle_options: Vec<Subtitle>,
    page_subtitles: Vec<Subtitle>,
    thumbnail: Option<String>,
    duration_ms: Option<u64>,
    formats: Vec<Container>,
    qualities: Vec<VideoOption>,
    page_links: Vec<String>,
    zip_entries: Vec<saganak_net::zip::ZipEntry>,
    /// The entry last ticked, where a range with Shift begins.
    zip_anchor: Option<usize>,
    zip_on: Vec<bool>,
    /// The bot check waiting for the browser, by its token.
    verifying: Option<String>,
    /// A stopped download the single link looks like a fresh address for.
    refresh_for: Option<(DownloadId, String)>,
    /// The video page read with yt-dlp, its qualities and the picked one.
    video: Option<saganak_ytdlp::VideoInfo>,
    video_choices: Vec<video::Choice>,
    video_pick: usize,
    /// A playlist or channel being read and picked from.
    list: Option<playlist::ListMode>,
    incoming: Option<RequestId>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            probe: None,
            stream: None,
            name_edited: false,
            network_edited: false,
            rule: NetworkRule::default(),
            kind: StorageKind::Default,
            dir_ref: None,
            schedule_at: None,
            choice: None,
            audio: None,
            subtitles: Vec::new(),
            subtitle_options: Vec::new(),
            page_subtitles: Vec::new(),
            thumbnail: None,
            duration_ms: None,
            formats: Vec::new(),
            qualities: Vec::new(),
            page_links: Vec::new(),
            zip_entries: Vec::new(),
            zip_anchor: None,
            zip_on: Vec::new(),
            verifying: None,
            refresh_for: None,
            video: None,
            video_choices: Vec::new(),
            video_pick: 0,
            list: None,
            incoming: None,
        }
    }
}

pub struct AddView {
    /// Open only while there is something in it.
    window: RefCell<Option<AddWindow>>,
    service: DownloadService,
    rt: tokio::runtime::Handle,
    default_dir: PathBuf,
    state: RefCell<State>,
    /// Each check gets a number; a result for an older one is dropped.
    generation: Cell<u64>,
    debounce: slint::Timer,
    /// Requests that came while the form was open, opened one by one after it closes.
    waiting: RefCell<std::collections::VecDeque<(Request, char)>>,
    /// How many of the requests that waited together are already done.
    taken: Cell<usize>,
    #[cfg(feature = "torrent")]
    torrent: RefCell<Option<torrent::TorrentAdd>>,
    #[cfg(feature = "torrent")]
    torrent_timer: slint::Timer,
}

pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn picks(items: impl Iterator<Item = (String, bool)>) -> Vec<Pick> {
    items
        .map(|(text, checked)| Pick {
            text: text.into(),
            checked,
        })
        .collect()
}

/// The ticked ones by name, for a closed list.
fn ticked(picks: &[Pick]) -> SharedString {
    let names: Vec<&str> = picks.iter().filter(|p| p.checked).map(|p| p.text.as_str()).collect();
    names.join(", ").into()
}

/// What a screen reader says of a row: its cells that have something in them.
fn spoken(cells: &[&str]) -> SharedString {
    let filled: Vec<&str> = cells.iter().copied().filter(|c| !c.is_empty()).collect();
    filled.join(", ").into()
}

impl AddView {
    pub fn new(service: DownloadService, rt: tokio::runtime::Handle, default_dir: PathBuf) -> Self {
        Self {
            window: RefCell::default(),
            service,
            rt,
            default_dir,
            state: RefCell::default(),
            generation: Cell::new(0),
            debounce: slint::Timer::default(),
            waiting: RefCell::default(),
            taken: Cell::new(0),
            #[cfg(feature = "torrent")]
            torrent: RefCell::default(),
            #[cfg(feature = "torrent")]
            torrent_timer: slint::Timer::default(),
        }
    }

    pub fn default_dir(&self) -> &std::path::Path {
        &self.default_dir
    }

    pub(crate) fn window(&self) -> Option<AddWindow> {
        self.window.borrow().as_ref().map(ComponentHandle::clone_strong)
    }

    /// The open window, or a new one that isn't shown yet.
    pub(crate) fn ready_window(&self) -> Option<AddWindow> {
        if let Some(w) = self.window() {
            return Some(w);
        }
        crate::app::with_presenter(|p| {
            if let Some(w) = p.make_add_window() {
                self.window.replace(Some(w));
            }
        });
        self.window()
    }

    fn show(w: &AddWindow) {
        let a = w.global::<AddState>();
        let shape = if a.get_torrent_mode() {
            Shape::Torrent
        } else if a.get_page().is_empty() {
            Shape::File
        } else {
            Shape::Page
        };
        crate::app::with_presenter(|p| p.show_add_window(w, shape));
    }

    /// Closes the window once neither the form nor the link collector is in it.
    pub(crate) fn let_go_if_empty(&self) {
        let empty = |w: &AddWindow| !w.global::<AddState>().get_adding() && !w.global::<CollectorState>().get_open();
        if !self.window().is_some_and(|w| empty(&w)) {
            return;
        }
        if let Some(w) = self.window.take() {
            Presenter::remember_add_window(&w);
            let _ = w.hide();
            // This may run in one of its own callbacks.
            slint::Timer::single_shot(Duration::ZERO, move || drop(w));
        }
    }

    fn settings(&self) -> Settings {
        self.service.settings()
    }

    pub fn open(&self, request: Request, decimal: char) {
        let Some(w) = self.ready_window() else { return };
        let a = w.global::<AddState>();
        if a.get_adding() && request.incoming.is_some_and(|id| self.answering(id)) {
            Self::show(&w);
            return;
        }
        let mut requests = self.split_request(request);
        if a.get_adding() {
            let mut waiting = self.waiting.borrow_mut();
            let mut known: Vec<String> = waiting.iter().map(|(r, _)| r.text.clone()).collect();
            known.push(a.get_text().into());
            requests.retain(|r| waiting::is_new(r, &known));
            waiting.extend(requests.into_iter().map(|r| (r, decimal)));
            drop(waiting);
            self.show_waiting(&w);
            Self::show(&w);
            return;
        }
        let request = requests.remove(0);
        self.wait_first(requests, decimal);
        self.show_waiting(&w);
        let settings = self.settings();
        let form = Form::new(&settings, agents::for_platform("Windows"), &request.text);
        *self.state.borrow_mut() = State {
            kind: form.kind,
            dir_ref: form.dir_ref.clone(),
            name_edited: request.file_name.is_some(),
            rule: form.rule.clone(),
            subtitles: request
                .choice
                .as_ref()
                .map_or_else(Default::default, |c| c.subtitles.clone()),
            choice: request.choice,
            page_subtitles: request.page_subtitles,
            thumbnail: request.thumbnail.clone(),
            duration_ms: request.duration_ms,
            audio: None,
            incoming: request.incoming,
            ..State::default()
        };
        let empty = request.text.trim().is_empty();
        a.set_text(request.text.into());
        a.set_file_name(request.file_name.unwrap_or_default().into());
        a.set_source(request.source.unwrap_or_default().into());
        a.set_connections(i32::from(form.connections));
        a.set_start_paused(false);
        a.set_queue_first(false);
        a.set_helper_failed(false);
        a.set_schedule_label(SharedString::new());
        a.set_advanced(false);
        show_rule(&a, &form.rule);
        a.set_speed_limit(SharedString::new());
        let mut names: Vec<SharedString> = settings.user_agents.iter().map(|u| u.name.as_str().into()).collect();
        names.push(Self::custom_label());
        a.set_agents(ModelRc::new(VecModel::from(names)));
        a.set_agent(i32::try_from(form.agent).unwrap_or(0));
        let mut queues: Vec<SharedString> = vec![Self::main_queue_label()];
        queues.extend(settings.queues.iter().map(|q| SharedString::from(q.name.as_str())));
        a.set_queues(ModelRc::new(VecModel::from(queues)));
        a.set_queue(i32::try_from(form.queue).unwrap_or(0));
        a.set_own_folder(settings.own_folders);
        a.set_custom_agent(form.custom_agent.into());
        for set in [
            AddState::set_referer,
            AddState::set_cookies,
            AddState::set_auth_user,
            AddState::set_auth_pass,
            AddState::set_headers,
            AddState::set_checksum,
            AddState::set_checksum_kind,
            AddState::set_mirrors,
        ] {
            set(&a, SharedString::new());
        }
        let options = request.options;
        a.set_referer(options.referer.unwrap_or_default().into());
        a.set_cookies(options.cookies.unwrap_or_default().into());
        if let Some(ua) = options.user_agent {
            a.set_agent(i32::try_from(settings.user_agents.len()).unwrap_or(0));
            a.set_custom_agent(ua.into());
        }
        self.reset_output(&a, &request.output, request.page.as_deref(), request.focus_clip);
        self.show_location(&w);
        self.clear_probe(&w);
        a.set_adding(true);
        self.text_edited(decimal);
        if empty && request.page.is_some() {
            self.search_page(decimal);
        }
        Self::show(&w);
    }

    /// Whether the form shows this request or will after the one it shows.
    fn answering(&self, id: RequestId) -> bool {
        self.state.borrow().incoming == Some(id) || self.waiting.borrow().iter().any(|(r, _)| r.incoming == Some(id))
    }

    /// Whether the form shows what a request carries.
    pub(crate) fn for_request(&self) -> bool {
        self.state.borrow().incoming.is_some()
    }

    /// The form's incoming request was taken care of.
    fn answered(&self) {
        let request = self.state.borrow_mut().incoming.take();
        if let Some(id) = request {
            self.service.finish_request(id);
        }
    }

    pub fn main_queue_label() -> SharedString {
        saganak_i18n::texts().get("queue_main", &[]).into()
    }

    fn custom_label() -> SharedString {
        saganak_i18n::texts().get("add_queue_custom", &[]).into()
    }

    fn show_location(&self, w: &AddWindow) {
        let s = self.state.borrow();
        let dir = match (s.kind, &s.dir_ref) {
            (StorageKind::Path, Some(dir)) => dir.clone(),
            _ => self.default_dir.display().to_string(),
        };
        w.global::<AddState>().set_location(dir.into());
    }

    fn clear_probe(&self, w: &AddWindow) {
        let a = w.global::<AddState>();
        a.set_probe_state(0);
        a.set_single_reason(0);
        a.set_accept_no_resume(false);
        a.set_audio(ModelRc::default());
        a.set_subtitles(ModelRc::default());
        a.set_refresh_name(SharedString::new());
        a.set_qualities(ModelRc::new(VecModel::from(Vec::<SharedString>::new())));
        self.reset_zip(&a, false);
        let mut s = self.state.borrow_mut();
        s.probe = None;
        s.stream = None;
        s.refresh_for = None;
        s.video = None;
        s.video_choices.clear();
        s.list = None;
    }

    fn links(&self) -> Vec<String> {
        self.window()
            .map_or_else(Default::default, |w| add::links(&w.global::<AddState>().get_text()))
    }

    /// The links changed: the count is shown and a single link is checked after a pause in typing.
    pub fn text_edited(&self, decimal: char) {
        let Some(w) = self.window() else { return };
        #[cfg(feature = "torrent")]
        if self.torrent_text_edited(&w, decimal) {
            return;
        }
        let links = self.links();
        let a = w.global::<AddState>();
        a.set_link_count(i32::try_from(links.len()).unwrap_or(i32::MAX));
        a.set_video_link(
            matches!(links.as_slice(), [url] if saganak_ytdlp::is_video_site(url)) && self.service.ytdlp().is_some(),
        );
        self.generation.set(self.generation.get() + 1);
        self.clear_probe(&w);
        if links.len() == 1 {
            self.schedule_probe(decimal);
        } else {
            self.debounce.stop();
        }
    }

    fn schedule_probe(&self, decimal: char) {
        self.debounce
            .start(slint::TimerMode::SingleShot, Duration::from_millis(500), move || {
                crate::app::with_adding(|v| v.probe(decimal));
            });
    }

    /// Request options changed; a single link is checked again.
    pub fn options_edited(&self, decimal: char) {
        if self.links().len() == 1 && !self.showing_list() {
            self.generation.set(self.generation.get() + 1);
            self.schedule_probe(decimal);
        }
    }

    fn form(&self, w: &AddWindow) -> Form {
        let a = w.global::<AddState>();
        let settings = self.settings();
        let s = self.state.borrow();
        Form {
            text: a.get_text().into(),
            file_name: a.get_file_name().into(),
            name_edited: s.name_edited,
            connections: u16::try_from(a.get_connections()).unwrap_or(settings.default_connections),
            kind: s.kind,
            dir_ref: s.dir_ref.clone(),
            speed_limit_kb: a.get_speed_limit().trim().parse().unwrap_or(0),
            schedule_at: s.schedule_at,
            start_paused: a.get_start_paused(),
            network_edited: s.network_edited,
            rule: picked_rule(&a, &s.rule),
            agent: usize::try_from(a.get_agent()).unwrap_or(0),
            custom_agent: a.get_custom_agent().into(),
            referer: a.get_referer().into(),
            cookies: a.get_cookies().into(),
            auth_user: a.get_auth_user().into(),
            auth_pass: a.get_auth_pass().into(),
            headers: a.get_headers().into(),
            checksum: a.get_checksum().into(),
            mirrors: a.get_mirrors().into(),
            queue: usize::try_from(a.get_queue()).unwrap_or(0),
            own_folder: a.get_own_folder(),
            choice: s.choice.clone(),
            audio: s.audio.clone(),
            subtitles: s.subtitles.clone(),
            output: self.output_spec(&a, &s),
            zip_pick: self.zip_pick(),
            page: {
                drop(s);
                self.page_choice()
            },
        }
    }

    /// The single link and its request options, for the connection check.
    pub fn probe_target(&self) -> Option<(String, saganak_domain::request::RequestOptions)> {
        let w = self.window()?;
        let links = self.links();
        let [url] = links.as_slice() else { return None };
        let options = self.form(&w).options(&self.settings().user_agents);
        Some((url.clone(), options))
    }

    fn probe(&self, decimal: char) {
        let Some(w) = self.window() else { return };
        let links = self.links();
        let [url] = links.as_slice() else { return };
        let form = self.form(&w);
        let options = form.options(&self.settings().user_agents);
        let choice = form.probe_choice();
        let generation = self.generation.get();
        w.global::<AddState>().set_probe_state(1);
        let matched = self.service.expired_match(url);
        w.global::<AddState>().set_refresh_name(
            matched
                .as_ref()
                .map_or_else(SharedString::new, |d| d.file_name.as_str().into()),
        );
        self.state.borrow_mut().refresh_for = matched.map(|d| (d.id, url.clone()));
        let service = self.service.clone();
        let url = url.clone();
        let has_ytdlp = service.ytdlp().is_some();
        let video_site = saganak_ytdlp::is_video_site(&url);
        if video_site && has_ytdlp && saganak_ytdlp::is_list_url(&url) {
            let cookies = Some(form.cookies.clone()).filter(|c| !c.trim().is_empty());
            self.start_list(&w.global::<AddState>(), &url, cookies);
            return;
        }
        self.rt.spawn(async move {
            let page = if video_site && has_ytdlp {
                Some(video::found(
                    service.probe_page(&url, saganak_ytdlp::is_list_url(&url)).await,
                ))
            } else {
                None
            };
            // A file on a video site, like an image or a download link, is checked like any other link.
            let found = if let Some(found @ (Found::Video(_) | Found::Playlist(_))) = page {
                found
            } else if video_site && !has_ytdlp {
                Found::NeedsYtdlp
            } else {
                match service.probe(&url, &options).await {
                    // A video site's page that yt-dlp couldn't read: its error, not the page as a file.
                    Ok(p) if p.mime_type.as_deref().is_some_and(|m| m.starts_with("text/html")) && page.is_some() => {
                        page.unwrap_or(Found::File(p))
                    }
                    Ok(p) if has_ytdlp && p.mime_type.as_deref().is_some_and(|m| m.starts_with("text/html")) => {
                        match video::found(service.probe_page(&url, false).await) {
                            found @ Found::Video(_) => found,
                            _ => Found::File(p),
                        }
                    }
                    Err(e) => Found::Failed(e),
                    Ok(p) if add::is_stream_link(&p) => {
                        match service.probe_stream(&p.final_url, &options, Some(&choice)).await {
                            Ok(Some(stream)) => Found::Stream(p, Box::new(stream)),
                            _ => Found::File(p),
                        }
                    }
                    Ok(p) => Found::File(p),
                }
            };
            later(move |app| app.adding().found(generation, found, decimal));
        });
    }

    fn found(&self, generation: u64, found: Found, decimal: char) {
        if generation != self.generation.get() {
            return;
        }
        let Some(w) = self.window() else { return };
        let a = w.global::<AddState>();
        a.set_video_link(found.needs_video(a.get_video_link()));
        match found {
            Found::Failed(e) => {
                let (kind, code) = error_kind(&e);
                a.set_probe_error_kind(kind);
                a.set_probe_code(i32::from(code));
                a.set_probe_error(saganak_service::mask(&e.to_string()).into());
                a.set_challenge(kind == 1);
                a.set_probe_state(2);
            }
            Found::File(p) => {
                self.take_identity(&a, &p);
                a.set_resume(match p.resume_support {
                    saganak_domain::download::ResumeSupport::Supported => 0,
                    saganak_domain::download::ResumeSupport::NotSupported => 1,
                    saganak_domain::download::ResumeSupport::Unknown => 2,
                });
                a.set_size(
                    p.content_length
                        .map_or_else(Default::default, |n| format::bytes(n, decimal))
                        .into(),
                );
                a.set_mime(p.mime_type.clone().unwrap_or_default().into());
                a.set_category(crate::list::category_index(saganak_domain::files::category_of(
                    &p.file_name,
                    p.mime_type.as_deref(),
                )));
                a.set_single_reason(match add::single_reason(&p) {
                    None => 0,
                    Some(SingleReason::NoRange) => 1,
                    Some(SingleReason::UnknownSize) => 2,
                    Some(SingleReason::Encoded) => 3,
                });
                if !self.state.borrow().name_edited {
                    a.set_file_name(p.file_name.as_str().into());
                }
                self.reset_zip(&a, zip::is_zip(&p));
                self.state.borrow_mut().probe = Some(p);
                a.set_probe_state(3);
            }
            Found::Video(info) => {
                self.show_video(&a, *info);
                a.set_single_reason(0);
                a.set_probe_state(5);
            }
            Found::VideoFailed(e) => {
                a.set_probe_error_kind(0);
                a.set_probe_code(0);
                a.set_probe_error(video::video_error(&e).into());
                a.set_challenge(false);
                a.set_probe_state(2);
            }
            Found::NeedsYtdlp => a.set_probe_state(6),
            Found::Playlist(list) => {
                self.show_playlist(&a, list);
                a.set_probe_state(7);
            }
            Found::Stream(p, stream) => {
                self.take_identity(&a, &p);
                self.show_stream(&a, &stream, decimal);
                if !self.state.borrow().name_edited {
                    a.set_file_name(add::with_extension(&p.file_name, stream.extension()).into());
                }
                let mut s = self.state.borrow_mut();
                s.probe = Some(p);
                s.stream = Some(*stream);
                drop(s);
                a.set_single_reason(0);
                a.set_probe_state(4);
            }
        }
    }

    /// The server only took another identity or no referrer; the download must use the same.
    fn take_identity(&self, a: &AddState<'_>, p: &ProbeResult) {
        if p.dropped_referer {
            a.set_referer(SharedString::new());
        }
        if let Some(referer) = &p.added_referer {
            a.set_referer(referer.as_str().into());
        }
        if let Some(ua) = &p.user_agent {
            a.set_agent(i32::try_from(self.settings().user_agents.len()).unwrap_or(0));
            a.set_custom_agent(ua.as_str().into());
        }
    }

    fn show_stream(&self, a: &AddState<'_>, stream: &Stream, decimal: char) {
        let form_subs = {
            let s = self.state.borrow();
            let sent = s.choice.as_ref().map_or_else(Default::default, |c| c.subtitles.clone());
            if !s.page_subtitles.is_empty() {
                s.page_subtitles.clone()
            } else if sent.is_empty() {
                stream.subtitle_options.iter().map(add::domain_subtitle).collect()
            } else {
                sent
            }
        };
        {
            let mut s = self.state.borrow_mut();
            if s.subtitles.is_empty() && s.choice.as_ref().is_none_or(|c| c.subtitles.is_empty()) {
                s.subtitles = form_subs.iter().filter(|x| x.is_default).cloned().collect();
            }
            s.subtitle_options = form_subs;
        }
        let video = &stream.video;
        let seconds = video.media.duration();
        a.set_dash(stream.dash);
        a.set_stream_live(stream.is_live());
        let audio = self.state.borrow().audio.clone();
        a.set_stream_size(
            add::stream_estimate(stream, audio.as_deref())
                .map_or_else(Default::default, |n| format::bytes(n, decimal))
                .into(),
        );
        a.set_stream_resolution(video.resolution.clone().unwrap_or_default().replace('x', "×").into());
        a.set_stream_bitrate(
            if video.bandwidth > 0 {
                format::speed(video.bandwidth / 8, true, decimal)
            } else {
                String::new()
            }
            .into(),
        );
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let secs = seconds as u64;
        a.set_stream_duration(if secs > 0 { video::duration(secs) } else { String::new() }.into());
        a.set_stream_segments(i32::try_from(video.media.segments.len()).unwrap_or(i32::MAX));
        a.set_stream_format(stream.extension().to_uppercase().into());
        a.set_audio_count(i32::try_from(stream.audio.len()).unwrap_or(0));
        a.set_can_mux(stream.can_mux);
        self.refresh_picks(a, stream);
        self.show_qualities(a, stream, decimal);
    }

    fn refresh_picks(&self, a: &AddState<'_>, stream: &Stream) {
        {
            let s = self.state.borrow();
            let audio_on = |name: &String| s.audio.as_ref().is_none_or(|on| on.contains(name));
            let audio = picks(stream.audio_options.iter().map(|n| (n.clone(), audio_on(n))));
            a.set_audio_summary(ticked(&audio));
            keep_rows(&a.get_audio(), audio, |m| a.set_audio(m));
        }
        self.refresh_subtitle_picks(a);
    }

    fn refresh_subtitle_picks(&self, a: &AddState<'_>) {
        let s = self.state.borrow();
        let subtitles = picks(s.subtitle_options.iter().enumerate().map(|(i, sub)| {
            let label = sub
                .label
                .clone()
                .or_else(|| sub.language.clone())
                .unwrap_or_else(|| format!("#{}", i + 1));
            (label, s.subtitles.contains(sub))
        }));
        a.set_subtitle_summary(ticked(&subtitles));
        keep_rows(&a.get_subtitles(), subtitles, |m| a.set_subtitles(m));
    }

    pub fn toggle_audio(&self, index: usize, on: bool, decimal: char) {
        let Some(w) = self.window() else { return };
        let Some(stream) = self.state.borrow().stream.clone() else {
            return;
        };
        let Some(name) = stream.audio_options.get(index).cloned() else {
            return;
        };
        {
            let mut s = self.state.borrow_mut();
            let mut now = s.audio.clone().unwrap_or_else(|| stream.audio_options.clone());
            if on {
                if !now.contains(&name) {
                    now.push(name);
                }
            } else {
                now.retain(|n| *n != name);
            }
            if !now.is_empty() {
                s.audio = (now.len() < stream.audio_options.len()).then_some(now);
            }
        }
        let a = w.global::<AddState>();
        self.refresh_picks(&a, &stream);
        let audio = self.state.borrow().audio.clone();
        a.set_stream_size(
            add::stream_estimate(&stream, audio.as_deref())
                .map_or_else(Default::default, |n| format::bytes(n, decimal))
                .into(),
        );
    }

    pub fn toggle_subtitle(&self, index: usize, on: bool) {
        let Some(w) = self.window() else { return };
        {
            let mut s = self.state.borrow_mut();
            let Some(sub) = s.subtitle_options.get(index).cloned() else {
                return;
            };
            s.subtitles.retain(|x| *x != sub);
            if on {
                s.subtitles.push(sub);
            }
        }
        let stream = self.state.borrow().stream.clone();
        match stream {
            Some(stream) => self.refresh_picks(&w.global::<AddState>(), &stream),
            None => self.refresh_subtitle_picks(&w.global::<AddState>()),
        }
    }

    pub fn name_edited(&self) {
        self.state.borrow_mut().name_edited = true;
    }

    pub fn network_edited(&self) {
        self.state.borrow_mut().network_edited = true;
    }

    pub fn checksum_edited(&self) {
        let Some(w) = self.window() else { return };
        let a = w.global::<AddState>();
        let kind = ChecksumType::guess(&a.get_checksum()).map_or_else(Default::default, |k| k.as_str().to_owned());
        a.set_checksum_kind(kind.into());
    }

    pub fn paste(&self, decimal: char) {
        let Some(w) = self.window() else { return };
        if let Some(text) = crate::clipboard::text() {
            w.global::<AddState>().set_text(text.into());
            self.text_edited(decimal);
        }
    }

    pub fn change_location(&self) {
        let Some(w) = self.window() else { return };
        let start = w.global::<AddState>().get_location().to_string();
        let dialog = rfd::AsyncFileDialog::new().set_directory(start);
        pick::pick(w.window(), dialog, Ask::Folder, |p, dir| {
            p.adding().location_picked(&dir);
        });
    }

    fn location_picked(&self, dir: &Path) {
        let Some(w) = self.window().filter(|w| w.window().is_visible()) else {
            return;
        };
        let mut s = self.state.borrow_mut();
        s.kind = StorageKind::Path;
        s.dir_ref = Some(dir.display().to_string());
        drop(s);
        self.show_location(&w);
        #[cfg(feature = "torrent")]
        self.torrent_refresh_view();
    }

    pub fn open_schedule(&self) {
        let Some(w) = self.window() else { return };
        let a = w.global::<AddState>();
        let tz = jiff::tz::TimeZone::system();
        let at = self
            .state
            .borrow()
            .schedule_at
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .map_or_else(
                || {
                    let now = jiff::Timestamp::now().to_zoned(tz.clone());
                    now.checked_add(jiff::Span::new().hours(1)).unwrap_or(now)
                },
                |t| t.to_zoned(tz.clone()),
            );
        a.set_schedule_date(at.strftime("%d.%m.%Y").to_string().into());
        a.set_schedule_time(
            if self.state.borrow().schedule_at.is_some() {
                at.strftime("%H:%M").to_string()
            } else {
                at.strftime("%H:00").to_string()
            }
            .into(),
        );
        a.set_schedule_invalid(false);
        a.set_scheduling(true);
    }

    pub fn schedule_picked(&self) {
        let Some(w) = self.window() else { return };
        let a = w.global::<AddState>();
        match parse_schedule(&a.get_schedule_date(), &a.get_schedule_time()) {
            Some(ms) => {
                self.state.borrow_mut().schedule_at = Some(ms);
                a.set_schedule_label(format!("{} {}", a.get_schedule_date(), a.get_schedule_time()).into());
                a.set_scheduling(false);
            }
            None => a.set_schedule_invalid(true),
        }
    }

    pub fn schedule_cleared(&self) {
        let Some(w) = self.window() else { return };
        let a = w.global::<AddState>();
        self.state.borrow_mut().schedule_at = None;
        a.set_schedule_label(SharedString::new());
        a.set_scheduling(false);
    }

    /// Opens the address in the browser with a mark the extension recognizes; once the check passes there, the
    /// extension sends the browser's cookies and identity back with the same token.
    pub fn verify(&self) -> Option<String> {
        let links = self.links();
        let [url] = links.as_slice() else { return None };
        let token = saganak_ipc::lan::new_code() + &saganak_ipc::lan::new_code();
        let base = url.split('#').next().unwrap_or(url);
        crate::platform::open_url(&format!("{base}#saganak-verify={token}"));
        self.state.borrow_mut().verifying = Some(token.clone());
        Some(token)
    }

    /// The browser passed the check: the add window takes its cookies and identity and looks at the address again.
    pub fn verified(
        &self,
        token: &str,
        url: Option<&str>,
        cookies: Option<&str>,
        user_agent: Option<&str>,
        decimal: char,
    ) -> bool {
        if self.state.borrow().verifying.as_deref() != Some(token) {
            return false;
        }
        self.state.borrow_mut().verifying = None;
        let Some(w) = self.window() else { return false };
        let a = w.global::<AddState>();
        if let Some(url) = url.filter(|u| !u.is_empty()) {
            a.set_text(url.into());
        }
        if let Some(c) = cookies {
            a.set_cookies(c.into());
        }
        if let Some(ua) = user_agent.filter(|u| !u.is_empty()) {
            a.set_agent(i32::try_from(self.settings().user_agents.len()).unwrap_or(0));
            a.set_custom_agent(ua.into());
        }
        a.set_advanced(true);
        self.text_edited(decimal);
        Self::show(&w);
        true
    }

    pub fn submit(&self) {
        #[cfg(feature = "torrent")]
        if self.torrent_submit() {
            return;
        }
        let Some(w) = self.window() else { return };
        let form = self.form(&w);
        let settings = self.settings();
        let items = self.list_items(&w.global::<AddState>());
        if self.showing_list() && items.is_empty() {
            return;
        }
        if items.is_empty() && w.global::<AddState>().get_video_link() && self.page_choice().is_none() {
            return;
        }
        let downloads = if items.is_empty() {
            let s = self.state.borrow();
            form.downloads(&settings, s.probe.as_ref(), s.stream.as_ref(), now_ms())
        } else {
            items
                .into_iter()
                .flat_map(|item| form.of_list(item).downloads(&settings, None, None, now_ms()))
                .collect()
        };
        if downloads.is_empty() {
            return;
        }
        if self.showing_list() && self.list_needs_confirm(&w.global::<AddState>(), downloads.len()) {
            return;
        }
        self.stop_list();
        self.service.enqueue(downloads);
        self.answered();
        self.close();
    }

    /// What the form would add, to send it to another device; `None` while there is nothing.
    fn message(&self, w: &AddWindow) -> Option<AddMessage> {
        #[cfg(feature = "torrent")]
        if w.global::<AddState>().get_torrent_mode() {
            return self.torrent_message();
        }
        let form = self.form(w);
        let settings = self.settings();
        let items = self.list_items(&w.global::<AddState>());
        if self.showing_list() && items.is_empty() {
            return None;
        }
        let message = if items.is_empty() {
            let s = self.state.borrow();
            form.message(&settings, s.probe.as_ref(), s.stream.as_ref())
        } else {
            AddMessage {
                items: items
                    .into_iter()
                    .flat_map(|item| form.of_list(item).message(&settings, None, None).items)
                    .collect(),
                ..AddMessage::default()
            }
        };
        (!message.items.is_empty()).then_some(message)
    }

    /// Sends what the form shows to a paired device. An incoming request it was opened for keeps waiting.
    pub fn send_to(&self, device: &str) -> Option<Result<(), RefusedRequest>> {
        let w = self.window()?;
        let message = self.message(&w)?;
        let sent = self.service.send_to_device(device, message).map(|_| ());
        if sent.is_ok() {
            self.stop_list();
            self.close();
        }
        Some(sent)
    }

    /// The stopped download to give the single link to, if the user chose that over adding a new one, and the incoming
    /// request the link came with.
    pub fn take_refresh(&self) -> Option<(DownloadId, String, Option<RequestId>)> {
        let (target, request) = {
            let mut s = self.state.borrow_mut();
            (s.refresh_for.take(), s.incoming)
        };
        let (id, url) = target?;
        self.close();
        Some((id, url, request))
    }

    pub fn close(&self) {
        #[cfg(feature = "torrent")]
        self.torrent_close();
        self.generation.set(self.generation.get() + 1);
        self.debounce.stop();
        {
            let mut s = self.state.borrow_mut();
            s.list = None;
            s.incoming = None;
        }
        if let Some(w) = self.window() {
            let a = w.global::<AddState>();
            a.set_torrent_mode(false);
            a.set_adding(false);
            a.set_scheduling(false);
            let next = self.next_waiting();
            self.show_waiting(&w);
            if let Some((request, decimal)) = next {
                crate::app::later(move |p| p.adding().open(request, decimal));
            } else {
                self.let_go_if_empty();
            }
        }
    }
}

/// `DD.MM.YYYY` and `HH:MM` in local time, as epoch milliseconds.
fn parse_schedule(date: &str, time: &str) -> Option<i64> {
    let mut d = date.trim().split('.').map(|p| p.trim().parse::<i32>().ok());
    let (day, month, year) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.trim().split(':').map(|p| p.trim().parse::<i32>().ok());
    let (hour, minute) = (t.next()??, t.next().flatten().unwrap_or(0));
    let dt = jiff::civil::DateTime::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
        i8::try_from(hour).ok()?,
        i8::try_from(minute).ok()?,
        0,
        0,
    )
    .ok()?;
    Some(
        dt.to_zoned(jiff::tz::TimeZone::system())
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}

#[cfg(test)]
mod tests {
    use saganak_domain::download::ResumeSupport;
    use saganak_net::{DownloadError, NetCause, ProbeResult};
    use saganak_ytdlp::ExtractError;

    use super::{Found, error_kind, parse_schedule};

    #[test]
    fn a_plain_file_on_a_video_site_is_no_video() {
        let picture = ProbeResult {
            request_url: "https://www.instagram.com/a.jpg".into(),
            final_url: "https://www.instagram.com/a.jpg".into(),
            http_code: 200,
            content_length: Some(1),
            resume_support: ResumeSupport::Supported,
            file_name: "a.jpg".into(),
            mime_type: Some("image/jpeg".into()),
            etag: None,
            last_modified: None,
            content_encoding: None,
            decoded: false,
            user_agent: None,
            bounded_ranges: false,
            dropped_referer: false,
            added_referer: None,
            browser_tls: false,
        };
        assert!(!Found::File(picture).needs_video(true));
        assert!(Found::VideoFailed(ExtractError::Private).needs_video(false));
        assert!(Found::NeedsYtdlp.needs_video(true));
    }

    #[test]
    fn schedule_times_parse_in_local_time() {
        assert!(parse_schedule("16.12.2026", "21:30").is_some());
        assert!(parse_schedule("31.02.2026", "10:00").is_none());
        assert!(parse_schedule("16.12.2026", "25:00").is_none());
        assert!(parse_schedule("bad", "10:00").is_none());
        let a = parse_schedule("16.12.2026", "21:00").unwrap_or_default();
        let b = parse_schedule("16.12.2026", "22:00").unwrap_or_default();
        assert_eq!(b - a, 3_600_000);
    }

    #[test]
    fn a_failed_check_says_what_went_wrong() {
        let http = |code| DownloadError::Http {
            code,
            message: "HTTP".into(),
        };
        let busy = DownloadError::Network {
            message: "HTTP 503".into(),
            cause: NetCause::Status,
            http_code: 503,
            retry_after: None,
        };
        let table = [
            (http(404), (2, 404)),
            (http(451), (3, 451)),
            (busy, (3, 503)),
            (DownloadError::network("refused", NetCause::Connect), (5, 0)),
            (DownloadError::network("late", NetCause::Timeout), (6, 0)),
            (DownloadError::network("closed", NetCause::Closed), (7, 0)),
            (DownloadError::Unknown("other".into()), (0, 0)),
        ];
        for (error, expected) in table {
            assert_eq!(error_kind(&error), expected, "{error:?}");
        }
    }
}
