"use strict";
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const shared = path.join(__dirname, "..");
const read = (file) => JSON.parse(fs.readFileSync(path.join(shared, file), "utf8"));

/** The language scripts in a browser that shows `own`, with `stored` in its storage. */
async function start(own, stored) {
  const texts = read(`_locales/${own}/messages.json`);
  const listeners = [];
  const changed = (changes) => listeners.forEach((fn) => fn(changes, "local"));
  const browser = {
    i18n: { getMessage: (key, subs = []) => (texts[key] ? texts[key].message.replace(/\$(\d)/g, (m, n) => subs[n - 1]) : "") },
    runtime: { getManifest: () => ({ version: "1.0" }), getURL: (file) => file },
    storage: {
      onChanged: { addListener: (fn) => listeners.push(fn) },
      local: {
        get: async () => ({ ...stored }),
        set: async (values) => {
          Object.assign(stored, values);
          changed(Object.fromEntries(Object.entries(values).map(([key, newValue]) => [key, { newValue }])));
        },
        remove: async (key) => {
          delete stored[key];
          changed({ [key]: {} });
        },
      },
    },
  };
  const context = vm.createContext({ browser, fetch: async (file) => ({ json: async () => read(file) }) });
  for (const file of ["i18n.js", "language.js"]) vm.runInContext(fs.readFileSync(path.join(shared, file), "utf8"), context, { filename: file });
  await vm.runInContext("textsReady", context);
  return { stored, run: (code) => vm.runInContext(code, context) };
}

for (const folder of fs.readdirSync(path.join(shared, "_locales"))) {
  for (const [key, { message }] of Object.entries(read(`_locales/${folder}/messages.json`))) {
    assert.doesNotMatch(message, /\$[\w@]+\$/, `Chrome reads a name between two dollar signs: ${folder} ${key}`);
  }
}

(async () => {
  let ext = await start("en", {});
  assert.strictEqual(ext.run('i18n("copied", 3)'), read("_locales/en/messages.json").copied.message.replace("$1", "3"));

  await ext.run('keepAppLanguage("tr")');
  await ext.run("applyLanguage()");
  const turkish = read("_locales/tr/messages.json");
  assert.strictEqual(ext.stored.texts.code, "tr");
  assert.strictEqual(ext.run('i18n("copied", 3)'), turkish.copied.message.replace("$1", "3"), "follows the app");
  assert.strictEqual(ext.run('i18n("no such text")'), "no such text");

  ext.stored.settings = { language: "browser" };
  await ext.run("applyLanguage()");
  assert.strictEqual(ext.stored.texts, undefined, "the browser's own needs no copy");
  assert.strictEqual(ext.run('i18n("optRemove")'), read("_locales/en/messages.json").optRemove.message);

  ext = await start("tr", { appLanguage: "tr" });
  await ext.run("applyLanguage()");
  assert.strictEqual(ext.stored.texts, undefined, "nor does a language the browser already shows");

  ext = await start("tr", { appLanguage: "tr", settings: { language: "en" } });
  await ext.run("applyLanguage()");
  assert.strictEqual(ext.run('i18n("optRemove")'), read("_locales/en/messages.json").optRemove.message);

  ext = await start("en", { settings: { language: "tr" } });
  const first = ext.run("applyLanguage()");
  ext.stored.settings = { language: "en" };
  await Promise.all([first, ext.run("applyLanguage()")]);
  assert.strictEqual(ext.stored.texts, undefined, "the last choice of two quick ones stays");

  ext = await start("en", { appLanguage: "xx" });
  await ext.run("applyLanguage()");
  assert.strictEqual(ext.stored.texts, undefined, "an unknown language leaves the browser's");
  console.log("language tests passed");
})().catch((e) => { console.error(e); process.exit(1); });
