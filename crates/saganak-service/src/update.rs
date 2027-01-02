//! Finding a newer Sağanak among the GitHub releases and the published Latest Build, and fetching its installer.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::release_notes::{MAX_BLOCKS, NoteBlock, VersionNotes, read_notes, title_block};

pub const RELEASES_URL: &str = "https://api.github.com/repos/bilektugrul/Saganak/releases?per_page=30";

/// Where the description and the files of the Latest Build are.
const LATEST_BUILD_URL: &str = "https://github.com/bilektugrul/Saganak/releases/download/latest-build";
pub const LATEST_BUILD_PAGE: &str = "https://github.com/bilektugrul/Saganak/releases/tag/latest-build";
/// Goes to the newest release's page; GitHub doesn't limit how often it is asked, unlike its API.
const NEWEST_PAGE: &str = "https://github.com/bilektugrul/Saganak/releases/latest";
const COMPARE_URL: &str = "https://github.com/bilektugrul/Saganak/compare";
/// How many releases' notes are read at most.
const MAX_VERSIONS: usize = 10;
/// How many changes of a Latest Build are listed at most.
const MAX_CHANGES: usize = 200;

/// Where updates are looked for.
pub struct UpdateSources {
    pub releases: String,
    /// The folder of the Latest Build's files, without a slash at its end.
    pub latest_build: String,
    /// The address that leads to the newest release's page.
    pub newest_page: String,
}

impl Default for UpdateSources {
    fn default() -> Self {
        Self {
            releases: RELEASES_URL.into(),
            latest_build: LATEST_BUILD_URL.into(),
            newest_page: NEWEST_PAGE.into(),
        }
    }
}

/// The Sağanak that is running.
#[derive(Clone, Debug)]
pub struct Installed {
    /// The last released version it is based on.
    pub version: String,
    /// How many commits it has behind it; `None` when its build didn't know.
    pub build: Option<u32>,
    /// What GitHub knows it by: a commit or a tag.
    pub reference: String,
}

/// The build a Latest Build offer is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateBuild {
    pub number: u32,
    pub commit: String,
}

/// Why the Latest Build had nothing to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateNote {
    /// None is published for this device.
    NoBuild,
    /// The running build has no number to compare with.
    Unnumbered,
}

/// What a look for updates found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateAnswer {
    pub offer: Option<Release>,
    pub note: Option<UpdateNote>,
    /// The notes of every release after the running one, up to the offer; the newest first.
    pub notes: Vec<VersionNotes>,
    /// How many changes a Latest Build lists; `None` when that isn't known.
    pub changes: Option<u32>,
    /// Whether the offer is the one `ignore_update` was last called for.
    pub ignored: bool,
}

/// A newer release and its installer for this platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub asset_name: String,
    pub asset_url: String,
    pub size: u64,
    /// What the installer's SHA-256 has to be, in lower-case hex.
    pub sha256: Option<String>,
    /// Set for a Latest Build; `version` is then the release it comes after.
    pub build: Option<UpdateBuild>,
}

impl Release {
    /// What makes it the same offer again, wherever it was read.
    pub fn id(&self) -> String {
        let build = self.build.as_ref();
        build.map_or_else(|| format!("v{}", self.version), |b| format!("build:{}", b.commit))
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

impl GhRelease {
    /// Whether it is an app release (`v…` tags; extension releases are `ext-v…`) later than `current`.
    fn is_after(&self, current: &str) -> bool {
        !self.draft && !self.prerelease && self.tag_name.starts_with('v') && is_newer(&self.tag_name, current)
    }

    fn version(&self) -> String {
        self.tag_name.trim_start_matches('v').to_owned()
    }
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

fn parts(version: &str) -> Option<(u64, u64, u64)> {
    let mut it = version.trim().trim_start_matches('v').split(['.', '-', '+']);
    Some((
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next().unwrap_or("0").parse().ok()?,
    ))
}

/// Whether `candidate` is a later version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parts(candidate), parts(current)), (Some(a), Some(b)) if a > b)
}

/// The SHA-256 in GitHub's `digest` of a file (`sha256:<hex>`).
fn sha256_of(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// The newest app release later than `current` that has an installer ending in `extension`.
pub fn newest(json: &str, current: &str, extension: &str) -> Option<Release> {
    let releases: Vec<GhRelease> = serde_json::from_str(json).ok()?;
    releases
        .into_iter()
        .filter(|r| r.is_after(current))
        .filter_map(|r| {
            let version = r.version();
            let asset = pick_asset(r.assets, extension)?;
            Some(Release {
                version,
                page: r.html_url.unwrap_or_default(),
                asset_name: asset.name,
                asset_url: asset.browser_download_url,
                size: asset.size,
                sha256: asset.digest.as_deref().and_then(sha256_of),
                build: None,
            })
        })
        .max_by_key(|r| parts(&r.version))
}

/// The notes of the app releases later than `current`, whichever system they are for; the newest first.
pub fn newer_notes(json: &str, current: &str) -> Vec<VersionNotes> {
    let mut releases: Vec<GhRelease> = serde_json::from_str(json).unwrap_or_default();
    releases.retain(|r| r.is_after(current));
    releases.sort_by_key(|r| std::cmp::Reverse(parts(&r.tag_name)));
    let mut notes = Vec::new();
    let mut room = MAX_BLOCKS;
    for r in releases {
        if room == 0 || notes.len() == MAX_VERSIONS {
            break;
        }
        let mut blocks = read_notes(r.body.as_deref().unwrap_or_default());
        if blocks.is_empty() {
            continue;
        }
        if blocks.len() > room {
            blocks.truncate(room);
            blocks.push(NoteBlock::cut());
        }
        room = room.saturating_sub(blocks.len());
        notes.push(VersionNotes {
            version: r.version(),
            blocks,
        });
    }
    notes
}

/// What the page of the newest release says by its address alone (`…/releases/tag/v0.9.0`); `None` when it is no page
/// of an app release.
pub fn from_page(page: &str, current: &str, extension: &str) -> Option<Latest> {
    from_page_for(page, current, extension, own_abi())
}

fn from_page_for(page: &str, current: &str, extension: &str, abi: Option<&str>) -> Option<Latest> {
    let (site, version) = page.split_once("/releases/tag/v")?;
    parts(version)?;
    if !is_newer(version, current) {
        return Some(Latest::Current);
    }
    let Some(ending) = installer_ending(extension, abi) else {
        return Some(Latest::Missing);
    };
    let program = if extension == ".exe" {
        "Saganak-Setup"
    } else {
        "Saganak"
    };
    let name = format!("{program}-{version}{ending}");
    Some(Latest::Offer(Release {
        version: version.to_owned(),
        page: page.to_owned(),
        asset_url: format!("{site}/releases/download/v{version}/{name}"),
        asset_name: name,
        size: 0,
        sha256: None,
        build: None,
    }))
}

/// How the name of a release's installer goes on after the version, for a system and an ABI as `own_abi` names it.
fn installer_ending(extension: &str, abi: Option<&str>) -> Option<String> {
    let arch = match (extension, abi?) {
        // One file for every processor.
        (".dmg" | ".apk", _) => return Some(extension.to_owned()),
        (".exe", "arm64-v8a") => "arm64",
        (".appimage", "arm64-v8a") => "aarch64",
        (".appimage", "armeabi-v7a") => "armv7",
        (".exe", "x86") => "x86",
        (".appimage", "x86") => "i686",
        (_, "x86_64") => "x86_64",
        _ => return None,
    };
    let extension = if extension == ".appimage" {
        ".AppImage"
    } else {
        extension
    };
    Some(format!("-{arch}{extension}"))
}

/// The description published beside the files of the Latest Build, one for each system.
#[derive(Deserialize)]
struct Manifest {
    format: u32,
    version: String,
    number: u32,
    commit: String,
    files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
struct ManifestFile {
    name: String,
    /// An ABI as `own_abi` names it, or "universal".
    arch: String,
    size: u64,
    sha256: String,
}

impl ManifestFile {
    /// A plain name that can't lead out of the release, with the size and sum to check it by.
    fn is_sound(&self) -> bool {
        self.size > 0
            && is_hex(&self.sha256, 64)
            && !self.name.is_empty()
            && !self.name.starts_with('.')
            && !self.name.contains("..")
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    }
}

/// The changes in the description of the Latest Build; numbered by the first build that has them.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Changes {
    /// The list has every change with a higher number.
    since: u32,
    /// The number of the release the build comes after.
    released: u32,
    /// The newest first.
    list: Vec<Change>,
}

#[derive(Clone, Debug, Deserialize)]
struct Change {
    number: u32,
    title: String,
}

/// The changes in a description, which `read_latest` reads without them; `None` when there are none to read.
pub(crate) fn read_changes(json: &str) -> Option<Changes> {
    #[derive(Deserialize)]
    struct Described {
        changes: Changes,
    }
    serde_json::from_str::<Described>(json).ok().map(|d| d.changes)
}

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// What the Latest Build is to the running one.
#[derive(Debug, PartialEq, Eq)]
pub enum Latest {
    Offer(Release),
    /// Not newer than the running one.
    Current,
    /// None for this device.
    Missing,
}

/// The name of the description for the system whose installers end in `extension`.
pub fn manifest_name(extension: &str) -> Option<&'static str> {
    match extension {
        ".exe" => Some("windows.json"),
        ".appimage" => Some("linux.json"),
        ".dmg" => Some("macos.json"),
        ".apk" => Some("android.json"),
        _ => None,
    }
}

/// Reads the description of the Latest Build whose files are in `folder`, for the running build `number` that GitHub
/// knows as `reference`; `None` when it can't be read.
pub fn read_latest(json: &str, number: u32, reference: &str, extension: &str, folder: &str) -> Option<Latest> {
    read_latest_for(json, (number, reference), (extension, own_abi()), folder)
}

fn read_latest_for(
    json: &str,
    (number, reference): (u32, &str),
    (extension, abi): (&str, Option<&str>),
    folder: &str,
) -> Option<Latest> {
    let build: Manifest = serde_json::from_str(json).ok()?;
    let sound = build.format == 1
        && is_hex(&build.commit, 40)
        && parts(&build.version).is_some()
        && build.files.iter().all(ManifestFile::is_sound);
    if !sound {
        return None;
    }
    let Some(file) = build.files.into_iter().find(|f| {
        f.name.to_lowercase().ends_with(extension) && (f.arch == "universal" || Some(f.arch.as_str()) == abi)
    }) else {
        return Some(Latest::Missing);
    };
    if build.number <= number {
        return Some(Latest::Current);
    }
    Some(Latest::Offer(Release {
        version: build.version,
        page: format!("{COMPARE_URL}/{reference}...{}", build.commit),
        asset_url: format!("{folder}/{}", file.name),
        asset_name: file.name,
        size: file.size,
        sha256: Some(file.sha256),
        build: Some(UpdateBuild {
            number: build.number,
            commit: build.commit,
        }),
    }))
}

/// The Latest Build, unless a release newer than the one it comes after is out.
fn choose(release: Option<Release>, latest: Option<Release>) -> Option<Release> {
    match (release, latest) {
        (Some(r), Some(l)) if is_newer(&r.version, &l.version) => Some(r),
        (_, Some(l)) => Some(l),
        (r, None) => r,
    }
}

/// Joins what was found among the releases and as the Latest Build. An offer counts even when the other place couldn't
/// be read; without one, the failure is what is told.
pub fn merge<E>(release: Result<Option<Release>, E>, latest: Result<Latest, E>) -> Result<UpdateAnswer, E> {
    let (release, latest) = match (release, latest) {
        (Err(_), Ok(Latest::Offer(l))) => (None, Latest::Offer(l)),
        (Err(e), _) | (Ok(None), Err(e)) => return Err(e),
        (Ok(r), Err(_)) => (r, Latest::Current),
        (Ok(r), Ok(l)) => (r, l),
    };
    let note = (latest == Latest::Missing).then_some(UpdateNote::NoBuild);
    let latest = match latest {
        Latest::Offer(l) => Some(l),
        Latest::Current | Latest::Missing => None,
    };
    Ok(UpdateAnswer {
        offer: choose(release, latest),
        note,
        ..UpdateAnswer::default()
    })
}

/// Adds the notes of the releases up to the offer.
pub(crate) fn with_notes(mut answer: UpdateAnswer, mut notes: Vec<VersionNotes>) -> UpdateAnswer {
    if let Some(offer) = &answer.offer {
        notes.retain(|n| !is_newer(&n.version, &offer.version));
        answer.notes = notes;
    }
    answer
}

/// Lists what a Latest Build offer changes since the running build `own`, above the notes the answer has by now. What
/// those notes already tell isn't listed.
pub(crate) fn with_changes(mut answer: UpdateAnswer, changes: Option<&Changes>, own: u32) -> UpdateAnswer {
    let Some((offer, build, changes)) = answer
        .offer
        .as_ref()
        .and_then(|o| Some((o, o.build.as_ref()?, changes?)))
    else {
        return answer;
    };
    let told = answer.notes.iter().any(|n| n.version == offer.version);
    let from = if told { own.max(changes.released) } else { own };
    let mut blocks: Vec<NoteBlock> = changes
        .list
        .iter()
        .filter(|c| from < c.number && c.number <= build.number)
        .filter_map(|c| title_block(&c.title))
        .collect();
    let whole = from >= changes.since && blocks.len() <= MAX_CHANGES;
    blocks.truncate(MAX_CHANGES);
    let count = u32::try_from(blocks.len()).ok();
    if !whole {
        let older = saganak_i18n::texts().get("update_older_changes", &[]);
        blocks.push(NoteBlock::link(older, &offer.page));
    }
    let version = build.commit.get(..7).unwrap_or(&build.commit).to_owned();
    answer.changes = count.filter(|_| whole && answer.notes.is_empty());
    if !blocks.is_empty() {
        answer.notes.insert(0, VersionNotes { version, blocks });
    }
    answer
}

/// Parts a result from what came along with it.
pub(crate) fn parted<A, B: Default, E>(result: Result<(A, B), E>) -> (Result<A, E>, B) {
    match result {
        Ok((a, b)) => (Ok(a), b),
        Err(e) => (Err(e), B::default()),
    }
}

/// The newest browser extension release (`ext-v…` tags) and its files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionRelease {
    pub version: String,
    pub page: String,
    /// The signed Firefox add-on.
    pub xpi_url: Option<String>,
    /// The Chromium build, to load unpacked.
    pub chromium_url: Option<String>,
}

pub fn newest_extension(json: &str) -> Option<ExtensionRelease> {
    let releases: Vec<GhRelease> = serde_json::from_str(json).ok()?;
    releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let version = r.tag_name.strip_prefix("ext-v")?.to_owned();
            parts(&version)?;
            let url = |ends: &str| {
                r.assets
                    .iter()
                    .find(|a| a.name.to_lowercase().ends_with(ends))
                    .map(|a| a.browser_download_url.clone())
            };
            Some(ExtensionRelease {
                xpi_url: url(".xpi"),
                chromium_url: r
                    .assets
                    .iter()
                    .find(|a| {
                        let n = a.name.to_lowercase();
                        n.contains("chromium")
                            && std::path::Path::new(&n)
                                .extension()
                                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
                    })
                    .map(|a| a.browser_download_url.clone()),
                page: r.html_url.unwrap_or_default(),
                version,
            })
        })
        .max_by_key(|r| parts(&r.version))
}

/// How release file names end, and the processor each ending is for, by its Android name.
const ABIS: [(&str, &str); 8] = [
    ("arm64-v8a", "arm64-v8a"),
    ("arm64", "arm64-v8a"),
    ("aarch64", "arm64-v8a"),
    ("armeabi-v7a", "armeabi-v7a"),
    ("armv7", "armeabi-v7a"),
    ("x86_64", "x86_64"),
    ("x86", "x86"),
    ("i686", "x86"),
];

/// The processor this program was built for, by its Android name.
fn own_abi() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "aarch64" => Some("arm64-v8a"),
        "arm" => Some("armeabi-v7a"),
        "x86_64" => Some("x86_64"),
        "x86" => Some("x86"),
        _ => None,
    }
}

fn abi_of(name: &str) -> Option<&'static str> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    ABIS.into_iter()
        .find(|(ending, _)| stem.ends_with(&format!("-{ending}")))
        .map(|(_, abi)| abi)
}

/// The installer to download: one built for this device's ABI, else one for every ABI.
fn pick_asset(assets: Vec<GhAsset>, extension: &str) -> Option<GhAsset> {
    pick_for(assets, extension, own_abi())
}

fn pick_for(assets: Vec<GhAsset>, extension: &str, abi: Option<&str>) -> Option<GhAsset> {
    let mut matching: Vec<GhAsset> = assets
        .into_iter()
        .filter(|a| a.name.to_lowercase().ends_with(extension))
        .collect();
    let at = matching
        .iter()
        .position(|a| abi.is_some() && abi_of(&a.name) == abi)
        .or_else(|| matching.iter().position(|a| abi_of(&a.name).is_none()))?;
    Some(matching.swap_remove(at))
}

/// Where an installer is saved: a plain file name in `dir`.
pub fn installer_path(dir: &Path, release: &Release) -> PathBuf {
    let name: String = release
        .asset_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    dir.join(name)
}

/// Removes the installers left in `dir` by earlier updates.
pub fn clear_old_installers(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with("Saganak-") && entry.path().is_file() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[
        {"tag_name":"ext-v0.2.9","assets":[{"name":"saganak-0.2.9.xpi","browser_download_url":"x"}]},
        {"tag_name":"v0.6.0-beta","prerelease":true,"assets":[{"name":"Saganak-Setup-0.6.0.exe","browser_download_url":"b"}]},
        {"tag_name":"v0.5.1","body":"Fixes","html_url":"https://github.com/r/v0.5.1","assets":[
            {"name":"Saganak-Setup-0.5.1.exe","browser_download_url":"https://dl/setup","size":42},
            {"name":"Saganak-0.5.1.apk","browser_download_url":"https://dl/apk","size":30}]},
        {"tag_name":"v0.5.0","assets":[{"name":"Saganak-Setup-0.5.0.exe","browser_download_url":"old"}]}
    ]"#;

    #[test]
    fn picks_the_newest_app_release_with_an_installer() {
        let r = newest(SAMPLE, "0.5.0", ".exe").unwrap();
        assert_eq!(r.version, "0.5.1");
        assert_eq!(r.asset_url, "https://dl/setup");
        assert_eq!(newest(SAMPLE, "0.5.0", ".apk").unwrap().asset_url, "https://dl/apk");
        assert!(newest(SAMPLE, "0.5.1", ".exe").is_none());
        assert!(newest("not json", "0.5.0", ".exe").is_none());
    }

    fn versions(notes: &[VersionNotes]) -> Vec<&str> {
        notes.iter().map(|n| n.version.as_str()).collect()
    }

    const NOTES: &str = r#"[
        {"tag_name":"v0.8.1","body":"Fixes"},
        {"tag_name":"ext-v0.9.9","body":"Extension"},
        {"tag_name":"v0.10.0","body":"**New**\n- Ten"},
        {"tag_name":"v0.11.0-beta","prerelease":true,"body":"Beta"},
        {"tag_name":"v0.9.1","body":" "},
        {"tag_name":"v0.9.2","body":null,"html_url":null,"assets":[
            {"name":"Saganak-Setup-0.9.2.exe","browser_download_url":"m"}]},
        {"tag_name":"v0.9.0","body":"Nine"},
        {"tag_name":"v0.8.0","body":"Installed"}
    ]"#;

    #[test]
    fn reads_the_notes_of_every_newer_release() {
        let notes = newer_notes(NOTES, "0.8.0");
        assert_eq!(versions(&notes), ["0.10.0", "0.9.0", "0.8.1"]);
        assert_eq!(notes[0].blocks, read_notes("**New**\n- Ten"));
        assert_eq!(versions(&newer_notes(NOTES, "0.9.0")), ["0.10.0"]);
        assert_eq!(versions(&newer_notes("not json", "0.8.0")), [""; 0]);
    }

    #[test]
    fn a_release_without_notes_or_a_page_is_offered() {
        let r = newest(NOTES, "0.8.0", ".exe").unwrap();
        assert_eq!((r.version.as_str(), r.page.as_str()), ("0.9.2", ""));
    }

    #[test]
    fn long_notes_leave_out_the_oldest() {
        let body = "- x\\n".repeat(300);
        let json: Vec<String> = (1..=12)
            .map(|n| format!(r#"{{"tag_name":"v0.{n}.0","body":"{body}"}}"#))
            .collect();
        let notes = newer_notes(&format!("[{}]", json.join(",")), "0.0.1");
        assert_eq!(versions(&notes), ["0.12.0", "0.11.0"]);
        assert_eq!([notes[0].blocks.len(), notes[1].blocks.len()], [300, 101]);
        let short = newer_notes(&format!("[{}]", json.join(",")).replace(&body, "x"), "0.0.1");
        assert_eq!(short.len(), 10);
        assert_eq!(short[9].version, "0.3.0");
    }

    #[test]
    fn the_notes_stop_at_the_offer() {
        let answer = |offer: Option<Release>| UpdateAnswer {
            offer,
            ..UpdateAnswer::default()
        };
        let notes = newer_notes(NOTES, "0.8.0");
        let offered = with_notes(answer(Some(release("0.9.2"))), notes.clone());
        assert_eq!(versions(&offered.notes), ["0.9.0", "0.8.1"]);
        assert_eq!(with_notes(answer(None), notes), UpdateAnswer::default());
    }

    #[test]
    fn picks_the_installer_for_the_devices_abi() {
        let assets = || {
            serde_json::from_str::<Vec<GhAsset>>(
                r#"[
                {"name":"Saganak-0.5.1-arm64-v8a.apk","browser_download_url":"arm64"},
                {"name":"Saganak-0.5.1-armeabi-v7a.apk","browser_download_url":"armv7"},
                {"name":"Saganak-0.5.1-x86_64.apk","browser_download_url":"x64"},
                {"name":"Saganak-0.5.1.apk","browser_download_url":"all"},
                {"name":"Saganak-Setup-0.5.1.exe","browser_download_url":"setup"}]"#,
            )
            .unwrap()
        };
        let url = |abi| pick_for(assets(), ".apk", abi).unwrap().browser_download_url;
        assert_eq!(url(Some("armeabi-v7a")), "armv7");
        assert_eq!(url(Some("x86_64")), "x64");
        assert_eq!(url(Some("x86")), "all");
        assert_eq!(url(None), "all");
        assert_eq!(
            pick_for(assets(), ".exe", Some("x86_64")).unwrap().browser_download_url,
            "setup"
        );
        let only_split = serde_json::from_str::<Vec<GhAsset>>(
            r#"[{"name":"Saganak-0.5.1-arm64-v8a.apk","browser_download_url":"arm64"}]"#,
        )
        .unwrap();
        assert!(pick_for(only_split, ".apk", Some("x86_64")).is_none());
    }

    #[test]
    fn picks_the_installer_by_the_short_abi_names() {
        let picked = [
            Some("arm64-v8a"),
            Some("armeabi-v7a"),
            Some("x86_64"),
            Some("x86"),
            None,
        ]
        .map(|abi| {
            let assets = serde_json::from_str::<Vec<GhAsset>>(
                r#"[
                {"name":"Saganak-0.8.0-arm64.apk","browser_download_url":"arm64"},
                {"name":"Saganak-0.8.0-armv7.apk","browser_download_url":"armv7"},
                {"name":"Saganak-0.8.0-x86_64.apk","browser_download_url":"x64"},
                {"name":"Saganak-0.8.0.apk","browser_download_url":"all"}]"#,
            )
            .unwrap();
            pick_for(assets, ".apk", abi).unwrap().browser_download_url
        });
        assert_eq!(picked, ["arm64", "armv7", "x64", "all", "all"]);
    }

    #[test]
    fn each_processor_gets_its_own_installer() {
        let names = [
            "Saganak-0.9.0-aarch64.AppImage",
            "Saganak-Setup-0.9.0-arm64.exe",
            "Saganak-0.9.0-armv7.AppImage",
            "Saganak-0.9.0-i686.AppImage",
            "Saganak-Setup-0.9.0-x86.exe",
            "Saganak-0.9.0-x86_64.AppImage",
            "Saganak-Setup-0.9.0-x86_64.exe",
            "Saganak-0.9.0.dmg",
        ];
        let assets = || {
            names.map(|name| GhAsset {
                name: name.into(),
                browser_download_url: String::new(),
                size: 1,
                digest: None,
            })
        };
        let page = "https://github.com/r/releases/tag/v0.9.0";
        for (extension, abi, name) in [
            (".exe", "x86_64", Some("Saganak-Setup-0.9.0-x86_64.exe")),
            (".exe", "arm64-v8a", Some("Saganak-Setup-0.9.0-arm64.exe")),
            (".exe", "x86", Some("Saganak-Setup-0.9.0-x86.exe")),
            (".exe", "armeabi-v7a", None),
            (".appimage", "x86_64", Some("Saganak-0.9.0-x86_64.AppImage")),
            (".appimage", "arm64-v8a", Some("Saganak-0.9.0-aarch64.AppImage")),
            (".appimage", "x86", Some("Saganak-0.9.0-i686.AppImage")),
            (".appimage", "armeabi-v7a", Some("Saganak-0.9.0-armv7.AppImage")),
            (".dmg", "arm64-v8a", Some("Saganak-0.9.0.dmg")),
            (".dmg", "x86_64", Some("Saganak-0.9.0.dmg")),
        ] {
            let listed = pick_for(assets().into(), extension, Some(abi)).map(|a| a.name);
            let by_page = match from_page_for(page, "0.8.0", extension, Some(abi)) {
                Some(Latest::Offer(r)) => Some(r.asset_name),
                _ => None,
            };
            assert_eq!(
                (listed.as_deref(), by_page.as_deref()),
                (name, name),
                "{extension} on {abi}"
            );
        }
    }

    #[test]
    fn reads_the_newest_release_from_its_pages_address() {
        let read = |page: &str| from_page_for(page, "0.8.0", ".apk", Some("x86_64"));
        let Some(Latest::Offer(r)) = read("https://github.com/r/releases/tag/v0.9.0") else {
            panic!("an offer")
        };
        assert_eq!(
            (r.version.as_str(), r.asset_url.as_str()),
            (
                "0.9.0",
                "https://github.com/r/releases/download/v0.9.0/Saganak-0.9.0.apk"
            )
        );
        assert_eq!(
            [
                "https://github.com/r/releases/tag/v0.8.0",
                "https://github.com/r/releases/tag/ext-v0.9.0",
                "https://github.com/r/releases",
            ]
            .map(read),
            [Some(Latest::Current), None, None]
        );
    }

    #[test]
    fn reads_the_installers_sum() {
        let hex = "0123456789abcdef".repeat(4);
        let sum = |digest: &str| {
            let json = format!(
                r#"[{{"tag_name":"v0.9.0","assets":[{{"name":"Saganak-Setup-0.9.0.exe","browser_download_url":"m","digest":{digest}}}]}}]"#
            );
            newest(&json, "0.8.0", ".exe").unwrap().sha256
        };
        let sums = [
            sum(&format!(r#""sha256:{hex}""#)),
            sum(&format!(r#""sha256:{}""#, hex.to_uppercase())),
            sum(&format!(r#""sha512:{hex}""#)),
            sum(&format!(r#""{hex}""#)),
            sum(r#""sha256:0123""#),
            sum(r#""""#),
            sum("null"),
        ];
        let known = Some(hex);
        assert_eq!(sums, [known.clone(), known, None, None, None, None, None]);
        assert_eq!(newest(SAMPLE, "0.5.0", ".exe").unwrap().sha256, None);
    }

    #[test]
    fn picks_the_newest_extension_release() {
        let json = r#"[
            {"tag_name":"ext-v0.9.0","assets":[{"name":"saganak-0.9.0.xpi","browser_download_url":"x9"}]},
            {"tag_name":"ext-v0.10.0","html_url":"https://p","assets":[
                {"name":"saganak-0.10.0.xpi","browser_download_url":"x10"},
                {"name":"saganak-chromium-0.10.0.zip","browser_download_url":"c10"}]},
            {"tag_name":"v0.11.0","assets":[{"name":"Saganak-Setup-0.11.0.exe","browser_download_url":"m"}]}
        ]"#;
        let r = newest_extension(json).unwrap();
        assert_eq!(r.version, "0.10.0");
        assert_eq!(
            (r.xpi_url.as_deref(), r.chromium_url.as_deref()),
            (Some("x10"), Some("c10"))
        );
        assert_eq!(newest_extension("[]"), None);
    }

    const FOLDER: &str = "https://dl/latest-build";

    fn commit() -> String {
        "0123456789".repeat(4)
    }

    /// A description of build `number` after `version`, with an installer called `name` for `arch`.
    fn manifest(version: &str, number: u32, name: &str, arch: &str) -> String {
        let (commit, sum) = (commit(), "ab".repeat(32));
        format!(
            r#"{{"format":1,"version":"{version}","number":{number},"commit":"{commit}","files":[
            {{"name":"{name}","arch":"{arch}","size":42,"sha256":"{sum}"}}]}}"#
        )
    }

    fn read(json: &str) -> Option<Latest> {
        read_latest_for(json, (100, "v0.8.0"), (".exe", Some("x86_64")), FOLDER)
    }

    fn release(version: &str) -> Release {
        let json = format!(
            r#"[{{"tag_name":"v{version}","assets":[{{"name":"Saganak-Setup-{version}.exe","browser_download_url":"m"}}]}}]"#
        );
        newest(&json, "0.0.1", ".exe").unwrap()
    }

    /// "build 110", "0.9.0", or "nothing".
    fn told(offer: Option<Release>) -> String {
        offer.map_or_else(
            || "nothing".into(),
            |r| r.build.map_or(r.version, |b| format!("build {}", b.number)),
        )
    }

    #[test]
    fn describes_the_latest_build() {
        let Some(Latest::Offer(r)) = read(&manifest("0.8.0", 110, "Saganak-Setup-dev-0123456.exe", "x86_64")) else {
            panic!("an offer");
        };
        assert_eq!(
            r,
            Release {
                version: "0.8.0".into(),
                page: format!("https://github.com/bilektugrul/Saganak/compare/v0.8.0...{}", commit()),
                asset_name: "Saganak-Setup-dev-0123456.exe".into(),
                asset_url: "https://dl/latest-build/Saganak-Setup-dev-0123456.exe".into(),
                size: 42,
                sha256: Some("ab".repeat(32)),
                build: Some(UpdateBuild {
                    number: 110,
                    commit: commit(),
                }),
            }
        );
    }

    #[test]
    fn offers_the_newer_of_a_release_and_the_latest_build() {
        // The running build is number 100.
        let cases = [
            ("a newer build", None, ("0.9.0", 110), "build 110"),
            ("a release after an old build", Some("0.9.0"), ("0.8.0", 90), "0.9.0"),
            ("an older build", None, ("0.8.0", 90), "nothing"),
            ("the same number", None, ("0.8.0", 100), "nothing"),
            ("a release after a newer build", Some("0.9.0"), ("0.8.0", 110), "0.9.0"),
            ("a build after the release", Some("0.9.0"), ("0.9.0", 120), "build 120"),
        ];
        let mut wrong = Vec::new();
        for (what, released, (version, number), expected) in cases {
            let latest = read(&manifest(version, number, "a.exe", "x86_64")).unwrap();
            let got = told(merge::<()>(Ok(released.map(release)), Ok(latest)).unwrap().offer);
            if got != expected {
                wrong.push(format!("{what}: {got} instead of {expected}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn one_place_that_cant_be_read_hides_no_offer() {
        let build = || Latest::Offer(release("0.8.0"));
        let offer = |version: &str| {
            Ok(UpdateAnswer {
                offer: Some(release(version)),
                ..UpdateAnswer::default()
            })
        };
        let nothing = |note| {
            Ok(UpdateAnswer {
                note,
                ..UpdateAnswer::default()
            })
        };
        let got = [
            merge(Err("releases"), Ok(build())),
            merge(Err("releases"), Ok(Latest::Missing)),
            merge(Err("releases"), Err("build")),
            merge(Ok(Some(release("0.9.0"))), Err("build")),
            merge(Ok(None), Err("build")),
            merge(Ok(None), Ok(Latest::Current)),
            merge(Ok(None), Ok(Latest::Missing)),
        ];
        let expected = [
            offer("0.8.0"),
            Err("releases"),
            Err("releases"),
            offer("0.9.0"),
            Err("build"),
            nothing(None),
            nothing(Some(UpdateNote::NoBuild)),
        ];
        assert_eq!(got, expected);
    }

    fn changes(since: u32, released: u32, numbers: impl IntoIterator<Item = u32>) -> Changes {
        let list = numbers.into_iter().map(|number| Change {
            number,
            title: format!("Change {number}"),
        });
        Changes {
            since,
            released,
            list: list.collect(),
        }
    }

    #[test]
    fn a_build_lists_what_it_changes() {
        // Build 110 is offered, and the running one is number 100.
        let list = || (90..=112).rev();
        let numbers = |numbers: std::ops::RangeInclusive<u32>| -> Vec<String> {
            numbers.rev().map(|n| format!("Change {n}")).collect()
        };
        let older = saganak_i18n::texts().get("update_older_changes", &[]);
        let cut = |mut lines: Vec<String>| {
            lines.push(older.clone());
            lines
        };
        let cases = [
            (
                "all of them",
                changes(0, 95, list()),
                false,
                numbers(101..=110),
                Some(10),
            ),
            (
                "up to the running build",
                changes(100, 95, list()),
                false,
                numbers(101..=110),
                Some(10),
            ),
            (
                "a list that ends early",
                changes(105, 95, (106..=110).rev()),
                false,
                cut(numbers(106..=110)),
                None,
            ),
            (
                "nothing for this system",
                changes(0, 95, [100, 99]),
                false,
                Vec::new(),
                Some(0),
            ),
            (
                "a release in between",
                changes(0, 105, list()),
                true,
                numbers(106..=110),
                None,
            ),
            (
                "the list ends at that release",
                changes(105, 105, list()),
                true,
                numbers(106..=110),
                None,
            ),
            (
                "that release without notes",
                changes(0, 105, list()),
                false,
                numbers(101..=110),
                Some(10),
            ),
        ];
        for (what, changes, told, lines, count) in cases {
            let Some(Latest::Offer(offer)) = read(&manifest("0.9.0", 110, "a.exe", "x86_64")) else {
                panic!("an offer");
            };
            let nine = VersionNotes {
                version: "0.9.0".into(),
                blocks: read_notes("Nine"),
            };
            let answer = UpdateAnswer {
                offer: Some(offer),
                notes: if told { vec![nine] } else { Vec::new() },
                ..UpdateAnswer::default()
            };
            let answer = with_changes(answer, Some(&changes), 100);
            assert_eq!(answer.changes, count, "{what}");
            let mut expected = Vec::new();
            if !lines.is_empty() {
                expected.push("0123456");
            }
            if told {
                expected.push("0.9.0");
            }
            assert_eq!(versions(&answer.notes), expected, "{what}");
            let blocks = answer
                .notes
                .iter()
                .filter(|n| n.version == "0123456")
                .flat_map(|n| &n.blocks);
            let got: Vec<String> = blocks.map(|b| b.runs[0].text.clone()).collect();
            assert_eq!(got, lines, "{what}");
        }
    }

    #[test]
    fn older_changes_lead_to_the_page() {
        let offer = |build| UpdateAnswer {
            offer: Some(Release {
                page: "https://p".into(),
                build,
                ..release("0.9.0")
            }),
            ..UpdateAnswer::default()
        };
        let build = |number| {
            Some(UpdateBuild {
                number,
                commit: commit(),
            })
        };
        let many = changes(0, 0, (1..=300).rev());
        let answer = with_changes(offer(build(300)), Some(&many), 1);
        let blocks = &answer.notes[0].blocks;
        assert_eq!((answer.changes, blocks.len()), (None, 201));
        assert_eq!(blocks[200].runs[0].link.as_deref(), Some("https://p"));
        assert_eq!(with_changes(offer(build(300)), None, 1), offer(build(300)));
        assert_eq!(with_changes(offer(None), Some(&many), 1), offer(None));
    }

    #[test]
    fn a_strange_list_of_changes_hides_no_offer() {
        let good = manifest("0.8.0", 110, "a.exe", "x86_64");
        let with = |list: &str| good.replacen('{', &format!(r#"{{"changes":{list},"#), 1);
        let strange = [
            "5",
            "null",
            "{}",
            "[]",
            r#"{"list":[{"number":"x"}]}"#,
            r#"{"since":-1,"list":[]}"#,
        ]
        .map(with);
        for json in strange.iter().chain([&good]) {
            assert!(read_changes(json).is_none(), "{json}");
            assert_eq!(read(json), read(&good), "{json}");
        }
        let listed = with(r#"{"since":3,"released":4,"list":[{"number":5,"title":"Fix it"}]}"#);
        let read_as = read_changes(&listed).unwrap();
        assert_eq!((read_as.since, read_as.released), (3, 4));
        assert_eq!((read_as.list[0].number, read_as.list[0].title.as_str()), (5, "Fix it"));
        assert_eq!(read(&listed), read(&good));
    }

    #[test]
    fn a_strange_description_offers_nothing() {
        let good = manifest("0.8.0", 110, "a.exe", "x86_64");
        let changed = |from: &str, to: &str| {
            let json = good.replace(from, to);
            assert_ne!(json, good, "{from} is in the description");
            (to.to_owned(), read(&json))
        };
        let mut read_as = vec![("nonsense".to_owned(), read("nonsense"))];
        read_as.extend([
            changed(r#""format":1"#, r#""format":2"#),
            changed(r#""version":"0.8.0""#, r#""version":"new""#),
            changed(&commit(), "0123456"),
            changed(r#""size":42"#, r#""size":0"#),
            changed(&"ab".repeat(32), "abab"),
            changed(&"ab".repeat(32), &"AB".repeat(32)),
        ]);
        let names = [
            "",
            "../x.exe",
            "a/b.exe",
            r"a\\b.exe",
            "http://a/b.exe",
            "..exe",
            ".exe",
            "a b.exe",
        ];
        read_as.extend(names.map(|name| changed(r#""name":"a.exe""#, &format!(r#""name":"{name}""#))));
        read_as.retain(|(_, latest)| latest.is_some());
        assert!(read_as.is_empty(), "these were read: {read_as:#?}");
    }

    #[test]
    fn a_build_is_for_its_own_devices() {
        let build = |name: &str, arch: &str| read(&manifest("0.8.0", 110, name, arch));
        let offered = |latest: Option<Latest>| matches!(latest, Some(Latest::Offer(_)));
        assert_eq!(build("a.exe", "arm64-v8a"), Some(Latest::Missing));
        assert_eq!(build("a.tar.gz", "x86_64"), Some(Latest::Missing));
        assert!(offered(build("a.exe", "universal")));
        assert!(offered(build("A.EXE", "x86_64")));
        let names = [".exe", ".appimage", ".dmg", ".apk", ".zip"].map(manifest_name);
        assert_eq!(
            names,
            [
                Some("windows.json"),
                Some("linux.json"),
                Some("macos.json"),
                Some("android.json"),
                None
            ]
        );
    }

    #[test]
    fn the_latest_build_is_no_release() {
        let json = r#"[{"tag_name":"latest-build","prerelease":true,"assets":[
            {"name":"Saganak-Setup-dev-0123456.exe","browser_download_url":"m"}]}]"#;
        assert_eq!(newest(json, "0.8.0", ".exe"), None);
        assert_eq!(newest(&json.replace("true", "false"), "0.8.0", ".exe"), None);
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.9.0"));
        assert!(!is_newer("0.5.0", "0.5.0"));
        assert!(!is_newer("junk", "0.5.0"));
    }
}
