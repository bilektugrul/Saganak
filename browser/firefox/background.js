"use strict";

/** Sekme kimliği → { page, title, items: Map<url, item> } */
const tabs = new Map();

/** Ağdan yakalanan resimlerin en küçük boyutu; simge ve izleme pikselleri listeyi doldurmasın. */
const MIN_NETWORK_IMAGE = 40 * 1024;
/** HLS/DASH parçaları tek tek listelenmez; akış manifestleri listelenir. */
const SEGMENT = /\.(ts|m4s|m4v|m4a|aac|cmfv|cmfa|vtt)(\?|$)|\/seg(ment)?[-_]?\d+|[?&](range|bytestart)=/i;

function tabState(tabId) {
  let t = tabs.get(tabId);
  if (!t) {
    t = { page: "", title: "", items: new Map() };
    tabs.set(tabId, t);
  }
  return t;
}

function upsert(tabId, item) {
  const t = tabState(tabId);
  const old = t.items.get(item.url);
  if (old) {
    // Sayfa ve ağdan gelen bilgiler birleştirilir; dolu alanlar korunur.
    for (const [k, v] of Object.entries(item)) if (v != null && v !== "" && v !== 0 && (old[k] == null || old[k] === "" || old[k] === 0)) old[k] = v;
    if (item.source === "network" && old.source === "page") old.source = "both";
    return;
  }
  if (!item.kind) item.kind = kindOf(item.url, item.mime) || "other";
  if (!item.name) item.name = fileNameOf(item.url);
  t.items.set(item.url, item);
  if (item.size == null && !item.url.startsWith("blob:")) sizeQueue.push({ tabId, url: item.url });
  pumpSizes();
  updateBadge(tabId);
}

function updateBadge(tabId) {
  const t = tabs.get(tabId);
  const n = t ? [...t.items.values()].filter((i) => i.kind !== "image" || !i.small).length : 0;
  browser.action.setBadgeText({ tabId, text: n ? String(n > 999 ? "999+" : n) : "" }).catch(() => {});
  browser.action.setBadgeBackgroundColor({ tabId, color: "#3D6BFF" }).catch(() => {});
}

// --- Boyut sorguları (HEAD) ---

const sizeQueue = [];
let sizeActive = 0;
const SIZE_CONCURRENCY = 4;

function pumpSizes() {
  while (sizeActive < SIZE_CONCURRENCY && sizeQueue.length) {
    const job = sizeQueue.shift();
    const t = tabs.get(job.tabId);
    const item = t && t.items.get(job.url);
    if (!item || item.size != null) continue;
    sizeActive++;
    fetch(job.url, { method: "HEAD", credentials: "include", referrer: t.page || undefined })
      .then((resp) => {
        const len = parseInt(resp.headers.get("content-length") || "", 10);
        item.size = Number.isFinite(len) ? len : -1;
        const mime = resp.headers.get("content-type");
        if (mime && !item.mime) item.mime = mime.split(";")[0];
        const kind = kindOfMime(mime);
        if (kind && (item.kind === "other" || !item.kind)) item.kind = kind;
        const disposition = resp.headers.get("content-disposition");
        if (disposition) item.name = fileNameOf(job.url, disposition);
      })
      .catch(() => { item.size = -1; })
      .finally(() => {
        sizeActive--;
        pumpSizes();
      });
  }
}

// --- Ağ dinleme ---

function header(headers, name) {
  const h = headers && headers.find((x) => x.name.toLowerCase() === name);
  return h ? h.value : null;
}

browser.webRequest.onHeadersReceived.addListener(
  (details) => {
    if (details.tabId < 0 || details.statusCode >= 400) return;
    const mime = header(details.responseHeaders, "content-type");
    const disposition = header(details.responseHeaders, "content-disposition");
    const length = parseInt(header(details.responseHeaders, "content-length") || "", 10);
    const attachment = disposition && /attachment/i.test(disposition);
    let kind = kindOf(details.url, mime);
    if (!kind && !attachment) return;
    if (kind === "image" && details.type === "image" && !(length >= MIN_NETWORK_IMAGE)) return;
    if (kind !== "stream" && SEGMENT.test(details.url) && (kind === "video" || kind === "audio" || !kind)) return;
    if (details.type === "main_frame" && !attachment && kind !== "video" && kind !== "audio") return;
    upsert(details.tabId, {
      url: details.url.split("#")[0],
      kind: kind || "other",
      mime: mime ? mime.split(";")[0] : null,
      size: Number.isFinite(length) ? length : null,
      name: fileNameOf(details.url, disposition),
      source: "network",
    });
  },
  { urls: ["<all_urls>"], types: ["media", "image", "xmlhttprequest", "object", "sub_frame", "main_frame", "other"] },
  ["responseHeaders"],
);

// --- Sekme yaşam döngüsü ---

browser.tabs.onUpdated.addListener((tabId, change, tab) => {
  if (change.status === "loading" && change.url) {
    tabs.set(tabId, { page: change.url, title: tab.title || "", items: new Map() });
    updateBadge(tabId);
  }
  if (change.title) tabState(tabId).title = change.title;
});
browser.tabs.onRemoved.addListener((tabId) => tabs.delete(tabId));

// --- Mesajlar ---

browser.runtime.onMessage.addListener((msg, sender) => {
  switch (msg.type) {
    case "found": {
      const tabId = sender.tab && sender.tab.id;
      if (tabId == null) return undefined;
      const t = tabState(tabId);
      if (sender.frameId === 0) {
        t.page = msg.page;
        t.title = msg.title;
      }
      for (const item of msg.items) upsert(tabId, item);
      return undefined;
    }
    case "list": {
      const t = tabs.get(msg.tabId);
      return Promise.resolve({
        page: t ? t.page : "",
        title: t ? t.title : "",
        items: t ? [...t.items.values()] : [],
      });
    }
    case "rescan":
      return browser.tabs.sendMessage(msg.tabId, { type: "rescan" }).catch(() => {});
    case "autoscroll":
      return browser.tabs.sendMessage(msg.tabId, { type: "autoscroll" }, { frameId: 0 }).catch(() => ({ ok: false }));
    case "download":
      return downloadWithFirefox(msg.items, msg.folder);
  }
  return undefined;
});

/** Sağanak köprüsü (E2) gelene kadar seçilenler Firefox'un indiricisiyle indirilir. */
async function downloadWithFirefox(items, folder) {
  const safeFolder = (folder || "").replace(/[\\/:*?"<>|]+/g, " ").trim().slice(0, 80);
  let started = 0;
  for (const item of items) {
    if (item.url.startsWith("blob:")) continue;
    const name = (item.name || fileNameOf(item.url)).replace(/[\\/:*?"<>|]+/g, "_");
    try {
      await browser.downloads.download({
        url: item.url,
        filename: safeFolder ? `${safeFolder}/${name}` : name,
        conflictAction: "uniquify",
        saveAs: false,
      });
      started++;
    } catch (e) {
      console.warn("Sağanak: indirilemedi", item.url, e);
    }
  }
  return { started };
}
