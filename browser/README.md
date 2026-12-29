# Sağanak browser extension

One extension for Firefox, Chrome, Edge and Brave. It finds the videos, audio, images, streams and files on a page,
lists and filters them, and sends the ones you pick to the Sağanak app with the page address, cookies and browser
identity. If the app is closed it is started; if it isn't installed, the browser downloads the files itself into a
folder named after the page title.

- [Firefox](firefox/README.md): loading, signing, updates, Firefox for Android.
- [Chrome, Edge and Brave](chromium/README.md): building, loading, the fixed extension id.

## What it does

- **List and filters:** the toolbar button opens a list of everything found on the page, grouped by kind, with size,
  type and quality filters; picked items are sent together. `popup.html?tab=<id>` shows the list on a full page.
- **Streams:** DRM-free HLS and DASH streams are caught from the network, with their qualities, audio and subtitle
  tracks; the app joins separate video and sound with ffmpeg. `blob:` videos are matched to the stream or file they
  play.
- **Buttons over items:** turned on per tab from the popup (on by default); a "Download with Sağanak" button sits
  over videos, audio and large images, outside or inside their top right corner. Its menu lists qualities with
  bitrate, codec and size, audio tracks, subtitles, a part to cut and sound-only formats.
- **Video sites:** on sites yt-dlp knows (YouTube, Vimeo, TikTok, Facebook, Instagram, X and more), when no stream
  was caught, the menu asks the app for the page's qualities; the app reads the page with yt-dlp and downloads the
  picked one with its own engine. The browser's cookies go along only when the page can't be read without them.
- **Taking over downloads:** downloads the browser starts go to Sağanak when they match the file type, smallest size
  and excluded site rules. A link clicked with Alt or Shift stays in the browser; if the app can't be reached the
  download continues in the browser.
- **Waiting for approval:** what the extension sends waits on the app's Requests page until it is accepted there.
- **Send to device:** with a device paired in Sağanak, downloads can be sent to it, through the app on the computer.
- **Context menu:** "Download with Sağanak" on links, images, video and audio; "Grab all media on the page" and
  "Collect links" on pages.
- **Paste a link:** a link pasted into the popup is sent with the cookies the browser has for that address, for links
  made on the fly by a page.
- **Deep scan (⇶):** linked pages of the same site are downloaded one or two levels deep and scanned.
- **Bot checks:** when the app meets a bot check, it opens the page in the browser; once passed, the extension sends
  the new cookies and identity back and cancels the browser's own copy of the download.
- **Settings:** takeover rules, filter defaults, button position and deep scan limits (⚙ in the list, or the
  extension's options page).
- **Languages:** English and Turkish (`shared/_locales/`), following the app or the browser, or picked in the options.

## How it talks to the app

On the computer, through native messaging: the app registers the host `dev.saganak` with every supported browser
each time it starts, and the browser runs `saganak-nmhost` (next to the app) for each message. The host passes the
message to the running app over a local pipe, starting the app when it isn't running. Messages: `ping` (version,
accent colour, what ffmpeg can make), `add`, `openPage`, `verified`, `list`, `control`, `videoFormats` and
`videoDownload`.

Where the host is registered:

| | Firefox | Chrome, Edge, Brave, Chromium |
| --- | --- | --- |
| Windows | `HKCU\Software\Mozilla\NativeMessagingHosts\dev.saganak` | `HKCU\Software\<browser>\NativeMessagingHosts\dev.saganak` |
| macOS | `~/Library/Application Support/Mozilla/NativeMessagingHosts` | `~/Library/Application Support/<browser>/NativeMessagingHosts` |
| Linux | `~/.mozilla/native-messaging-hosts` | `~/.config/<browser>/NativeMessagingHosts` |

Opening the app once is enough. Each message also carries the browser's name and the extension's version, and the
host notes in `extension-seen.json` (in the app's data folder) which browsers the extension was last seen in.

On start the app looks for the browsers installed on the computer (Firefox and its forks — Zen, LibreWolf, Waterfox,
Floorp — and Chrome, Edge, Brave, Vivaldi, Opera, Chromium). While no browser has the extension, it offers to add it:
for Firefox it downloads the signed `.xpi` of the newest `ext-v` release and opens it in that browser; for a Chromium
browser it unpacks the extension into the data folder and shows the three steps for loading it unpacked. The offer
can be turned off from the window itself or from Settings → Browser extension, which lists each browser with its
state (connected, update available, not installed, needs repair) and the same buttons.

On Android there is no native messaging: Firefox for Android sends to Sağanak on the same phone, where it
waits to be accepted (see [Firefox](firefox/README.md#firefox-on-android)).

## This folder

- `shared/`: the code, pages, texts, icons and tests every browser uses, and the manifest fields they share
  (`shared/manifest.json`, which also holds the version).
- `firefox/`: only what is Firefox's own: its manifest fields (add-on id, update address, background scripts).
- `chromium/`: only what is Chromium's own: its manifest fields (the key that fixes the id, the service worker) and
  the scripts it needs on top of the shared code.
- `build.mjs`: builds one browser from `shared/` and its folder into `dist/<browser>`.
- `release.mjs`: writes a new version, builds both browsers, has Mozilla sign the Firefox build, packs the Chromium
  `.zip` and adds the `.xpi` to `updates.json`.
- `updates.json`: the update list Firefox reads every day (its address is in the Firefox manifest; don't move it).
- `dist/`: build output (not in git).

## Building

```powershell
node browser/build.mjs firefox          # browser/dist/firefox
node browser/build.mjs chromium         # browser/dist/chromium
node browser/build.mjs all --zip        # both, and a .zip of each
```

The manifest is `shared/manifest.json` with the browser's own `manifest.json` laid over it (top-level fields
replace the shared ones). For Chromium the build also turns `menus` into `contextMenus` and loads `shim.js` before
the shared scripts. Load the extension from `dist/<browser>`, and build again after changing a file.

## Source files (in `shared/`)

- `content.js`: the page scan (all frames, Shadow DOM, lazy loading, elements added later) and the buttons over items
- `inject.js`: runs in the page's own context; watches `MediaSource`, `fetch` and `XMLHttpRequest` to find the real
  source of `blob:` videos (an HLS/DASH manifest, segments, or a file read in byte ranges)
- `manifest.js`: reads HLS and DASH manifests: qualities, audio and subtitle tracks, duration, estimated size,
  encryption and DRM
- `background.js`: catching media and streams from the network, matching blobs to streams, per-tab lists, size
  queries, the badge, the context menu, download takeover, the native messages and the yt-dlp qualities
- `popup.*`: list, groups, filters, selection, downloading, deep scan, pasted links
- `options.*`: the settings page
- `settings.js`: setting defaults, reading and writing them, and the takeover rules
- `common.js`: type detection, address helpers and localization
- `group.js`, `icons.js`: grouping items and the icons the list and buttons draw
- `_locales/`: English and Turkish texts

## Tests

The pages in `shared/test/` hold the cases the extension must handle. Serve `shared/` with
`python -m http.server` and open them with the extension loaded:

- `scan.html`: what the scanner should find; the result is in `window.__found`
- `stream.html`: a fake HLS stream played with MediaSource and a DRM DASH manifest; read the result with
  `await window.__done`
- `deep.html`: a deep scan; `window.__found` after `await window.__deep(1)` or `__deep(2)`
- `group.test.js`: grouping and quality labels; run with `node browser/shared/test/group.test.js`
- `magnet.test.js`: which clicks on magnet links the app gets; run with `node browser/shared/test/magnet.test.js`
- `manifest.test.js`: the qualities of a playlist; run with `node browser/shared/test/manifest.test.js`
- `mn.py`, `popshot.py`: headless Firefox over Marionette with the extension installed temporarily from
  `dist/firefox`; `popshot.py` builds it first and screenshots the popup
