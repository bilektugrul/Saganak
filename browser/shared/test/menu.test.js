"use strict";
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const shared = path.join(__dirname, "..");
const texts = JSON.parse(fs.readFileSync(path.join(shared, "_locales/en/messages.json"), "utf8"));
const TAB = 7;

/** The background script with a browser that answers only what a click in the context menu needs. */
function start(answer) {
  const badges = [];
  const listeners = {};
  const stored = { devices: [{ id: "ab12", name: "Pixel 9" }] };
  const known = {
    "runtime.getPlatformInfo": async () => ({ os: "win" }),
    "runtime.getManifest": () => ({ version: "1.0" }),
    "runtime.sendNativeMessage": async (host, message) => answer(message),
    "i18n.getMessage": (key, subs = []) => (texts[key] ? texts[key].message.replace(/\$(\d)/g, (m, n) => subs[n - 1]) : ""),
    "storage.local.get": async () => stored,
    "storage.session.get": async () => ({}),
    "tabs.query": async () => [{ id: TAB }],
    "tabs.get": async () => ({ id: TAB, url: "https://example.org/" }),
    "cookies.getAll": async () => [],
    "downloads.download": async () => { throw new Error("no"); },
    "action.setBadgeText": async ({ text }) => { badges.push(text); },
  };
  const api = (name) => new Proxy(function () {}, {
    get: (target, key) => {
      if (typeof key === "symbol" || key === "then") return undefined;
      const full = name ? `${name}.${key}` : key;
      if (key === "addListener") return (fn) => { (listeners[name] ||= []).push(fn); };
      return known[full] || api(full);
    },
    apply: async () => undefined,
  });
  const context = vm.createContext({
    browser: api(""), console: { warn() {}, log() {} }, navigator: { userAgent: "test" }, fetch: async () => { throw new Error("offline"); },
    URL, URLSearchParams, AbortController, TextDecoder, TextEncoder, setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0, clearInterval() {},
  });
  const { scripts } = JSON.parse(fs.readFileSync(path.join(shared, "../firefox/manifest.json"), "utf8")).background;
  for (const file of scripts) vm.runInContext(fs.readFileSync(path.join(shared, file), "utf8"), context, { filename: file });
  return {
    badges,
    click: (menuItemId, linkUrl = "https://example.org/a.zip") =>
      listeners["menus.onClicked"][0]({ menuItemId, linkUrl, pageUrl: "https://example.org/" }, { id: TAB, title: "Page" }),
    ask: (msg) => listeners["runtime.onMessage"][0](msg, {}),
  };
}

const failure = (bg) => bg.ask({ type: "take-failure", tabId: TAB });

(async () => {
  let bg = start((m) => (m.type === "sendTo" ? { ok: false, error: "full" } : { ok: true }));
  await bg.click("saganak-phone-link:ab12");
  assert.strictEqual(bg.badges.at(-1), "!");
  assert.strictEqual(await failure(bg), "Couldn't send to Pixel 9: too much already waits for it");
  assert.strictEqual(bg.badges.at(-1), "", "the badge goes once it was read");
  assert.strictEqual(await failure(bg), null);

  bg = start(() => { throw new Error("no helper"); });
  await bg.click("saganak-phone-link:ab12");
  assert.strictEqual(await failure(bg), "Couldn't send to Pixel 9: no helper");

  await bg.click("saganak-link");
  assert.strictEqual(await failure(bg), "Couldn't download: no helper", "the browser couldn't download it either");

  let reply = { ok: false, error: "items" };
  bg = start(() => reply);
  await bg.click("saganak-link");
  assert.strictEqual(bg.badges.at(-1), "!");
  reply = { ok: true, pending: true };
  await bg.click("saganak-link");
  assert.strictEqual(bg.badges.at(-1), "", "a later send that works takes the warning away");
  assert.strictEqual(await failure(bg), null);

  await bg.click("saganak-phone-link:ab12");
  assert.strictEqual(await failure(bg), null);
  console.log("menu tests passed");
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
