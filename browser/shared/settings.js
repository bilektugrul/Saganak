"use strict";

const DEFAULT_SETTINGS = {
  // Empty for the app's language, "browser" for the browser's, or a code from languages.json.
  language: "",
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
  overlayPosition: "outer",
  overlayHideFullscreen: false,
  overlayBadge: true,
  overlaySize: "normal",
  overlayScale: 100,
  overlayLabel: true,
  overlayBlocked: [],
  phoneAddress: "",
  phoneCode: "",
};

async function loadSettings() {
  const { settings } = await browser.storage.local.get("settings");
  return Object.assign({}, DEFAULT_SETTINGS, settings);
}

function saveSettings(settings) {
  return browser.storage.local.set({ settings });
}

/** If the "address:port code" text shown on the phone is pasted into one field, it's split in two. */
function phoneTarget(settings) {
  let address = (settings.phoneAddress || "").trim();
  let code = (settings.phoneCode || "").trim();
  const pasted = address.match(/^(\S+)\s+(\d{6})$/);
  if (pasted) [, address, code] = pasted;
  address = address.replace(/^https?:\/\//i, "").replace(/\/+$/, "");
  if (address && !/:\d+$/.test(address)) address += ":48733";
  return address && code ? { address, code } : null;
}

/** In Firefox on Android the app is on the same phone: if no address is entered, the phone's own link receiver is used. */
function localTarget(settings) {
  return phoneTarget(Object.assign({}, settings, { phoneAddress: settings.phoneAddress || "127.0.0.1" }));
}

/** Firefox on Android has no native messaging and no context menu. */
const onAndroid = browser.runtime.getPlatformInfo().then((info) => info.os === "android").catch(() => false);

function wordList(text) {
  return (text || "").toLowerCase().split(/[\s,;]+/).map((w) => w.replace(/^\.+/, "")).filter(Boolean);
}

/** Whether the domain is in the list or a subdomain of one in it. */
function hostListed(host, list) {
  return wordList(list).some((d) => host === d || host.endsWith("." + d));
}

/**
 * Whether a download Firefox started should be handed to Sağanak. [download]: `downloads.DownloadItem`;
 * [bypassUntil]: if the user clicked with Alt or Shift, nothing is taken over until this time.
 */
function shouldTakeOver(download, settings, ownId, now = Date.now(), bypassUntil = 0, torrents = false) {
  if (!settings.takeover || download.byExtensionId === ownId || now < bypassUntil) return false;
  const url = download.finalUrl || download.url || "";
  if (!/^https?:/i.test(url)) return false;
  let host;
  try { host = new URL(url).hostname; } catch (e) { return false; }
  if (hostListed(host, settings.takeoverExcluded)) return false;
  const name = (download.filename || "").split(/[\\/]/).pop();
  const dot = name.lastIndexOf(".");
  const ext = extensionOf(url) || (dot > 0 ? name.substring(dot + 1).toLowerCase() : "");
  if (torrents && (ext === "torrent" || download.mime === "application/x-bittorrent")) return true;
  if (!wordList(settings.takeoverExtensions).includes(ext)) return false;
  const min = Number(settings.takeoverMinSizeMb) * 1024 * 1024;
  return !(min > 0 && download.totalBytes > 0 && download.totalBytes < min);
}
