"use strict";
const assert = require("node:assert");
const { clickedMagnet, takesMagnets } = require("../magnet.js");

const magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
const click = (href, more) => Object.assign({
  isTrusted: true, button: 0,
  composedPath: () => [{ tagName: "SPAN" }, { tagName: "A", href }, { tagName: "BODY" }],
}, more);

assert.strictEqual(clickedMagnet(click(magnet)), magnet);
assert.strictEqual(clickedMagnet(click(magnet, { isTrusted: false })), null);
assert.strictEqual(clickedMagnet(click(magnet, { ctrlKey: true })), null);
assert.strictEqual(clickedMagnet(click(magnet, { defaultPrevented: true })), null);
assert.strictEqual(clickedMagnet(click("https://example.org/a.torrent")), null);
assert.strictEqual(clickedMagnet(click(magnet, { composedPath: () => [{ tagName: "BUTTON" }] })), null);

assert.strictEqual(takesMagnets({ takeover: true }, { torrent: true }), true);
assert.strictEqual(takesMagnets({ takeover: true }, { torrent: true, leaveMagnets: true }), false);
assert.strictEqual(takesMagnets({ takeover: false }, { torrent: true }), false);
assert.strictEqual(takesMagnets({ takeover: true }, { ffmpeg: true }), false);
assert.strictEqual(takesMagnets({ takeover: true }, null), false);
console.log("magnet tests passed");
