# Sağanak

A multi-connection download manager for Windows and Android, with browser extensions for Firefox, Chrome, Edge
and Brave. It splits files into segments and downloads them over many connections at once, picks up where it left
off after anything short of a deleted file, downloads HLS and DASH streams, and tells you plainly what went wrong
when something does.

The core is written in Rust and shared by both apps: the Windows app draws its interface with Slint, the Android
app keeps a native Jetpack Compose interface and calls the same core through UniFFI.

[Download the latest release](https://github.com/bilektugrul/Saganak/releases/latest)

## Contents

- [Features](#features)
- [Browser extensions](#browser-extensions)
- [Requirements](#requirements)
- [Installing](#installing)
- [Where things are kept](#where-things-are-kept)
- [Building](#building)
- [Layout](#layout)
- [Design](#design)
- [Testing](#testing)
- [Translations](#translations)
- [License](#license)

## Features

### Downloading

- **Many connections per file.** The file is split into segments. A connection that finishes takes over an
  unowned segment, then the part of a neighbour that hasn't started yet, and only then splits the largest remaining
  segment in two, so the last bytes arrive as fast as the first.
- **Resume after anything.** Pausing, a dropped network, closing the app or restarting the computer or phone
  doesn't restart a download. `ETag`, `Last-Modified` and the size tell whether the file on the server changed;
  if it did, the download starts over instead of mixing two files.
- **Respecting servers.** The number of connections a server accepts is learned per host, `429` and `503` answers
  wait as long as `Retry-After` asks, and servers that refuse range requests fall back to a single stream. Each
  download's segment table shows what every connection is doing and why a segment is waiting.
- **Sources.** A file can have other addresses (mirrors). Segments are taken from all of them once each is
  confirmed to serve the same bytes, and a source that starts refusing is set aside.
- **Expired links.** When a link stops working, a fresh link to the same file (pasted or sent from the browser) is
  recognised and the download continues from where it stopped.
- **Connecting like a browser.** When a server turns the client away (a bot check, `403`, a closed connection),
  the request is repeated with the TLS and HTTP/2 handshake of Chrome, Edge or Firefox, matching the browser
  identity in use.
- **Referrers.** A link that only works with its own site as the referrer is retried that way by itself.
- **Bot checks.** Links that need a Cloudflare check open in the browser (an in-app browser on Android); once the
  check passes, its cookies come back and the download continues.
- **Share links.** Share and preview links of Google Drive, Dropbox, GitHub, GitLab, Pixeldrain and OneDrive are
  turned into the file's own address.
- **FTP and compression.** `ftp://` links download over several connections and resume like HTTP ones; files a
  server sends compressed (gzip, deflate, Brotli, Zstd) are unpacked as they arrive.
- **Inside a ZIP.** A ZIP on a server that serves ranges can be opened before downloading: its file list is read
  from the end of the archive, and only the picked files are fetched, unpacked and checked.
- **Connection check.** When a server can't be reached, the name lookup, the connection and the request are tried
  one by one, and the step that fails says what to do (DNS-over-HTTPS, the proxy, the clock, an expired link …).

### Streams

- **HLS and DASH** without DRM: a choice of quality, audio tracks and subtitles, with sizes estimated before
  downloading.
- **Merging.** Separate video, audio and subtitle tracks are joined into one MP4 with ffmpeg; the Android app ships
  its own remux-only ffmpeg build. An option moves the MP4 index to the front so the file plays over the web
  before it has fully loaded.
- **Stream manager.** Every segment's state and the server it came from, retrying failed segments or merging with
  what arrived; a sources view shows each server's share, refusals and learned limits.
- **Output.** Another container (MP4, MKV) or audio only (MP3, M4A, Opus, FLAC), only a part of the video (a quick
  or an exact cut), subtitles embedded, chapters and the cover picture.
- **Live broadcasts.** A live HLS stream is recorded from a few segments behind live until it ends, a time limit is
  reached or "Stop recording" is pressed; what was recorded is kept.
- **Download from a page.** A page address finds the videos on it; the browser extension opens the same window with
  what it found on the page.
- **Video sites (yt-dlp).** YouTube and the other sites yt-dlp knows are read with it: a list of qualities with sizes,
  subtitles, chapters and SponsorBlock. yt-dlp is downloaded and kept up to date by the app, from the release channel
  picked in the settings (stable, nightly or master), and can be pinned to a version.
- **Playlists and channels.** A list is read entry by entry and shown in pages of 50 as soon as the first videos
  arrive: search, a "this page" box, picking by number ("1-20, 45, 60-"), hiding unavailable videos and adding them
  while the rest is still being read. The first 1,000 videos are read at once, "Load more" reads the next ones; each
  picked video becomes its own download, named by a template such as `{number} - {title}`.

### Organising

- **Queues.** A main queue plus named queues, each with its own limit of downloads at a time and a pause switch.
- **When everything finishes** the Windows app can quit, sleep, hibernate or shut the computer down, after a
  30-second countdown that can be cancelled.
- **Scheduling, retries and limits.** Start at a set time, retry automatically, limit speed per download or overall.
- **Site rules.** Per site, subdomains included: connections, speed limit, browser identity, referrer, folder and
  browser-like connections.
- **Folders.** Category subfolders (video, music, documents …), an optional folder per download named after the
  file, any folder on the computer, or on Android the system folder picker or a hidden vault.
- **Moved files.** A finished download whose file was moved or deleted says so on its card and in its details, and
  offers to locate the file or download it again.
- **Checksums.** MD5, SHA-1, SHA-256 and SHA-512, given when adding or checked afterwards.

### Network

- **Connection rules.** Wait on metered connections, or allow only wired, Wi-Fi or mobile connections.
- **Proxy.** The system's settings (on Windows including automatic detection and PAC scripts), none, a manual
  HTTP, HTTPS or SOCKS5 proxy with a password, or a PAC script.
- **DNS.** The system first with DNS-over-HTTPS (Cloudflare, Google) when it can't find a host, DNS-over-HTTPS
  first, or the system only.
- **Adapter.** On Windows, downloads can be bound to one network adapter, a VPN's for example.
- **HTTP/2** on or off, and a list of browser identities (User-Agent) to choose from.

### The apps

- **Windows.** Tray icon, notifications, progress on the taskbar button, one running copy, starting with Windows,
  deleting to the Recycle Bin, a banner for copied links, right-click menus and drag and drop.
- **Android.** A foreground service keeps downloads going in the background; notifications with actions, sharing
  links from any app, and the storage permissions it needs, asked for when needed.
- **Adding.** Clipboard detection, batches and patterns like `img[001-120].jpg`, custom headers, cookies, Basic
  authentication and a browser identity per download.
- **Link collector.** Lists every file a page links to by type (video, music, documents, archives, programs,
  pictures), with a filter; the picked ones open in the add window together.
- **Remote control.** A page served on the local network lists the downloads, pauses, resumes and removes them and
  takes new links, from a phone or another computer, behind a pairing code. Programs can use the same address as an
  HTTP API (`GET /downloads`, `POST /control`, `POST /add`).
- **Command line (Windows).** `saganak list`, `saganak pause <ids | all>`, `resume`, `retry`, `remove` and
  `saganak add <links>` talk to the running app.
- **Statistics.** Amount and speed for today, yesterday, the last 7 and 30 days, 12 months, all time or any picked
  day, by site and by category, with records.
- **Log.** Each download's events, filterable and shareable; failed requests are logged with the headers sent.
- **Backup.** Settings and the download list export to one file and import on another install.
- **Updates.** New releases are found on GitHub and installed from the app (the MSI on Windows, the APK on Android).
- **Look.** Material 3, System / Light / Dark / AMOLED themes, accent colours, two list densities with chosen
  columns, an interface size, a preview of finished pictures, a small always-on-top window with the total speed
  (Windows), English and Turkish.

## Browser extensions

The extension finds the videos, audio, images, streams and files on a page, lists and filters them, and sends the
picked ones to Sağanak with the page address, cookies and browser identity. It can take over the browser's own
downloads, put a "Download with Sağanak" button over media with a menu of qualities, audio tracks and subtitles,
scan linked pages, and send a pasted link with the browser's cookies for it. If the app is closed it is started;
if it isn't installed, the browser downloads the files itself.

More in [browser/README.md](browser/README.md).

- **Firefox:** [browser/firefox](browser/firefox/README.md). Signed by Mozilla and updated from this repository's
  releases.
- **Chrome, Edge and Brave:** [browser/chromium](browser/chromium/README.md), built from the Firefox extension.

The Windows app registers itself as the native messaging host for every one of these browsers each time it starts.
It finds the browsers installed on the computer and, while none has the extension, offers to add it at start;
Settings → Browser extension shows each browser's state and installs, updates or repairs it.
On Android, the extension in Firefox for Android sends links to the app on the same phone through its link
receiver.

## Requirements

- Windows 10 or later (x64).
- Android 8.0 (API 26) or later (arm64-v8a, armeabi-v7a, x86_64).

## Installing

- **Windows:** run `Saganak-<version>.msi` from the [releases](https://github.com/bilektugrul/Saganak/releases).
  Later versions are offered in the app.
- **Android:** install `Saganak-<version>.apk` from the releases; Android asks once to allow installs from this
  source.
- **Extensions:** see [Browser extensions](#browser-extensions).

## Where things are kept

| | Windows | Android |
|---|---|---|
| Settings, downloads, log, statistics | `%APPDATA%\Saganak\saganak.db` (SQLite) | the app's private storage |
| Downloads | `Downloads\Sağanak`, or the folder chosen in settings | `Download/Sağanak`, a picked folder or the vault |
| Native messaging host manifests | `%APPDATA%\Saganak\native-host*.json` | — |

`SAGANAK_DATA` points the Windows app at another data folder, so a test copy keeps its own downloads and
settings. Settings and statistics from Sağanak 0.4.0 are kept.

## Building

### Rust core and the Windows app

Needs the Rust toolchain pinned in `rust-toolchain.toml` (MSVC on Windows). Browser-like connections build
BoringSSL, which needs CMake and `libclang`; set `LIBCLANG_PATH` if it isn't found.

```sh
cargo build -p saganak-desktop --profile quick   # fast optimised build: target/quick/saganak.exe
cargo build -p saganak-desktop --release         # release build with full LTO: target/release/saganak.exe
cargo run -p saganak-desktop                     # debug build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

`saganak-nmhost.exe` must sit next to `saganak.exe` for the browser extensions to reach the app. ffmpeg is looked
for at `SAGANAK_FFMPEG`, then on `PATH`.

### Android app

Needs JDK 17 or later, the Android SDK (`sdk.dir` in `android/local.properties`), the NDK and `cargo-ndk`. Gradle
builds the Rust core for the three ABIs and generates the Kotlin bindings itself. Run it from `android/`:

```sh
cd android
./gradlew :app:assembleDebug
./gradlew :app:assembleRelease -Psaganak.release   # fully optimised core, for releases
```

Without `-Psaganak.release` the core is built with the quicker `android-quick` profile.

### Extensions

```sh
node browser/build.mjs all --zip        # browser/dist/firefox, browser/dist/chromium and a .zip of each
node browser/release.mjs <version>      # signs and releases the Firefox extension
```

### Third-party list

`python scripts/third_party.py` regenerates the list of libraries and licenses shown under About.

## Layout

| Path | What's there |
|---|---|
| `crates/saganak-domain` | Plain data and rules: downloads, settings, site rules, queues, file names, statistics. No I/O. |
| `crates/saganak-net` | HTTP and FTP: the client (plain and browser-like), proxies, DNS with DNS-over-HTTPS, error kinds, the link probe, site handlers, ZIP listing and the connection check. |
| `crates/saganak-engine` | One file over many connections: segments, work stealing, sources, sparse files, throttling. |
| `crates/saganak-stream` | HLS and DASH: playlists, track choice and downloading segments. |
| `crates/saganak-ytdlp` | yt-dlp: finding and updating it, reading video pages and playlists (the latter line by line), formats, subtitles and chapters. |
| `crates/saganak-helpers` | Running helper programs (yt-dlp, ffmpeg) with time limits, a job that ends them with the app, and their output line by line. |
| `crates/saganak-media` | Merging tracks with ffmpeg, and moving an MP4's index to the front. |
| `crates/saganak-store` | Everything kept between runs, in one SQLite file with migrations. |
| `crates/saganak-service` | The download service: queues, retries, network rules, scheduling, streams, the log, statistics, backups and updates. The apps drive it and listen to its events. |
| `crates/saganak-i18n` | Texts shown to people, from Fluent files built into the program. |
| `crates/saganak-ipc` | How other programs reach the app: extension messages, a named pipe for later copies and the command line, the local network server with the remote control page. |
| `crates/saganak-nmhost` | The small native messaging host browsers start; it passes messages to the app. |
| `crates/saganak-desktop` | The Windows app: Slint interface (`ui/`), presenters, tray, notifications and the rest of the Windows integration. |
| `crates/saganak-ffi` | The service for Android, exposed to Kotlin through UniFFI. |
| `crates/saganak-testkit` | A local HTTP server with ranges and injectable faults, for tests. |
| `android/` | The Android Gradle project. |
| `android/app/` | The Android app: activity, foreground service, notifications, storage, the in-app browser. |
| `android/ui/` | The Android interface in Compose and the Kotlin side of the core. |
| `android/model/` | Small Kotlin helpers the Android interface uses (formatting, file names, stream types). |
| `browser/` | The browser extension: shared code, Firefox and Chromium parts, build and release scripts. |
| `android/ffmpeg/` | The script and workflow that build the remux-only ffmpeg for Android. |

## Design

- **Plain data and pure functions in the middle.** `saganak-domain` holds data types and the rules about them; it
  doesn't touch the network or the disk.
- **Tasks that own their state.** The service runs each download as a task that keeps its own state and reports
  through events; the interfaces send commands and draw what they're told.
- **Ports at the edges.** Storage, notifications and platform features (ffmpeg, background work, proxy lookup)
  are small traits the Windows and Android apps implement.
- **One core, two native interfaces.** Every feature is written once in Rust and drawn by each app in its own
  toolkit.
- **Errors say what happened.** Network failures carry the status code, the server's message and a plain
  explanation, and the same text goes to the log.

## Testing

`cargo test --workspace` runs everything against real local servers from `saganak-testkit`: segmented and resumed
downloads, servers that drop connections or limit requests, sources serving different files, HLS and DASH streams,
proxies, the store's migrations and the service end to end. The Windows app's screens are rendered without a
window to `target/snapshots/` for checking. Tests that need the internet are marked `#[ignore]` and run with
`--include-ignored`.

## Translations

English is the default; Turkish follows the system language.

- Windows interface: `crates/saganak-desktop/ui/translations/<language>/LC_MESSAGES/saganak-desktop.po`
- Log and notification texts: `crates/saganak-i18n/ftl/<language>.ftl`
- Android interface: `android/ui/src/commonMain/composeResources/values-<language>/strings.xml`
- Extensions: `browser/shared/_locales/<language>/messages.json`

## License

Sağanak is licensed under [CC BY-NC-SA 4.0](LICENSE): free to use, modify and share for non-commercial
purposes, with attribution. Modified versions must be shared under the same license; selling Sağanak or
distributing it in a paid or closed product is not allowed. The libraries it uses keep their own licenses; the
list is in the app under About.
