# Sağanak for Chrome, Edge and Brave

The same extension as the Firefox one, built for Chromium browsers (Chrome 116 or newer). What it does and how it
talks to the app are in [the browser README](../README.md). This folder holds only what Chromium needs on top of the
shared source in `../firefox`:

- `sw.js`: runs the background script as a Manifest V3 service worker.
- `shim.js`: gives the shared code the `browser` and `browser.menus` names it uses, on top of `chrome`.
- `xml-lite.js`: reads DASH manifests, since a service worker has no `DOMParser`.

## Building

```powershell
node browser/build-chromium.mjs        # browser/dist/chromium
node browser/build-chromium.mjs --zip  # and browser/dist/saganak-chromium-<version>.zip
```

The script copies `../firefox` (without its manifest, README and tests) and this folder into `dist/chromium`, and
writes a Manifest V3 `manifest.json` from the Firefox one: the `key` below, `contextMenus` for `menus`, the service
worker as the background, `shim.js` before the content scripts and pages, and no Firefox-only settings. The version
is the Firefox manifest's, so both builds always carry the same number.

## Loading

Open `chrome://extensions` (`edge://extensions`, `brave://extensions`), turn on developer mode and choose
"Load unpacked" with `browser/dist/chromium`. After a rebuild, press the reload button on the extension's card.

The extension isn't in the Chrome Web Store yet, so it doesn't update itself: install a newer build the same way.
The `.zip` attached to each `ext-v<version>` release holds the same folder.

## The extension id

The public key in the manifest keeps the id fixed at `lpefabigiejpgoddmmbkjodonbkplnnb`, whichever folder the
extension is loaded from. The app writes that id into the `allowed_origins` of the native messaging host it
registers for Chrome, Edge, Brave and Chromium; a build with another key can't talk to the app.
