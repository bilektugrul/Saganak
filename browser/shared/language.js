"use strict";

/** The language to use, from `languages.json`: the chosen one, or the app's; null for the browser's own. */
function resolveLanguage(choice, app, languages) {
  if (choice === "browser") return null;
  return languages.find((l) => l.code === (choice || app)) || null;
}

const packed = async (path) => (await fetch(browser.runtime.getURL(path))).json();

const plain = (messages) => Object.fromEntries(Object.entries(messages).map(([key, m]) => [key, m.message]));

/** Whether the browser itself already shows these texts, so that no copy is needed. */
function browserShows(messages) {
  return Object.entries(messages).every(([key, text]) => text.includes("$") || browser.i18n.getMessage(key) === text);
}

let applying = Promise.resolve();

/** Puts the texts of the language in use where every page and content script finds them, one change after another. */
function applyLanguage() {
  applying = applying.catch(() => {}).then(storeTexts);
  return applying;
}

async function storeTexts() {
  const { settings, appLanguage, texts: old } = await browser.storage.local.get(["settings", "appLanguage", "texts"]);
  const language = resolveLanguage((settings || {}).language, appLanguage, await packed("languages.json"));
  const version = browser.runtime.getManifest().version;
  if (language && old && old.code === language.code && old.version === version) return;
  const load = async (folder) => plain(await packed(`_locales/${folder}/messages.json`));
  const messages = language && Object.assign(await load("en"), await load(language.folder));
  if (messages && !browserShows(messages)) {
    await browser.storage.local.set({ texts: { code: language.code, rtl: !!language.rtl, version, messages } });
  } else if (old) {
    await browser.storage.local.remove("texts");
  }
}

/** Remembers the app's language, told with its answer to a ping. */
async function keepAppLanguage(code) {
  if (!code) return;
  const { appLanguage } = await browser.storage.local.get("appLanguage");
  if (appLanguage !== code) await browser.storage.local.set({ appLanguage: code });
}

if (typeof module !== "undefined") module.exports = { resolveLanguage };
