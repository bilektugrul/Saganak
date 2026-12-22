//! What this machine's ffmpeg can make, read once at start.

use std::sync::OnceLock;

use saganak_domain::output::Container;

static CAPABILITIES: OnceLock<saganak_ipc::Capabilities> = OnceLock::new();

const ALL: [Container; 7] = [
    Container::Mp4,
    Container::Mkv,
    Container::Webm,
    Container::Mp3,
    Container::M4a,
    Container::Opus,
    Container::Flac,
];

pub async fn detect() {
    let found = match saganak_media::find(std::env::var_os("SAGANAK_FFMPEG").as_deref().map(std::path::Path::new)) {
        Some(ffmpeg) => {
            let encoders = saganak_media::Encoders::of(&ffmpeg).await;
            saganak_ipc::Capabilities {
                ffmpeg: true,
                containers: ALL
                    .into_iter()
                    .filter(|c| encoders.can_make(*c, false))
                    .map(|c| c.as_str().to_owned())
                    .collect(),
                precise_cut: encoders.can_make(Container::Mp4, true),
                ..saganak_ipc::Capabilities::default()
            }
        }
        None => saganak_ipc::Capabilities::default(),
    };
    let _ = CAPABILITIES.set(found);
}

/// What the extension is told; `None` until detection has finished.
pub fn for_settings(settings: &saganak_domain::settings::Settings) -> Option<saganak_ipc::Capabilities> {
    let mut found = CAPABILITIES.get()?.clone();
    found.torrent = cfg!(feature = "torrent") && settings.torrent_enabled;
    found.leave_magnets = settings.torrent_leave_magnets;
    Some(found)
}

/// The containers the add window offers: all of them until detection finishes, then those ffmpeg can make.
pub fn containers() -> Vec<Container> {
    match CAPABILITIES.get() {
        Some(c) if c.ffmpeg => ALL
            .into_iter()
            .filter(|x| c.containers.iter().any(|n| n == x.as_str()))
            .collect(),
        Some(_) => Vec::new(),
        None => ALL.to_vec(),
    }
}

pub fn precise_cut() -> bool {
    CAPABILITIES.get().is_none_or(|c| c.precise_cut)
}
