"use strict";
const assert = require("node:assert");
const { sendTargets, sendMenu, clickedSend, sendErrorKey } = require("../devices.js");

const phone = { address: "192.168.1.23:48733", code: "123456" };
const pixel = { id: "ab12", name: "Pixel 9" };
const laptop = { id: "cd34", name: "Laptop" };

assert.deepStrictEqual(sendTargets([pixel, laptop], phone), [pixel, laptop]);
assert.deepStrictEqual(sendTargets([], phone), [{ id: null, name: null }]);
assert.deepStrictEqual(sendTargets(undefined, null), []);
assert.deepStrictEqual(sendTargets([{ name: "No id" }, null], null), []);

assert.deepStrictEqual(sendMenu([], "link"), []);
assert.deepStrictEqual(sendMenu(sendTargets([], phone), "link"), [{ id: "saganak-phone-link", message: "menuPhone" }]);
assert.deepStrictEqual(sendMenu([pixel], "media"), [{ id: "saganak-phone-media:ab12", message: "menuSendTo", name: "Pixel 9" }]);
assert.deepStrictEqual(sendMenu([pixel, laptop], "link"), [
  { id: "saganak-phone-link", message: "menuDevice" },
  { id: "saganak-phone-link:ab12", parentId: "saganak-phone-link", title: "Pixel 9" },
  { id: "saganak-phone-link:cd34", parentId: "saganak-phone-link", title: "Laptop" },
]);

assert.deepStrictEqual(clickedSend("saganak-phone-link:ab12"), { kind: "link", device: "ab12" });
assert.deepStrictEqual(clickedSend("saganak-phone-media"), { kind: "media", device: null });
assert.strictEqual(clickedSend("saganak-link"), null);
assert.strictEqual(clickedSend(3), null);

assert.strictEqual(sendErrorKey("device"), "errDevice");
assert.strictEqual(sendErrorKey("full"), "errDeviceFull");
assert.strictEqual(sendErrorKey("items"), null);
assert.strictEqual(sendErrorKey("constructor"), null);
