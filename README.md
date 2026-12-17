# Sağanak

A multi-connection download manager for Android and Windows, with extensions for Firefox and Chromium browsers.
It splits files into segments and downloads them over many connections at once, resumes where it left off, and
tells you plainly what went wrong when something does.

[Download the latest release](https://github.com/bilektugrul/Saganak/releases/latest)

## Features

- **Multi-connection downloads**: the file is split into segments; a connection that finishes takes over the
  segment closest to finishing or splits the largest one in two.
- **Resume**: pausing, a dropped network, the app closing or the device restarting doesn't restart the download.
  A change of the file on the server is detected.
- **Respecting server limits**: the server's concurrent connection limit and request limits are learned, extra
  segments wait as long as `Retry-After` asks, and the download doesn't break. The segment table shows which
  connection each segment runs on, and the waiting and finished segments.
- **Streams**: DRM-free HLS and DASH streams are downloaded with a choice of quality, audio tracks and subtitles;
  separate audio, video and subtitles are merged into one MP4 with ffmpeg. Mirror servers are used when one bans requests.
- **Cloudflare bot checks**: links that ask for a check open in a browser; once the check is passed the download
  continues on its own.
- **Clear errors and logs**: the code and text the server returned are shown with a plain explanation. Each
  download's events are written to a log that can be shared.
- **Link refresh**: an expired link is replaced with a new one; size and ETag confirm it's the same file.
- **Queue and scheduling**: concurrent download count, starting at a set time, metered connection and connection
  type rules, per-download or global speed limit.
- **Easy adding**: clipboard detection, sharing from a browser, batch adding and patterns like
  `img[001-120].jpg`, custom headers, cookies, user agents, Basic auth, checksum verification.
- **Storage**: default folder, any path, the system folder picker (SAF) or a hidden vault that doesn't show in the
  gallery.
- **Look**: Material 3, dynamic color, System / Light / Dark / AMOLED themes, English and Turkish.
- **Statistics**: amount downloaded and speed for today, this week, this month, this year and all time.
- **Firefox extension**: finds the videos, audio, images, streams and files on a page and sends the ones you pick
  to Sağanak with the page's cookies. See [browser/firefox](browser/firefox/README.md); the same extension for Chrome,
  Edge and Brave is built from it ([browser/chromium](browser/chromium/README.md)).

## Requirements

Android 8.0 (API 26) or later, or Windows 10 or later.

## Building

Needs JDK 17 or later and the Android SDK. The SDK path is set with `sdk.dir` in `local.properties`.

```sh
./gradlew :app:assembleRelease   # app/build/outputs/apk/release/app-release.apk
./gradlew :app:assembleDebug
./gradlew :engine:test           # download engine tests
./gradlew :desktop:run           # desktop app
./gradlew :desktop:packageMsi    # desktop/build/compose/binaries/main/msi/Saganak-<version>.msi
```

Desktop packages (`packageMsi`, `packageDmg`, `packageDeb`) only build on their own operating system.
On desktop `ffmpeg` must be on PATH to merge streams with separate audio tracks; the Android app ships its own
remux-only build (see `ffmpeg-android/`).

## Layout

- `engine/` — the Android-independent download engine (Kotlin, OkHttp, coroutines): link analysis, segmented
  downloads, HLS/DASH, retries and server limit detection. Tests run against a real local HTTP server.
- `shared/` — code shared by Android and desktop: the Compose UI, download queue, SQLite records, settings and logs.
- `app/` — the Android app: foreground service, notifications, storage and the in-app browser.
- `desktop/` — the desktop app: window, tray, the Firefox native messaging bridge and the MSI package.
- `browser/` — the Firefox extension, its Chromium build and the release scripts.

## License

Sağanak is licensed under [CC BY-NC-SA 4.0](LICENSE): free to use, modify and share for non-commercial
purposes, with attribution. Modified versions must be shared under the same license; selling Sağanak or
distributing it in a paid or closed product is not allowed.
