# Sağanak for Firefox

This folder holds only what is Firefox's own: its manifest fields (`manifest.json`: the add-on id
`saganak@dev.saganak`, the minimum Firefox version, the update address and the background scripts). The code is in
`../shared`. What the extension does, how it talks to the app and what each file holds are in
[the browser README](../README.md).

Build it with `node browser/build.mjs firefox`; the result is in `browser/dist/firefox`.

## Loading temporarily

1. Open `about:debugging#/runtime/this-firefox`.
2. Choose `browser/dist/firefox/manifest.json` with "Load Temporary Add-on…" (build first; after a change, build
   again and press "Reload").
3. Open a page and press the Sağanak button in the toolbar; the badge shows how many items were found.

The extension is removed when Firefox closes. You may need to turn on its "Access your data for all websites"
permission (`about:addons` → Sağanak → Permissions). If the extension's permissions changed, reload it from
`about:debugging`.

## Permanent install and updates

Firefox installs only extensions signed by Mozilla permanently. Sağanak is signed without a store listing
("unlisted", id `saganak@dev.saganak`, Firefox 128 or newer). Updates come from this repository's GitHub releases:
the manifest's `update_url` points to `browser/updates.json`, which Firefox reads once a day before installing a new
version itself (the repository must be public).

For the first install, or to move from an old version without an update address, install the `.xpi` once by hand:
`about:addons` → gear → "Install Add-on From File…". To update without waiting, use "Check for Updates" in the same
menu.

## Releasing a version

Get an API key at https://addons.mozilla.org/developers/addon/api/key/, then:

```powershell
$env:WEB_EXT_API_KEY='<JWT issuer>'; $env:WEB_EXT_API_SECRET='<JWT secret>'
node browser/release.mjs 0.3.1
```

The script writes the version into `shared/manifest.json`, builds both browsers, has Mozilla sign the Firefox build,
puts it at `browser/dist/saganak-<version>.xpi`, packs `browser/dist/saganak-chromium-<version>.zip` and adds the
`.xpi` to `browser/updates.json`. AMO's upload id is kept in this folder (`.amo-upload-uuid`, not in git). Then:

1. Create a GitHub release tagged `ext-v<version>` and attach the `.xpi` and the `.zip` (the script prints the `gh`
   command).
2. Commit and push the `shared/manifest.json` and `updates.json` changes.

If signing stays in review and the command times out, download the `.xpi` from AMO, put it at
`browser/dist/saganak-<version>.xpi` and run `node browser/release.mjs <version> --no-sign`.

## Firefox on Android

Android has no native messaging and no context menu. The extension sends links to the link receiver of Sağanak on
the same phone (`127.0.0.1:48733`): turn on Settings → Remote control → "Receive links from computer" in the app
and enter the code shown there in the extension's options; the address can stay empty. The buttons over items and the list work as on the
computer. Regular Firefox for Android doesn't install a self-distributed `.xpi`; that needs a listing on AMO or
Firefox Nightly with a custom add-on collection.
