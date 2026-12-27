"use strict";
const assert = require("node:assert");
const { keepsInBrowser } = require("../keep.js");

assert.strictEqual(keepsInBrowser("https://example.org/a.zip#saganak-keep"), true);
assert.strictEqual(keepsInBrowser("https://example.org/a.zip"), false);
assert.strictEqual(keepsInBrowser("https://example.org/a.zip#saganak-keep-not"), false);
assert.strictEqual(keepsInBrowser(null), false);
assert.strictEqual(keepsInBrowser(undefined), false);
