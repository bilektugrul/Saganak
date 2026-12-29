"use strict";
const assert = require("node:assert");
Object.assign(globalThis, { resolveUrl: (url, base) => new URL(url, base).href, i18n: (key) => key, decimal: (n) => String(n) });
const { parseManifest } = require("../manifest.js");

const qualities = (entries) => {
  const lines = entries.map(([size, url, bandwidth]) => `#EXT-X-STREAM-INF:BANDWIDTH=${bandwidth || 1000},RESOLUTION=${size}\n${url}`);
  return parseManifest(`#EXTM3U\n${lines.join("\n")}\n`, "https://cdn.example/play.m3u8").variants.map((v) => `${v.height} ${v.url.slice(20)}`);
};
const all = (url) => [["854x480", url], ["1280x720", url], ["1920x1080", url]];

assert.deepStrictEqual(qualities(all("720p.m3u8")), ["720 720p.m3u8"]);
assert.deepStrictEqual(qualities(all("v/480p/index.m3u8")), ["480 v/480p/index.m3u8"]);
assert.deepStrictEqual(qualities(all("index.m3u8")), ["1080 index.m3u8"]);
assert.deepStrictEqual(qualities(all("1720p.m3u8")), ["1080 1720p.m3u8"]);
assert.deepStrictEqual(qualities([["854x480", "480p.m3u8"], ["1280x720", "720p.m3u8"]]), ["720 720p.m3u8", "480 480p.m3u8"]);
console.log("manifest tests passed");
