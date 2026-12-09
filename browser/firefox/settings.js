"use strict";

const DEFAULT_SETTINGS = {
  takeover: true,
  takeoverExtensions: [
    ...KIND_EXTENSIONS.archive,
    ...KIND_EXTENSIONS.program,
    ...KIND_EXTENSIONS.video.filter((e) => e !== "ts"),
    ...KIND_EXTENSIONS.audio,
  ].join(" "),
  takeoverMinSizeMb: 0,
  takeoverExcluded: "",
  popupMinSize: 0,
  popupMinDim: 0,
  deepDepth: 1,
  deepMaxPages: 50,
};

async function loadSettings() {
  const { settings } = await browser.storage.local.get("settings");
  return Object.assign({}, DEFAULT_SETTINGS, settings);
}

function saveSettings(settings) {
  return browser.storage.local.set({ settings });
}

function wordList(text) {
  return (text || "").toLowerCase().split(/[\s,;]+/).map((w) => w.replace(/^\.+/, "")).filter(Boolean);
}

/** Alan adı listede ya da listedekinin alt alanı mı. */
function hostListed(host, list) {
  return wordList(list).some((d) => host === d || host.endsWith("." + d));
}

/**
 * Firefox'un başlattığı indirme Sağanak'a devredilsin mi. [download]: `downloads.DownloadItem`;
 * [bypassUntil]: kullanıcı Alt ya da Shift ile tıkladıysa bu zamana kadar devralınmaz.
 */
function shouldTakeOver(download, settings, ownId, now = Date.now(), bypassUntil = 0) {
  if (!settings.takeover || download.byExtensionId === ownId || now < bypassUntil) return false;
  const url = download.finalUrl || download.url || "";
  if (!/^https?:/i.test(url)) return false;
  let host;
  try { host = new URL(url).hostname; } catch (e) { return false; }
  if (hostListed(host, settings.takeoverExcluded)) return false;
  const name = (download.filename || "").split(/[\\/]/).pop();
  const dot = name.lastIndexOf(".");
  const ext = extensionOf(url) || (dot > 0 ? name.substring(dot + 1).toLowerCase() : "");
  if (!wordList(settings.takeoverExtensions).includes(ext)) return false;
  const min = Number(settings.takeoverMinSizeMb) * 1024 * 1024;
  return !(min > 0 && download.totalBytes > 0 && download.totalBytes < min);
}
