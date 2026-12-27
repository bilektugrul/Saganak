"use strict";

const $ = (id) => document.getElementById(id);
const FIELDS = Object.keys(DEFAULT_SETTINGS).filter((key) => !Array.isArray(DEFAULT_SETTINGS[key]));
let blocked = [];

function showBlocked() {
  const list = $("overlayBlocked");
  if (!blocked.length) {
    const none = document.createElement("li");
    none.className = "muted";
    none.textContent = i18n("optBlockedNone");
    list.replaceChildren(none);
    return;
  }
  list.replaceChildren(...blocked.map((host) => {
    const li = document.createElement("li");
    const remove = document.createElement("button");
    remove.type = "button";
    remove.textContent = "×";
    remove.title = i18n("optRemove");
    remove.onclick = () => {
      blocked = blocked.filter((h) => h !== host);
      showBlocked();
      save();
    };
    li.append(document.createTextNode(host), remove);
    return li;
  }));
}

function show(settings) {
  blocked = (settings.overlayBlocked || []).slice();
  showBlocked();
  for (const key of FIELDS) {
    const el = $(key);
    if (el.type === "checkbox") el.checked = settings[key];
    else el.value = String(settings[key]);
  }
  showSize();
}

function showSize() {
  $("customSize").hidden = $("overlaySize").value !== "custom";
  $("scaleValue").textContent = `${$("overlayScale").value}%`;
}

function read() {
  const settings = { overlayBlocked: blocked.slice() };
  for (const key of FIELDS) {
    const el = $(key);
    settings[key] = el.type === "checkbox" ? el.checked
      : typeof DEFAULT_SETTINGS[key] === "number" ? Math.max(0, Number(el.value) || 0)
      : el.value.trim();
  }
  return settings;
}

let timer = null;
async function save() {
  await saveSettings(read());
  $("saved").textContent = i18n("optSaved");
  clearTimeout(timer);
  timer = setTimeout(() => { $("saved").textContent = ""; }, 1500);
}

async function fillLanguages() {
  const languages = await (await fetch("languages.json")).json();
  $("language").append(...languages.map((l) => Object.assign(new Option(l.name, l.code), { lang: l.code })));
}

(async () => {
  await textsReady;
  localize(document);
  await fillLanguages();
  if (await onAndroid) {
    $("phoneTitle").textContent = i18n("optPhoneTitleAndroid");
    $("phoneHelp").textContent = i18n("optPhoneHelpAndroid");
    $("phoneAddress").placeholder = "127.0.0.1:48733";
  }
  show(await loadSettings());
  for (const key of FIELDS) $(key).addEventListener("change", save);
  $("overlaySize").addEventListener("change", showSize);
  $("overlayScale").addEventListener("input", showSize);
  $("phoneTest").onclick = async () => {
    $("phoneResult").textContent = i18n("optTesting");
    const res = await browser.runtime.sendMessage({ type: "phone-ping", settings: read() });
    $("phoneResult").textContent = res.ok ? i18n("optConnected", res.name, res.version) : i18n("optNotConnected", res.error);
  };
  browser.storage.onChanged.addListener((changes, area) => {
    if (area === "local" && changes.texts) location.reload();
    if (area === "local" && changes.settings) {
      blocked = ((changes.settings.newValue || {}).overlayBlocked || []).slice();
      showBlocked();
    }
  });
  $("reset").onclick = async () => {
    show(DEFAULT_SETTINGS);
    await save();
  };
})();
