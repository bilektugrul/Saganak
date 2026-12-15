# Sağanak Firefox extension

Finds the videos, audio, images, streams and files on a page; lists and filters them and sends the ones you pick
to the Sağanak desktop app (with the page address, cookies and browser identity). If the app is closed it's
started; if it isn't installed, the selection is downloaded with Firefox's own downloader into a folder named
after the page title. DRM-free streams (HLS/DASH) are sent too; the app merges separate video and audio tracks with
ffmpeg.

- **Context menu:** "Download with Sağanak" on links, images, video and audio; "Grab all media on the page" on pages.
- **Taking over downloads:** downloads Firefox starts are handed to Sağanak if they match the extension, smallest
  size and excluded domain rules. A link clicked with Alt or Shift stays in Firefox; if the app can't be reached
  the download continues in Firefox.
- **Buttons over items:** turned on per tab from the popup; a "Download with Sağanak" button appears over videos,
  audio and large images, with a menu of qualities, audio tracks and subtitles.
- **Paste a link:** a link pasted into the popup is sent with the cookies Firefox has for that address.
- **Deep scan (⇶):** linked pages on the same site are downloaded 1–2 levels deep and scanned; ⤢ opens the list in a
  full page.
- **Settings:** takeover rules, filter defaults, button position and deep scan limits (`about:addons` → Sağanak →
  Options, or ⚙ in the list).
- **Languages:** English by default, Turkish when Firefox runs in Turkish (`_locales/`).

## Connecting to Sağanak

The desktop app registers itself with Firefox as a native messaging host on every launch (`dev.saganak`; on
Windows under `HKCU\Software\Mozilla\NativeMessagingHosts`, elsewhere in `native-messaging-hosts` in the user
folder). Opening the app once is enough; if the extension's permissions changed, reload it from `about:debugging`.

### Firefox on Android

Android has no native messaging and no context menu. The extension sends to the link receiver of Sağanak on the
same phone (`127.0.0.1:48733`): turn on Settings → Network → "Receive links from computer" in the app and enter the
code shown there in the extension options; the address can stay empty. Regular Firefox for Android doesn't install
our self-distributed `.xpi`; installing needs a listing on AMO or Firefox Nightly.

## Permanent install and updates

Firefox only installs extensions signed by Mozilla permanently. The extension is signed without a store listing
("unlisted"); updates are distributed from GitHub releases, and Firefox checks the `browser/updates.json` list once
a day and installs the new version itself (the repository must be public).

To release a new version (API key: https://addons.mozilla.org/developers/addon/api/key/):

```powershell
$env:WEB_EXT_API_KEY='<JWT issuer>'; $env:WEB_EXT_API_SECRET='<JWT secret>'
node browser/release.mjs 0.1.2
```

The script writes the version in `manifest.json`, has the extension signed, creates
`browser/dist/saganak-<version>.xpi` and adds it to `browser/updates.json`. Then:

1. Create a GitHub release tagged `ext-v<version>` and attach the `.xpi` file.
2. Commit and push the `manifest.json` and `updates.json` changes.

If signing stays in review and the command times out, download the `.xpi` from AMO, put it at
`browser/dist/saganak-<version>.xpi` and run `node browser/release.mjs <version> --no-sign`.

For the first install, or to move from an old version without an update address, install the `.xpi` once by hand:
`about:addons` → gear → "Install Add-on From File…". To update without waiting, use "Check for Updates" in the same
menu.

## Loading temporarily

1. Open `about:debugging#/runtime/this-firefox` in Firefox.
2. Choose this folder's `manifest.json` with "Load Temporary Add-on…".
3. Open a page and press the Sağanak button in the toolbar; the badge shows the number of items found.

The extension is removed when Firefox closes. You may need to turn on its "Access your data for all websites"
permission (`about:addons` → Sağanak → Permissions).

## Files

- `content.js` — page scan (all frames, Shadow DOM, lazy loading, elements added later) and the buttons over items
- `inject.js` — runs in the page's own context; watches `MediaSource`, `fetch` and `XMLHttpRequest` to find the real
  source of `blob:` videos (an HLS/DASH manifest, segments, or a file read in byte ranges)
- `manifest.js` — parses HLS and DASH manifests: qualities, audio and subtitle tracks, duration, estimated size,
  encryption/DRM
- `background.js` — catching media and streams from the network, matching blobs to streams, per-tab lists, size
  queries, the badge
- `popup.*` — list, groups, filters, selection, downloading, deep scan; `popup.html?tab=<id>` is the full-page view
- `options.*` — the settings page
- `settings.js` — setting defaults, reading and writing them, and the download takeover rules
- `common.js` — type detection, address helpers and localization
- `_locales/` — English and Turkish texts
- `test/scan.html` — a page with the cases the scanner should catch (serve this folder with
  `python -m http.server` and open it; what's found is in `window.__found`)
- `test/stream.html` — a fake HLS stream played with MediaSource and a DRM DASH manifest; the hook, content script and
  background run on the same page, and the result is read with `await window.__done`
- `test/deep.html` — a deep scan test; `window.__found` after `await window.__deep(1)` or `__deep(2)`
