# Sağanak for Chrome, Edge and Brave

The same extension as [the Firefox one](../firefox/README.md), built for Chromium browsers. Only the pieces that
differ live here: `sw.js` runs the background as a service worker, `shim.js` gives the shared code the `browser`
and `browser.menus` names it uses, and `xml-lite.js` reads DASH manifests where a service worker has no `DOMParser`.

Build it with `node browser/build-chromium.mjs` (add `--zip` for a release archive); the result is in
`browser/dist/chromium`. Install it from `chrome://extensions` (or `edge://extensions`, `brave://extensions`):
turn on developer mode and choose "Load unpacked" with that folder.

The public key in the manifest keeps the extension id fixed (`lpefabigiejpgoddmmbkjodonbkplnnb`); the desktop app
allows that id when it registers its native messaging host for Chrome, Edge, Brave and Chromium.
