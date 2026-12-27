"use strict";
const assert = require("node:assert");
const { keepsInBrowser, refusalKey, reachedApp } = require("../keep.js");

assert.strictEqual(keepsInBrowser("https://example.org/a.zip#saganak-keep"), true);
assert.strictEqual(keepsInBrowser("https://example.org/a.zip"), false);
assert.strictEqual(keepsInBrowser("https://example.org/a.zip#saganak-keep-not"), false);
assert.strictEqual(keepsInBrowser(null), false);
assert.strictEqual(keepsInBrowser(undefined), false);

assert.strictEqual(refusalKey("full"), "errFull");
assert.strictEqual(refusalKey("reply"), "errReply");
assert.strictEqual(refusalKey("timeout"), null);
assert.strictEqual(refusalKey("constructor"), null);
assert.strictEqual(refusalKey(null), null);

assert.strictEqual(reachedApp("items"), true);
assert.strictEqual(reachedApp("reply"), true);
assert.strictEqual(reachedApp("start"), false);
assert.strictEqual(reachedApp("timeout"), false);
assert.strictEqual(reachedApp(null), false);
