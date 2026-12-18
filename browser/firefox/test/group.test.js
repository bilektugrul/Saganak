"use strict";
const assert = require("node:assert");
const { groupItems, variantLabel } = require("../group.js");

const item = (name, size, kind = "video", host = "upload.wikimedia.org") => ({ name, size, kind, url: `https://${host}/${name}` });

const files = [
  item("Mouse_trap_1999_Animation.webm.1080p.vp9.webm", 567000),
  item("Mouse_trap_1999_Animation.webm.360p.mpeg4.mov", 530000),
  item("Mouse_trap_1999_Animation.webm.480p.vp9.webm", 163000),
  item("Other_clip.webm", 1000),
  item("Mouse_trap_1999_Animation.webm", 714000),
  item("File:Same.webm", 100, "video", "commons.wikimedia.org"),
  item("File:Same.webm?x", 200, "video", "commons.wikimedia.org"),
  item("poster.jpg", 2000, "image"),
  item("Mouse_trap_1999_Animation.webm.240p.vp9.webm", 60000, "video", "other.example"),
];
const groups = groupItems(files);
assert.strictEqual(groups.length, 6);
assert.strictEqual(groups[0].members.length, 4);
assert.strictEqual(groups[0].members[0].size, 714000);
assert.strictEqual(groups[1].key, files[3].url);
assert.strictEqual(variantLabel(files[0]), "1080p · WEBM");

const streams = groupItems([
  { name: "a.m3u8", kind: "stream", url: "https://x/a.m3u8" },
  { name: "a.m3u8", kind: "stream", url: "https://x/b/a.m3u8" },
]);
assert.strictEqual(streams.length, 2);
console.log("group tests passed");
