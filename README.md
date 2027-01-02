<p align="center">
  <img src="crates/saganak-desktop/assets/saganak.svg" alt="Sağanak logo" width="112">
</p>

<h1 align="center">Sağanak</h1>

<h3 align="center">A multi-connection download manager for Windows, Linux, macOS and Android</h3>

<p align="center">
  <a href="https://github.com/bilektugrul/Saganak/releases"><img src="https://img.shields.io/github/v/release/bilektugrul/Saganak?filter=v*&label=app&color=2F5BFF" alt="Latest app release"></a>
  <a href="https://github.com/bilektugrul/Saganak/releases"><img src="https://img.shields.io/github/v/release/bilektugrul/Saganak?filter=ext-v*&label=extension&color=00A3D9" alt="Latest extension release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-CC%20BY--NC--SA%204.0-lightgrey" alt="License: CC BY-NC-SA 4.0"></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS%20%7C%20Android-555" alt="Platforms: Windows, Linux, macOS, Android">
</p>

<p align="center">
  Segmented downloads that resume after anything · torrents and magnet links · HLS and DASH streams · video sites and playlists through yt-dlp · send downloads between your devices<br>
  One Rust core · Slint on the desktop · Jetpack Compose on Android · extensions for Firefox, Chrome, Edge and Brave
</p>

<p align="center">
  <img src=".github/screenshots/main.png" alt="The download list" width="880">
</p>

| [Features](#features) | [Screenshots](#screenshots) | [Download](#download) | [Browser extension](#browser-extension) | [Video sites](#video-sites-yt-dlp) |
| --- | --- | --- | --- | --- |
| [**Where things are kept**](#where-things-are-kept) | [**Building**](#building-from-source) | [**Architecture**](#architecture) | [**Translations**](#translations) | [**License**](#license) |

> [!NOTE]
> This README describes the [latest release](https://github.com/bilektugrul/Saganak/releases/latest).

## Features

### Downloading

- **Many connections per file.** The file is split into segments. A connection that finishes takes over an
  unowned segment, then the part of a neighbour that hasn't started yet, and only then splits the largest remaining
  segment in two, so the last bytes arrive as fast as the first.
- **Resume after anything.** Pausing, a dropped network, closing the app or restarting the device doesn't restart a
  download. `ETag`, `Last-Modified` and the size tell whether the file on the server changed; if it did, the
  download starts over instead of mixing two files.
- **Respecting servers.** The number of connections a server accepts is learned per host, `429` and `503` answers
  wait as long as `Retry-After` asks, and servers that refuse range requests fall back to a single stream. Each
  download's segment table shows what every connection is doing and why a segment is waiting.
- **Stalled connections.** When a connection goes quiet, or crawls near the end of a file or video, its part is
  requested again. The connection count of a running download can be changed on the spot.
- **Sources (mirrors).** A file can have other addresses. Segments are taken from all of them once each is
  confirmed to serve the same bytes. Limits, errors and speed are followed per source, so a slow or failing one doesn't
  hold up the rest, and each connection shows the source it downloads from.
- **Expired links.** A fresh link to the same file (pasted or sent from the browser) is recognised and the download
  continues from where it stopped.
- **Connecting like a browser.** When a server turns the client away (a bot check, `403`, a closed connection), the
  request is repeated with the TLS and HTTP/2 handshake of Chrome, Edge or Firefox, matching the browser identity in
  use. Links that need a Cloudflare check open in the browser; once it passes, its cookies come back and the download
  continues.
- **Share links.** Share and preview links of Google Drive, Dropbox, GitHub, GitLab, Pixeldrain and OneDrive are
  turned into the file's own address.
- **FTP and compression.** `ftp://` links download over several connections and resume like HTTP ones; files sent
  compressed (gzip, deflate, Brotli, Zstd) are unpacked as they arrive.
- **Inside a ZIP.** A ZIP on a server that serves ranges can be opened before downloading; only the picked files are
  fetched, unpacked and checked.
- **Connection check.** When a server can't be reached, the name lookup, the connection and the request are tried
  one by one, and the step that fails says what to do.

### Torrents

- **Adding.** Magnet links, `.torrent` files and links to them. A magnet's file list is looked up first; pick the
  files, their priority, the folder, the content layout and the queue. Files you already have are checked and used
  where they are.
- **In the same list.** Torrents share the list and the queues with other downloads, with columns for seeds, peers,
  ratio and upload speed. One that barely moves gives up its place in the queue.
- **Files.** Search them by name, type and size; files with a higher priority download first. Rename files and folders,
  move them to another folder, keep unfinished torrents in a folder of their own and leave out files by name.
- **Details.** Files, trackers, peers, pieces, sharing and speed; edit trackers, add or ban peers, check the files
  again or save the `.torrent` file.
- **Sharing on your terms.** Nothing is shared until you say so. Stop at a ratio, after a time or when nobody needs
  the files; the upload limit can be found automatically.
- **Privacy.** SOCKS5, SOCKS4 and HTTP proxies, an IP block list, and an anonymous mode that hides which app you use
  (not your IP address). When the chosen proxy or network adapter can't be used, torrents wait instead of connecting
  directly; holding torrents to an adapter works on Linux only for now. Devices on the local network are left alone
  unless allowed.
- **Finding peers.** DHT, your own trackers or a public tracker list for torrents that aren't private, and a port opened
  on the router with NAT-PMP, PCP or UPnP. On Windows the port stays closed on networks marked as public.
- **Opening.** Sağanak can take over `.torrent` files and magnet links, and asks before it does.

### Streams

- **HLS and DASH** without DRM: a choice of quality, audio tracks and subtitles, with sizes estimated before
  downloading.
- **Merging with ffmpeg.** Separate video, audio and subtitle tracks are joined into one file, with chapters; an
  option moves the MP4 index to the front so the file plays over the web before it has fully loaded.
- **Output.** MP4, MKV or WebM, or sound only (MP3, M4A, Opus, FLAC); only a part of the video (a quick or an exact
  cut), subtitles embedded, chapters and the cover picture.
- **Stream manager.** Every segment's state and the server it came from; retry the failed segments or merge with
  what arrived. A sources view shows each server's share, refusals and learned limits.
- **Live broadcasts.** A live HLS stream is recorded until it ends, a time limit is reached or you stop it.
- **Download from a page.** A page address finds the videos on it.

### Organising

- **Queues.** A main queue plus named queues, each with its own limit of downloads at a time and a pause switch, on
  a settings page of their own. New downloads go to the queue you choose.
- **Scheduling, retries and speed limits.** Start a download at a set time, retry automatically, limit the speed per
  download or overall. When everything finishes, the desktop app can quit, sleep or shut the computer down after a
  countdown.
- **Site rules.** Per site, subdomains included: connections, speed limit, browser identity, referrer, folder and
  browser-like connections.
- **Folders.** Category subfolders, an optional folder per download, any folder you pick, or on Android the system
  folder picker or a hidden vault.
- **Checksums.** MD5, SHA-1, SHA-256 and SHA-512, given when adding or checked afterwards.
- **Deleted list.** Deleted downloads can be kept in a Deleted filter to restore, download again or delete for good
  (only the record is kept, not the file), and cleared automatically after 7, 30 or 90 days. Off by default.

### Network

- **Proxies.** The system's settings, none, or a manual HTTP, HTTPS, SOCKS4 or SOCKS5 proxy, with a password,
  remote DNS through the proxy, a proxy per protocol and a connection test; PAC scripts too.
- **DNS.** DNS over HTTPS, DNS over TLS or plain DNS, with Cloudflare, Google, Quad9 and AdGuard listed, or your own
  servers.
- **Connection rules.** Wait on metered connections, or allow only wired, Wi-Fi or mobile connections.
- **HTTP/2** on or off, and a list of browser identities (User-Agent) to choose from.

### On the desktop

- **Selection like a file manager.** Ctrl+click, Shift+click ranges, arrow keys, Home/End, Page Up/Down and Ctrl+A;
  a double click opens a download and a click on empty space clears the selection. Typing the start of a name jumps
  to it.
- **Keyboard.** Shortcuts for pausing, resuming, opening, showing in the folder, copying the link and deleting, with
  `Ctrl+Z` to undo a delete. Tab reaches the buttons, Escape and Enter work in every dialog, and the menus open and
  work with the keyboard and show the shortcuts.
- **Layout.** The downloads are a table: sort by a title, and choose, resize and move the columns. The sidebar has the
  status, category and queue filters, and the details open in tabs below the list or on its right (`Alt+Shift+P` hides
  them). Connections, files, peers, trackers and sources sort by their titles too.
- **Windows of their own.** The add form and the settings open in separate windows; *Reset window positions* in the
  settings puts every window back where it first opened.
- **Mouse.** Right-click menus on downloads, empty space and text fields, downloads dragged onto a queue, the mouse
  back button, a calendar for scheduling, and links or `.url`/`.txt` files dropped from other apps (Windows).
- **Several at once.** The details pane sums up several selected downloads; detail values can be selected and
  copied.
- **Remembers itself.** Window size and place, the last section and filter, and the list's sort.
- **Accessibility.** Screen readers announce each download's name, status, progress and speed, the filters and the
  settings switches; animations turn off when the system asks for less motion, and every theme's text passes the
  WCAG AA contrast check.

### The apps

- **Adding.** Clipboard detection, batches and patterns like `img[001-120].jpg`, custom headers, cookies, Basic
  authentication and a browser identity per download.
- **Link collector.** Lists every file a page links to by type, with a filter; the picked ones open in the add
  window together.
- **Incoming requests.** What the browser extension, a paired device or the remote control page sends waits in Requests
  until you accept it. *Start incoming requests right away*, off by default, skips that, except for torrents and videos
  that need a choice and links to local addresses.
- **Your devices.** Pair computers and phones on the same network by comparing a six-digit number, then send links,
  torrents and downloads from one to the other. What goes between them is encrypted (TLS 1.3) and passes no server. If
  the other device is off, the request waits for up to a week.
- **Remote control.** A page served on the local network lists, pauses, resumes and removes downloads and takes new
  links as requests, behind a pairing code. Programs can use the same address as an HTTP API (`GET /downloads`,
  `POST /control`, `POST /add`).
- **Command line (desktop).** `saganak list`, `saganak pause <ids | all>`, `resume`, `retry`, `remove` and
  `saganak add <links>` talk to the running app.
- **Statistics.** Amount and speed for today, yesterday, the last 7 and 30 days, 12 months, all time or any picked
  day or range, by site and by category, with uploads, the share ratio and records. Can be turned off.
- **Logs.** Each download's events, filterable and shareable; failed requests are logged with the headers sent.
- **Settings search.** Searches titles, descriptions and keywords in English or Turkish, forgives a typo, and
  scrolls to the setting it finds. `Ctrl+F` on the desktop.
- **Backup.** Settings, the download list and the statistics export to one file and import on another install.
- **Updates.** New releases are found on GitHub and installed from the app once their size and SHA-256 are checked: the
  MSI on Windows, the AppImage replaces itself on Linux, the disk image opens on macOS, and Android picks the APK that
  matches the device. The *Latest Build* channel offers the newest changes before a release; they are tested less.
- **Look.** Material 3, System / Light / Dark / AMOLED themes, accent colours, list densities, corner styles, an
  interface size, and a language that changes without a restart (English and Turkish).
- **Tray.** The tray menu pauses and resumes everything, sets a speed limit, chooses what happens when all
  downloads finish and turns the mini window on; hovering shows the live speed. The close button hides Sağanak to the
  tray or quits (your choice), and quitting asks first when running downloads can't resume. Clicking a notification
  opens its download. The computer stays awake while downloads run (can be turned off).
- **Windows.** Progress on the taskbar button, starting with Windows, binding downloads to one network adapter, a
  small always-on-top speed window and a title bar in the app's colour.
- **Linux and macOS.** The tray icon, notifications, starting at sign-in, deleting to the trash and power actions.
  There is no taskbar progress yet.
- **Android.** A foreground service keeps downloads going in the background; notifications with actions, sharing
  links from any app, an in-app browser for bot checks, video sites through yt-dlp, and ffmpeg built in.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src=".github/screenshots/details.png" alt="Download details with segments"><br><sub><b>Details.</b> Every connection and segment of a running download.</sub></td>
    <td width="50%"><img src=".github/screenshots/stream-manager.png" alt="Stream manager"><br><sub><b>Stream manager.</b> Segment states, retrying failed ones or merging what arrived.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/screenshots/settings-search.png" alt="Settings search on the yt-dlp page"><br><sub><b>Settings search</b> and the yt-dlp page with its release channels.</sub></td>
    <td width="50%"><img src=".github/screenshots/statistics.png" alt="Statistics"><br><sub><b>Statistics</b> by day, site and category.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/screenshots/torrent.png" alt="A torrent's files"><br><sub><b>Torrents.</b> Pick files and their priority while the torrent downloads.</sub></td>
    <td width="50%"><img src=".github/screenshots/requests.png" alt="Incoming download requests"><br><sub><b>Requests.</b> What the browser and your other devices send waits here.</sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src=".github/screenshots/video.png" alt="A YouTube video in the add window" width="360"><br><sub><b>Video pages.</b> Quality with sizes, subtitles and chapters, read with yt-dlp.</sub></td>
    <td width="50%" align="center"><img src=".github/screenshots/playlist.png" alt="A channel opened in the add window" width="360"><br><sub><b>Playlists and channels</b> in pages, picked by number or all at once.</sub></td>
  </tr>
</table>

### Android

<table>
  <tr>
    <td width="25%"><img src=".github/screenshots/android-list.png" alt="The download list on Android"><br><sub><b>Downloads</b> with each connection's progress.</sub></td>
    <td width="25%"><img src=".github/screenshots/android-details.png" alt="A download's details on Android"><br><sub><b>Details</b> of a running download.</sub></td>
    <td width="25%"><img src=".github/screenshots/android-add.png" alt="Adding a download on Android"><br><sub><b>Adding</b> a download.</sub></td>
    <td width="25%"><img src=".github/screenshots/android-list-dark.png" alt="The dark theme on Android"><br><sub><b>Dark theme.</b></sub></td>
  </tr>
</table>

<sub>The desktop screenshots are drawn by the app's snapshot tests from test data. The Android ones are taken in the app
on an emulator, downloading made-up files.</sub>

## Download

All builds are attached to the [releases](https://github.com/bilektugrul/Saganak/releases) as `v<version>`; the
extension has its own `ext-v<version>` releases. Once installed, later versions are offered in the app.

| Platform | File | Notes |
| --- | --- | --- |
| Windows 10 or later | `Saganak-<version>-x86_64.msi`, `-arm64.msi` or `-x86.msi` | Most computers need `x86_64`; `x86` is for 32-bit Windows. |
| Linux | `Saganak-<version>-x86_64.AppImage`, `-aarch64`, `-i686` or `-armv7`, or the same as `Saganak-<version>-linux-<processor>.tar.gz` | Built on Ubuntu 22.04. The AppImage needs FUSE. |
| macOS (Apple silicon and Intel) | `Saganak-<version>.dmg` | One universal app, signed ad hoc only: allow it in System Settings › Privacy & Security the first time. From 0.6.0. |
| Android 8.0 or later | `Saganak-<version>-arm64-v8a.apk`, `-armeabi-v7a.apk`, `-x86_64.apk`, or the universal `Saganak-<version>.apk` | Android asks once to allow installs from this source. |

The 32-bit desktop packages draw the interface without the graphics card.

On the desktop, merging streams and converting to other formats need **ffmpeg** on `PATH` (or at
`SAGANAK_FFMPEG`). Sağanak installs yt-dlp and Node.js itself when a video site needs them.

## Browser extension

The extension finds the videos, audio, images, streams and files on a page, lists and filters them, and sends the
picked ones to Sağanak with the page address, cookies and browser identity. It can take over the browser's own
downloads, put a "Download with Sağanak" button over media with a menu of qualities, audio tracks and subtitles,
scan linked pages, and send a pasted link with the browser's cookies for it. What it sends waits in Sağanak until you
accept it. With a device paired in Sağanak, it can also send to that device. If the app is closed it is started; if it
isn't installed, the browser downloads the files itself.

- **Firefox 128 or newer:** install the signed `saganak-<version>.xpi` from an `ext-v` release. It updates itself from this
  repository. See [browser/firefox](browser/firefox/README.md).
- **Chrome, Edge, Brave (Chrome 116 or newer):** unpack `saganak-chromium-<version>.zip`, open
  `chrome://extensions`, turn on developer mode and choose "Load unpacked". It isn't in the Chrome Web Store yet, so
  newer builds are installed the same way. See [browser/chromium](browser/chromium/README.md).

The desktop app registers itself as the native messaging host for every supported browser each time it starts. It
finds the browsers on the computer (Firefox and its forks, Chrome, Edge, Brave, Vivaldi, Opera, Chromium) and, while
none has the extension, offers to add it; Settings › Browser extension shows each browser's state and installs,
updates or repairs it.

On Android, the extension in Firefox for Android sends links to the app on the same phone, once receiving requests is
turned on there (Settings › Remote control). More in [browser/README.md](browser/README.md).

## Video sites (yt-dlp)

Links to YouTube, TikTok, Facebook, Instagram, Vimeo, Twitch, X, Reddit, Bilibili and about 100 other site
addresses are read with [yt-dlp](https://github.com/yt-dlp/yt-dlp), and any other site yt-dlp supports can be
pasted too.

- **Its own yt-dlp.** Sağanak downloads yt-dlp, checks it against its signed checksum list and keeps it up to date. On
  the desktop it does the same for Node.js; on Android, Python and QuickJS come with the app, and it asks before
  installing yt-dlp. Pick the release channel (stable, nightly or master), stay on a version, or use your own
  yt-dlp. When a site stops working, yt-dlp is updated and the page is read again.
- **Qualities with sizes,** sound language, subtitles and chapters. The file itself is downloaded by
  Sağanak's own engine over many connections.
- **Sound only.** A video page can be saved as MP3, M4A, Opus or FLAC.
- **Playlists and channels** open in the add window in pages of 50 as entries arrive: search, a "this page" box,
  picking by number (`1-20, 45, 60-`), hiding unavailable videos, and "Load more" after the first 1,000. Each picked
  video becomes its own download, named by a template such as `{number} - {title}`.
- **From the browser,** the extension's download button lists the qualities yt-dlp finds.

## Where things are kept

| | Data (settings, downloads, log, statistics in one SQLite file) | Downloads |
| --- | --- | --- |
| Windows | `%APPDATA%\Saganak\saganak.db` | `Downloads\Sağanak`, or the folder chosen in settings |
| Linux | `$XDG_DATA_HOME/saganak` (`~/.local/share/saganak`) | `Downloads/Sağanak`, or the folder chosen |
| macOS | `~/Library/Application Support/Saganak` | `Downloads/Sağanak`, or the folder chosen |
| Android | the app's private storage | `Download/Sağanak`, a picked folder or the vault |

`SAGANAK_DATA` points the desktop app at another data folder, so a test copy keeps its own downloads and settings.

## Building from source

<details>
<summary><b>Desktop app (Windows, Linux, macOS)</b></summary>

Needs the Rust toolchain pinned in `rust-toolchain.toml` (MSVC on Windows). Browser-like connections build
BoringSSL, which needs CMake and `libclang`; set `LIBCLANG_PATH` if it isn't found. On Linux, the packages the
[Linux workflow](.github/workflows/linux.yml) installs are the full list.

Torrents use libtorrent, a C++ library. Fetch the built one for your target first, or build it with `build` in place of
`fetch`:

```sh
python scripts/libtorrent.py fetch x86_64-pc-windows-msvc
```

```sh
cargo build -p saganak-desktop --profile quick   # fast optimised build in target/quick
cargo build -p saganak-desktop --release         # release build with full LTO
cargo run -p saganak-desktop                     # debug build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

`saganak-nmhost` must sit next to `saganak` for the browser extension to reach the app.

Packages: `scripts/msi.ps1` (Windows, needs WiX Toolset 3; `-Arch arm64` or `x86` for other
processors), `scripts/appimage.sh` (Linux; also takes the processor) and `scripts/macos.sh`
(macOS). Releases are built by the workflows in [.github/workflows](.github/workflows).

Between releases every build is a **development build**: its files are named `Saganak-dev-<commit>` and the app shows
the commit instead of a version. Only builds made with `SAGANAK_RELEASE=1` (the workflows' *release* option) carry the
version, which changes when a release is made and not before.

Before the version is raised for a release, `node scripts/countries.mjs table` renews the countries of IP addresses with
DB-IP's file of the month; commit the table when it changed.

To release a version, start the package workflows with *release* and Checks for its commit, write the notes in a draft
release tagged `v<version>`, and start the [Release](.github/workflows/release.yml) workflow with *publish*. It waits
for the packages and the tests, checks the files, puts them into the draft and opens it; the macOS file follows when it is built.

</details>

<details>
<summary><b>Android app</b></summary>

Needs JDK 17 or later, the Android SDK (`sdk.dir` in `android/local.properties`), the NDK and `cargo-ndk`. Gradle
builds the Rust core and generates the Kotlin bindings itself. Fetch libtorrent for this computer and the phone first
(`python scripts/libtorrent.py fetch host aarch64-linux-android`), then run it from `android/`:

```sh
cd android
./gradlew :app:assembleDebug                       # arm64-v8a only, quick core profile
./gradlew :app:assembleRelease -Psaganak.release   # all ABIs, fully optimised core
```

The ffmpeg for Android (joining tracks and making sound files) is built by the script and workflow in
`android/ffmpeg/`, and the Python and QuickJS that run yt-dlp by those in `android/python/`.

</details>

<details>
<summary><b>Browser extension</b></summary>

Needs Node.js.

```sh
node browser/build.mjs all --zip        # browser/dist/firefox, browser/dist/chromium and a .zip of each
node browser/release.mjs <version>      # new version, Mozilla signing, the Chromium .zip and the update list
```

</details>

<details>
<summary><b>Tests</b></summary>

`cargo test --workspace` runs everything against real local servers from `saganak-testkit`: segmented and resumed
downloads, servers that drop connections or limit requests, sources serving different files, HLS and DASH streams,
proxies, the store's migrations and the service end to end. `cargo test -p saganak-desktop` renders the desktop
screens without a window to `target/snapshots/`; with `SAGANAK_SNAPSHOT_LANG=en` they are drawn in English to
`target/snapshots-en/`, where the desktop screenshots above come from. The
[Android screenshots](.github/workflows/android-screenshots.yml) workflow takes the ones of the phone. Tests that need the internet are marked `#[ignore]`
and run with `--include-ignored`.

`python scripts/third_party.py` regenerates the list of libraries and licenses shown under About.

</details>

## Architecture

Every feature is written once in Rust and drawn by each app in its own toolkit. The service runs each download as a
task that owns its state and reports through events; the interfaces send commands and draw what they're told.
Storage, notifications and platform features are small traits each app implements.

```
 desktop (Slint)     Android (Compose ← UniFFI ← saganak-ffi)     browser extension → saganak-nmhost
        └──────────────────────────┬──────────────────────────────────────────┘          (saganak-ipc)
                             saganak-service
        ┌────────────┬─────────────┼─────────────┬──────────────┬──────────────┐
     engine        stream        ytdlp         media          store          i18n
     torrent
        └─────── net ──┘           helpers     (ffmpeg)      (SQLite)
                   └──────────────── domain (plain data and rules) ──────────────┘
```

| Path | What's there |
| --- | --- |
| `crates/saganak-domain` | Plain data and rules: downloads, settings, site rules, queues, proxies, DNS, file names, statistics. No I/O. |
| `crates/saganak-net` | HTTP and FTP: the client (plain and browser-like), proxies, DNS, error kinds, the link probe, site handlers, ZIP listing and the connection check. |
| `crates/saganak-engine` | One file over many connections: segments, work stealing, sources, sparse files, throttling. |
| `crates/saganak-stream` | HLS and DASH: playlists, track choice and downloading segments. |
| `crates/saganak-torrent` | Torrents on libtorrent: the engine, storage, trackers, proxies and the peer block list. |
| `crates/saganak-lt` | The bridge to libtorrent: its session and disk layer in C++, and the calls Rust makes to them. |
| `crates/saganak-starter` | The small program that starts the setup on Windows. |
| `crates/saganak-ytdlp` | Reading video pages and playlists with yt-dlp: formats, subtitles and chapters. |
| `crates/saganak-helpers` | Finding, checking and installing the helper programs videos need (yt-dlp, and Node.js on the desktop), and running them. |
| `crates/saganak-media` | Merging and converting tracks with ffmpeg, and moving an MP4's index to the front. |
| `crates/saganak-store` | Everything kept between runs, in one SQLite file with migrations. |
| `crates/saganak-service` | The download service: queues, retries, network rules, scheduling, streams, incoming requests, paired devices, the log, statistics, backups and updates. |
| `crates/saganak-i18n` | Texts shown in logs and notifications, from Fluent files built into the program. |
| `crates/saganak-ipc` | How other programs reach the app: native messaging, a named pipe or Unix socket for later copies and the command line, the local network server with the remote control page, and the encrypted connection between paired devices. |
| `crates/saganak-nmhost` | The small native messaging host browsers start; it passes messages to the app. |
| `crates/saganak-desktop` | The desktop app: Slint interface (`ui/`), presenters, and the Windows (`src/win`) and Linux/macOS (`src/unix`) integration. |
| `crates/saganak-ffi` | The service for Android, exposed to Kotlin through UniFFI. |
| `crates/saganak-testkit` | Local HTTP, FTP and BitTorrent servers with injectable faults, for tests. |
| `crates/saganak-tempdir` | Temporary folders for tests, cleaned up even after a killed run. |
| `android/app` | The Android app: activity, foreground service, notifications, storage, the in-app browser. |
| `android/ui` | The Android interface in Compose and the Kotlin side of the core. |
| `android/model` | Small Kotlin helpers the interface uses. |
| `android/ffmpeg` | The build of ffmpeg for Android. |
| `android/python` | The build of Python and QuickJS for Android, which run yt-dlp there. |
| `browser/` | The browser extension: shared code, Firefox and Chromium parts, build and release scripts. |

## Translations

English is the default; Turkish follows the system language and can be picked in the settings.

Every language has one file, `i18n/<language>.po`, with the texts of the desktop app, the Android app and the extension.
After changing it, or an English text, run `node scripts/i18n.mjs update`; `node scripts/i18n.mjs check` says what is
missing. Both need only Node. [TRANSLATING.md](TRANSLATING.md) tells translators how to correct a language, start one
and try it in the app.

## Contributing

Bug reports and pull requests are welcome in the [issues](https://github.com/bilektugrul/Saganak/issues). Before
sending a change, run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace`. Code, comments and commit messages are in English.

## License

Sağanak is licensed under [CC BY-NC-SA 4.0](LICENSE): free to use, modify and share for non-commercial purposes,
with attribution. Modified versions must be shared under the same license; selling Sağanak or distributing it in a
paid or closed product is not allowed. The libraries it uses keep their own licenses; the list is in the app under
About.
