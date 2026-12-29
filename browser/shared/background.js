"use strict";

/** Tab id → { page, title, items: Map<url, item> } */
const tabs = new Map();

/** Smallest size of images caught from the network; icons and tracking pixels shouldn't fill the list. */
const MIN_NETWORK_IMAGE = 40 * 1024;
/** HLS/DASH segments aren't listed one by one; stream manifests are listed. */
const SEGMENT = /\.(ts|m4s|m4v|m4a|aac|cmfv|cmfa|vtt)(\?|$)|\/seg(ment)?[-_]?\d+|[?&](range|bytestart)=/i;

function newTab(page = "", title = "") {
  return {
    page, title, items: new Map(),
    // The document in the top frame, and what was found before the address changed, until it is known whether it is
    // still the same document.
    document: null, held: null,
    // Stream resolution: manifests, master-child playlist relations, segment → playlist index, MediaSources.
    streams: { manifests: new Map(), parents: new Map(), segmentIndex: new Map(), sources: new Map(), fetching: new Set(), appended: new Set(), last: null, aliases: new Map() },
    // Frame address → subtitles of the player in that frame.
    subtitles: new Map(),
    // Why the last send from the context menu failed, until the popup shows it.
    failure: null,
  };
}

/** Subtitles in the frame where the stream plays; if the frame is unknown and only one player on the page has subtitles, those. */
function subtitlesFor(t, item) {
  const own = item.referer && t.subtitles.get(item.referer);
  if (own && own.length) return own;
  const all = [...t.subtitles.values()].filter((l) => l.length);
  return all.length === 1 ? all[0] : [];
}

/** What can be chosen in a stream: audio track names and subtitles. */
function trackOptions(t, item) {
  if (item.kind !== "stream") return { audio: [], subtitles: [] };
  const audio = (item.audioTracks || []).filter((a) => a.url).map((a) => a.label).filter(Boolean);
  return { audio: [...new Set(audio)], subtitles: subtitlesFor(t, item) };
}

/** A key matching addresses of the same file requested from different servers and with different queries. */
function aliasKey(url) {
  try { return new URL(url).pathname; } catch (e) { return url; }
}

function tabState(tabId) {
  let t = tabs.get(tabId);
  if (!t) {
    t = newTab();
    tabs.set(tabId, t);
  }
  markDirty(tabId);
  return t;
}

// --- Persistence ---
// The background script is shut down when idle and everything in memory is lost; what's found is kept in session storage.

const dirty = new Set();
let saveTimer = null;

function markDirty(tabId) {
  dirty.add(tabId);
  if (!saveTimer) saveTimer = setTimeout(saveDirty, 400);
}

function serialize(t) {
  const s = t.streams;
  return {
    page: t.page,
    title: t.title,
    document: t.document,
    items: [...t.items.values()],
    streams: {
      manifests: [...s.manifests.keys()],
      parents: [...s.parents],
      segmentIndex: [...s.segmentIndex],
      sources: [...s.sources],
      appended: [...s.appended],
      last: s.last,
      aliases: [...s.aliases],
    },
    subtitles: [...t.subtitles],
    failure: t.failure,
  };
}

function deserialize(data) {
  const t = newTab(data.page, data.title);
  for (const item of data.items || []) t.items.set(item.url, item);
  const s = data.streams || {};
  for (const url of s.manifests || []) t.streams.manifests.set(url, true);
  t.streams.parents = new Map(s.parents || []);
  t.streams.segmentIndex = new Map(s.segmentIndex || []);
  t.streams.sources = new Map(s.sources || []);
  t.streams.appended = new Set(s.appended || []);
  t.streams.last = s.last || null;
  t.streams.aliases = new Map(s.aliases || []);
  t.subtitles = new Map(data.subtitles || []);
  t.failure = data.failure || null;
  t.document = data.document || null;
  return t;
}

/** Adds what was found later in the same document to what was found before. */
function joinTab(before, later) {
  for (const [url, item] of later.items) if (!before.items.has(url)) before.items.set(url, item);
  for (const [key, value] of Object.entries(later.streams)) {
    if (value instanceof Map) for (const [k, v] of value) before.streams[key].set(k, v);
    else if (value instanceof Set) for (const v of value) before.streams[key].add(v);
    else if (value) before.streams[key] = value;
  }
  for (const [page, list] of later.subtitles) before.subtitles.set(page, list);
  return Object.assign(before, { page: later.page, title: later.title, failure: later.failure });
}

async function saveDirty() {
  saveTimer = null;
  const ids = [...dirty];
  dirty.clear();
  const values = {};
  const gone = [];
  for (const id of ids) {
    const t = tabs.get(id);
    if (t) values[`tab:${id}`] = serialize(t);
    else gone.push(`tab:${id}`);
  }
  try {
    if (Object.keys(values).length) await browser.storage.session.set(values);
    if (gone.length) await browser.storage.session.remove(gone);
  } catch (e) {
    console.warn("Sağanak: could not save the list", e);
  }
}

const ready = (async () => {
  try {
    const [stored, open] = await Promise.all([browser.storage.session.get(null), browser.tabs.query({})]);
    const alive = new Set(open.map((x) => x.id));
    const stale = [];
    for (const [key, data] of Object.entries(stored)) {
      if (!key.startsWith("tab:")) continue;
      const id = Number(key.slice(4));
      if (!alive.has(id)) { stale.push(key); continue; }
      if (!tabs.has(id)) tabs.set(id, deserialize(data));
    }
    if (stale.length) await browser.storage.session.remove(stale);
  } catch (e) {
    console.warn("Sağanak: could not read the saved list", e);
  }
})();

function upsert(tabId, item) {
  const t = tabState(tabId);
  // Child playlists (qualities) whose master is known and stream segments don't become separate items.
  if (item.kind === "stream" && t.streams.parents.has(item.url)) return;
  if (t.streams.segmentIndex.has(item.url) || t.streams.appended.has(item.url)) return;
  const old = t.items.get(item.url);
  if (old) {
    // Information from the page and the network is merged; filled fields are kept.
    for (const [k, v] of Object.entries(item)) if (v != null && v !== "" && v !== 0 && (old[k] == null || old[k] === "" || old[k] === 0)) old[k] = v;
    if (item.source === "network" && old.source === "page") old.source = "both";
    return;
  }
  if (item.url.startsWith("blob:")) {
    // If a blob whose source was found earlier shows up on the page later, it's linked directly.
    for (const src of t.streams.sources.values()) if (src.blob === item.url && src.linked) item.resolved = src.linked;
  }
  if (!item.kind) item.kind = kindOf(item.url, item.mime) || "other";
  if (!item.name) item.name = fileNameOf(item.url);
  t.items.set(item.url, item);
  if (item.kind === "stream") {
    if (!t.streams.manifests.has(item.url)) fetchManifest(tabId, item.url);
  } else if (item.size == null && !item.url.startsWith("blob:")) {
    sizeQueue.push({ tabId, url: item.url });
  }
  pumpSizes();
  updateBadge(tabId);
}

function updateBadge(tabId) {
  const t = tabs.get(tabId);
  const n = t ? [...t.items.values()].filter((i) => !i.resolved).length : 0;
  const failed = !!(t && t.failure);
  browser.action.setBadgeText({ tabId, text: failed ? "!" : n ? String(n > 999 ? "999+" : n) : "" }).catch(() => {});
  browser.action.setBadgeBackgroundColor({ tabId, color: failed ? "#BA1A1A" : "#3D6BFF" }).catch(() => {});
}

function setFailure(tabId, text) {
  tabState(tabId).failure = text;
  updateBadge(tabId);
}

/** The failure the badge stands for; it is told once. */
function takeFailure(tabId) {
  const t = tabs.get(tabId);
  const text = t ? t.failure : null;
  if (text) setFailure(tabId, null);
  return text;
}

// --- Size queries (HEAD) ---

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
        markDirty(job.tabId);
        sizeActive--;
        pumpSizes();
      });
  }
}

// --- Network listening ---

function header(headers, name) {
  const h = headers && headers.find((x) => x.name.toLowerCase() === name);
  return h ? h.value : null;
}

browser.webRequest.onHeadersReceived.addListener(
  (details) => {
    if (details.tabId < 0 || details.statusCode >= 400) return;
    ready.then(() => onResponse(details));
  },
  { urls: ["<all_urls>"], types: ["media", "image", "xmlhttprequest", "object", "sub_frame", "main_frame", "other"] },
  ["responseHeaders"],
);

/** Lists the file in the page data that a request played from a worker belongs to; false if it belongs to none. */
function workerAlias(details) {
  const t = tabState(details.tabId);
  const alias = t.streams.aliases.get(aliasKey(details.url));
  if (!alias) return false;
  const name = `${(alias.title || t.title || "video").replace(/[\\/:*?"<>|]+/g, " ").trim()}.mp4`;
  upsert(details.tabId, { url: alias.url, kind: "video", source: "network", via: "mse", name, width: alias.width, height: alias.height, referer: details.documentUrl || t.page || null });
  const item = t.items.get(alias.url);
  if (item) {
    item.aliasId = alias.id || "";
    item.aliasDuration = alias.duration || 0;
    item.aliasHits = (item.aliasHits || 0) + 1;
    item.aliasAt = Date.now();
  }
  return true;
}

/**
 * The file a worker-played video on [page] shows: the one the page address names, else one as long as the video
 * ([duration] seconds), else the one requested most lately.
 */
function workerItem(t, page, duration) {
  let played = [...t.items.values()].filter((i) => i.aliasAt);
  if (!played.length) return null;
  const id = (String(page || "").match(/\/(?:reel|videos|video|watch\/?\?v=|video\.php\?v=)\/?(\d{6,})/) || [])[1];
  const named = id && played.find((i) => i.aliasId === id);
  if (named) return named;
  if (duration > 0) {
    const alike = played.filter((i) => i.aliasDuration > 0 && Math.abs(i.aliasDuration - duration) < 1.5);
    if (alike.length) played = alike;
  }
  const playing = played.filter((i) => i.aliasHits >= 3);
  return (playing.length ? playing : played).sort((a, b) => b.aliasAt - a.aliasAt)[0];
}

function onResponse(details) {
  if (workerAlias(details)) return;
  const mime = header(details.responseHeaders, "content-type");
  const disposition = header(details.responseHeaders, "content-disposition");
  const length = parseInt(header(details.responseHeaders, "content-length") || "", 10);
  const attachment = disposition && /attachment/i.test(disposition);
  let kind = kindOf(details.url, mime);
  if (!kind && !attachment) return;
  if (kind === "image" && details.type === "image" && !(length >= MIN_NETWORK_IMAGE)) return;
  if (kind === "image" && details.type === "xmlhttprequest") return;
  if (kind !== "stream" && SEGMENT.test(details.url) && (kind === "video" || kind === "audio" || !kind)) return;
  if (details.type === "main_frame" && !attachment && kind !== "video" && kind !== "audio") return;
  upsert(details.tabId, {
    url: details.url.split("#")[0],
    kind: kind || "other",
    mime: mime ? mime.split(";")[0] : null,
    size: Number.isFinite(length) ? length : null,
    name: fileNameOf(details.url, disposition),
    source: "network",
    // The player is often in a frame on another domain; the server expects that frame as the Referer.
    referer: details.documentUrl || details.originUrl || null,
  });
}

// --- Tab lifecycle ---

browser.tabs.onUpdated.addListener((tabId, change, tab) => ready.then(() => {
  if (change.status === "loading" && change.url) {
    const old = tabs.get(tabId);
    const held = old && old.held ? joinTab(old.held, old) : old;
    tabs.set(tabId, Object.assign(newTab(change.url, tab.title || ""), { failure: old ? old.failure : null, held }));
    markDirty(tabId);
    updateBadge(tabId);
    if (held) keepSameDocument(tabId, held);
  }
  if (change.title) tabState(tabId).title = change.title;
}));

/** Chrome tells of a new address alike whether a new page loads or the page changed it itself, as X does. */
async function keepSameDocument(tabId, held) {
  const now = await browser.tabs.sendMessage(tabId, { type: "document" }, { frameId: 0 }).catch(() => null);
  const t = tabs.get(tabId);
  if (!t || t.held !== held) return;
  t.held = null;
  if (now && now === held.document) {
    tabs.set(tabId, joinTab(held, t));
    markDirty(tabId);
    updateBadge(tabId);
  } else if (now) {
    // A page the browser had kept whole, as after Back, doesn't tell again what it found.
    browser.tabs.sendMessage(tabId, { type: "rescan" }).catch(() => {});
  }
}

browser.tabs.onRemoved.addListener((tabId) => ready.then(() => {
  tabs.delete(tabId);
  markDirty(tabId);
}));

// --- Mesajlar ---

browser.runtime.onMessage.addListener((msg, sender) => ready.then(() => onMessage(msg, sender)));

function onMessage(msg, sender) {
  switch (msg.type) {
    case "found": {
      const tabId = sender.tab && sender.tab.id;
      if (tabId == null) return undefined;
      const t = tabState(tabId);
      if (sender.frameId === 0) {
        t.page = msg.page;
        t.title = msg.title;
        t.document = msg.document;
      }
      for (const item of msg.items) upsert(tabId, Object.assign({ referer: msg.page }, item));
      return undefined;
    }
    case "stream-event": {
      const tabId = sender.tab && sender.tab.id;
      if (tabId == null) return undefined;
      if (sender.frameId === 0) tabState(tabId).document = msg.document;
      handleStreamEvent(tabId, msg.event, msg.page);
      return undefined;
    }
    case "list": {
      const t = tabs.get(msg.tabId);
      return Promise.resolve({
        page: t ? t.page : "",
        title: t ? t.title : "",
        items: t ? [...t.items.values()].map((i) => (i.kind === "stream" ? Object.assign({}, i, { tracks: trackOptions(t, i) }) : i)) : [],
      });
    }
    case "rescan":
      return browser.tabs.sendMessage(msg.tabId, { type: "rescan" }).catch(() => {});
    case "autoscroll":
      return browser.tabs.sendMessage(msg.tabId, { type: "autoscroll" }, { frameId: 0 }).catch(() => ({ ok: false }));
    case "download":
      return download(msg.items, msg.folder, msg.tabId);
    case "take-failure":
      return Promise.resolve(takeFailure(msg.tabId));
    case "send-link":
      return sendLink(msg.url);
    case "send-phone":
      return sendToPhone(msg.items, msg.folder, msg.tabId, msg.device);
    case "phone-ping":
      return onAndroid.then((android) => {
        const target = android ? localTarget(msg.settings) : phoneTarget(msg.settings);
        return target ? phoneRequest(target, "/ping") : { ok: false, error: android ? i18n("errCodeNeeded") : i18n("errAddressCodeNeeded") };
      });
    case "magnet":
      return takeMagnet(msg.url).then((taken) => ({ taken }));
    case "bypass":
      bypassUntil = Date.now() + 5000;
      return undefined;
    case "overlay-get":
      return overlayReady.then(() => overlayOn(msg.tabId));
    case "overlay-set":
      return overlayReady.then(() => setOverlay(msg.tabId, msg.on));
    case "overlay-state":
      return overlayReady.then(() => !!sender.tab && overlayOn(sender.tab.id));
    case "overlay-options":
      return sender.tab ? overlayOptions(sender.tab.id, msg) : Promise.resolve([]);
    case "app-status":
      return appStatus(!!msg.fresh);
    case "collect-links":
      return browser.tabs.get(msg.tabId).then(collectLinks, (e) => ({ ok: false, error: String(e) }));
    case "overlay-open-page":
      return sender.tab ? overlayOpenPage(sender.tab.id, msg) : Promise.resolve({ ok: false });
    case "open-options":
      return browser.runtime.openOptionsPage();
    case "overlay-download":
      return sender.tab ? overlayDownload(sender.tab.id, msg) : Promise.resolve({ via: "none" });
  }
  return undefined;
}

// --- The real source of streams ---

function handleStreamEvent(tabId, ev, page) {
  const s = tabState(tabId).streams;
  switch (ev.kind) {
    case "manifest":
      handleManifest(tabId, ev.url, ev.text, page);
      break;
    case "mediasource":
    case "sourcebuffer": {
      const src = source(s, ev.id);
      if (ev.blob) src.blob = ev.blob;
      if (ev.mime && !src.mimes.includes(ev.mime)) src.mimes.push(ev.mime);
      if (src.linked) annotateLink(tabId, src);
      break;
    }
    case "subtitles":
      if (page) tabState(tabId).subtitles.set(page, ev.list || []);
      break;
    case "alias":
      for (const key of ev.keys || []) s.aliases.set(key, ev.alias);
      // A feed keeps loading videos; the oldest addresses go first.
      for (const key of s.aliases.keys()) {
        if (s.aliases.size <= 3000) break;
        s.aliases.delete(key);
      }
      break;
    case "segment": {
      const src = source(s, ev.id);
      if (ev.blob) src.blob = ev.blob;
      if (ev.alias) s.aliases.set(aliasKey(ev.url), ev.alias);
      src.segments.push(ev.url);
      // Data the player adds to the video is a stream segment, whatever its name.
      s.appended.add(ev.url);
      tabState(tabId).items.delete(ev.url);
      linkSource(tabId, src, ev.url);
      break;
    }
  }
}

function source(s, id) {
  let src = s.sources.get(id);
  if (!src) {
    src = { id, blob: null, mimes: [], segments: [], linked: null, playing: null };
    s.sources.set(id, src);
  }
  return src;
}

async function fetchManifest(tabId, url) {
  const t = tabState(tabId);
  if (t.streams.fetching.has(url) || t.streams.manifests.has(url)) return;
  t.streams.fetching.add(url);
  try {
    const resp = await fetch(url, { credentials: "include", referrer: t.page || undefined });
    if (resp.ok) handleManifest(tabId, url, await resp.text());
  } catch (e) {
    console.warn("Sağanak: could not fetch manifest", url, e);
  } finally {
    t.streams.fetching.delete(url);
  }
}

function handleManifest(tabId, url, text, referer = null) {
  const t = tabState(tabId);
  const s = t.streams;
  let parsed;
  try { parsed = parseManifest(text, url); } catch (e) { parsed = null; }
  if (!parsed) return;
  s.manifests.set(url, parsed);
  s.last = { url, at: Date.now() };

  if (parsed.master) {
    for (const child of [...parsed.variants, ...parsed.audio, ...parsed.subtitles]) {
      if (child.url === url) continue;
      s.parents.set(child.url, url);
      // If a child playlist was listed on its own before the master arrived, it's removed; one item remains.
      const listed = t.items.get(child.url);
      if (listed && listed.kind === "stream") t.items.delete(child.url);
    }
  } else {
    for (const seg of parsed.segmentUrls || []) {
      if (s.segmentIndex.size < 20000) s.segmentIndex.set(seg, url);
      // Segments are often disguised as .jpg/.png; if listed as an image they're removed.
      if (t.items.has(seg)) t.items.delete(seg);
    }
  }

  const top = s.parents.get(url) || url;
  if (top !== url) {
    // Child playlist: fills in the master's duration and encryption state.
    const master = t.items.get(top);
    if (master) applyMediaPlaylist(master, parsed);
    updateBadge(tabId);
    return;
  }

  let item = t.items.get(url);
  if (!item) {
    item = { url, kind: "stream", source: "network", name: "" };
    t.items.set(url, item);
  }
  if (!item.referer && referer) item.referer = referer;
  item.kind = "stream";
  item.streamType = parsed.type.toUpperCase();
  item.variants = parsed.variants.map(({ url: u, label, width, height, bandwidth, codecs, direct }) => ({ url: u, label, width, height, bandwidth, codecs, direct }));
  item.audioTracks = parsed.audio.map(({ url: u, label, bandwidth }) => ({ url: u, label, bandwidth }));
  item.subtitles = parsed.subtitles.map(({ url: u, label }) => ({ url: u, label }));
  item.drm = item.drm || parsed.drm;
  item.encrypted = item.encrypted || parsed.encrypted;
  const best = item.variants[0];
  if (best) { item.width = best.width; item.height = best.height; }
  if (parsed.duration) item.duration = parsed.duration;
  if (!parsed.master) applyMediaPlaylist(item, parsed);
  item.name = streamName(t, item);
  refreshEstimate(item);
  // If the master has no duration, the best quality's playlist is read.
  if (!item.duration && best && best.url !== url && parsed.type === "hls") fetchManifest(tabId, best.url);
  updateBadge(tabId);
}

function applyMediaPlaylist(item, parsed) {
  if (parsed.duration && !item.duration) item.duration = parsed.duration;
  if (parsed.segments) item.segments = parsed.segments;
  item.drm = item.drm || parsed.drm;
  item.encrypted = item.encrypted || parsed.encrypted;
  refreshEstimate(item);
}

function refreshEstimate(item) {
  const best = item.variants && item.variants[0];
  const audio = item.audioTracks && item.audioTracks[0];
  const bandwidth = (best ? best.bandwidth : 0) + (audio && audio.bandwidth ? audio.bandwidth : 0);
  const size = estimateSize(bandwidth, item.duration);
  if (size) { item.size = size; item.sizeEstimated = true; }
}

function streamName(t, item) {
  const title = (t.title || "").trim() || fileNameOf(item.url).replace(/\.(m3u8|mpd)$/i, "");
  return item.height ? `${title} (${item.height}p)` : title;
}

/** Finds which stream a blob belongs to from a segment the player added to a SourceBuffer. */
function linkSource(tabId, src, segmentUrl) {
  const t = tabState(tabId);
  const s = t.streams;
  const playlist = s.segmentIndex.get(segmentUrl);
  const alias = src.linked ? null : src.segments.map((u) => s.aliases.get(aliasKey(u))).find(Boolean);
  let top = null;
  if (alias) {
    // The segments belong to a single file in the page data; that file (with video and audio) is listed.
    s.appended.delete(alias.url);
    const name = `${(alias.title || t.title || "video").replace(/[\\/:*?"<>|]+/g, " ").trim()}.mp4`;
    upsert(tabId, { url: alias.url, kind: "video", source: "network", via: "mse", name, width: alias.width, height: alias.height });
    top = alias.url;
  } else if (playlist) {
    top = s.parents.get(playlist) || playlist;
    src.playing = playlist;
  } else if (src.linked) {
    return;
  } else if (s.last && Date.now() - s.last.at < 120000 && src.segments.length >= 2) {
    // DASH template segments aren't written in the playlist; the manifest last seen in the same tab is used.
    top = s.parents.get(s.last.url) || s.last.url;
  } else if (src.segments.length >= 2) {
    // MSE without a manifest: if byte ranges of the same file are requested, that file is the real source.
    const bases = new Set(src.segments.map(stripRange));
    if (bases.size === 1) {
      const url = [...bases][0];
      upsert(tabId, { url, kind: kindOf(url) === "audio" ? "audio" : "video", source: "network", via: "mse", name: t.title || fileNameOf(url) });
      top = url;
    }
  }
  if (!top) return;
  src.linked = top;
  annotateLink(tabId, src);
}

function annotateLink(tabId, src) {
  const t = tabState(tabId);
  const item = t.items.get(src.linked);
  if (!item) return;
  item.playing = true;
  if (src.blob) item.blob = src.blob;
  if (src.playing && item.variants) {
    const v = item.variants.find((x) => x.url === src.playing);
    if (v) item.playingLabel = v.label;
  }
  if (src.mimes.length) item.codecs = src.mimes.join(", ");
  // A blob: item found by the page scan is linked to its real source, and the stream is listed in its place.
  if (src.blob) {
    const blobItem = t.items.get(src.blob);
    if (blobItem) blobItem.resolved = src.linked;
  }
  updateBadge(tabId);
}

function stripRange(url) {
  try {
    const u = new URL(url);
    for (const key of ["range", "bytes", "bytestart", "byteend", "rn", "rbuf"]) u.searchParams.delete(key);
    u.pathname = u.pathname.replace(/\/range\/\d+-\d+/, "");
    return u.href;
  } catch (e) {
    return url;
  }
}

const NATIVE_HOST = "dev.saganak";

// Every message tells the app which browser and extension version it comes from, so it can show where it's set up.
let browserIdentity = null;

async function identity() {
  if (browserIdentity) return browserIdentity;
  let name = null;
  try {
    if (browser.runtime.getBrowserInfo) name = (await browser.runtime.getBrowserInfo()).name;
  } catch (e) {}
  const brands = navigator.userAgentData && navigator.userAgentData.brands;
  if (!name && brands) {
    const brand = brands.map((b) => b.brand).find((b) => !/chromium|not.?a.?brand/i.test(b));
    if (brand) name = brand;
  }
  if (!name) {
    const ua = navigator.userAgent;
    name = /Edg\//.test(ua) ? "Microsoft Edge" : /OPR\//.test(ua) ? "Opera" : /Vivaldi/.test(ua) ? "Vivaldi"
      : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Google Chrome" : null;
  }
  browserIdentity = { browser: name, extension: browser.runtime.getManifest().version };
  return browserIdentity;
}

async function nativeSend(message) {
  return browser.runtime.sendNativeMessage(NATIVE_HOST, Object.assign({}, message, await identity()));
}

async function announce() {
  if (await onAndroid) return;
  nativeSend({ type: "ping" }).then((res) => keepAppLanguage(res && res.language)).catch(() => {});
}

browser.runtime.onInstalled.addListener(() => { announce(); applyLanguage().catch(() => {}); });
browser.runtime.onStartup.addListener(() => { announce(); applyLanguage().catch(() => {}); });
browser.storage.onChanged.addListener((changes, area) => {
  if (area === "local" && (changes.settings || changes.appLanguage)) applyLanguage().catch(() => {});
});

function siteOf(url) {
  try {
    const host = new URL(url).hostname.split(".");
    return `${new URL(url).protocol}//${host.slice(-2).join(".")}`;
  } catch (e) {
    return null;
  }
}

/** Cookies the tab's frame sees: unpartitioned ones and the partition for this tab's site. */
async function cookieHeader(url, tabUrl) {
  try {
    const site = siteOf(tabUrl);
    const all = await browser.cookies.getAll({ url, firstPartyDomain: null, partitionKey: {} });
    const byName = new Map();
    for (const c of all) {
      const partition = c.partitionKey && c.partitionKey.topLevelSite;
      if (partition && partition !== site) continue;
      if (!byName.has(c.name) || partition) byName.set(c.name, c);
    }
    return [...byName.values()].map((c) => `${c.name}=${c.value}`).join("; ") || null;
  } catch (e) {
    return null;
  }
}

/** Streams Sağanak can download: HLS and DASH without DRM. Separate audio tracks are merged in the app with ffmpeg. */
function streamRequest(item) {
  if (item.drm) return null;
  // In DASH video and audio are always separate: the manifest is sent, and the app downloads the best quality and all audio tracks and merges them.
  if (item.streamType === "DASH") return { url: item.url, fileName: item.name ? `${item.name}.mp4` : null };
  if (item.streamType !== "HLS") return null;
  const separateAudio = (item.audioTracks || []).some((a) => a.url);
  // The master playlist is sent, with the chosen quality alongside (see streamChoice); the app merges audio tracks and
  // subtitles with ffmpeg.
  const url = item.variants && item.variants.length ? item.url : item.variantUrl || item.url;
  const merged = separateAudio || (item.subtitleChoice || []).some((s) => s.selected);
  return { url, fileName: item.name ? `${item.name}.${merged ? "mp4" : "ts"}` : null };
}

/** Sends the selection to Sağanak; falls back to Firefox's downloader if Sağanak can't be reached, not if it refuses. */
async function download(items, folder, tabId) {
  const files = items.filter((i) => !i.url.startsWith("blob:") && (i.kind !== "stream" || streamRequest(i)));
  const skipped = items.length - files.length;
  if (!files.length) return { via: "none", started: 0, skipped };
  let tabUrl = null;
  try { tabUrl = tabId != null ? (await browser.tabs.get(tabId)).url : null; } catch (e) { /* tab closed */ }
  const payload = await payloadOf(files, tabUrl, tabId);
  const sent = await sendToApp(payload, folder);
  if (!sent.error) return { via: "saganak", started: files.length, skipped, pending: sent.pending };
  if (sent.refused) return { via: "none", started: 0, skipped, error: sent.error };
  const res = await downloadWithFirefox(files, folder);
  return { via: "firefox", started: res.started, skipped, error: sent.error };
}

/** Sends a pasted link to the app with the cookies Firefox has stored for that address. */
async function sendLink(url) {
  let parsed;
  try { parsed = new URL(url); } catch (e) { return { ok: false, error: i18n("errInvalidLink") }; }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return { ok: false, error: i18n("errHttpOnly") };
  const cookies = await cookieHeader(parsed.href, parsed.href);
  const sent = await sendToApp([{ url: parsed.href, fileName: null, referer: null, cookies }], null);
  if (sent.error) return { ok: false, error: sent.error, unreachable: !sent.refused };
  return { ok: true, pending: sent.pending, cookies: cookies ? cookies.split("; ").length : 0 };
}

function payloadOf(files, tabUrl, tabId) {
  const t = tabId != null ? tabs.get(tabId) : null;
  return Promise.all(files.map(async (i) => {
    const req = i.kind === "stream" ? streamRequest(i) : { url: i.url, fileName: i.name || null };
    const stream = i.kind === "stream" ? streamChoice(i, t) : null;
    return Object.assign(
      { url: req.url, fileName: req.fileName, referer: i.referer || tabUrl, cookies: await cookieHeader(req.url, tabUrl) },
      stream ? { stream } : {},
      i.output ? { output: i.output } : {},
      i.thumb ? { thumbnail: i.thumb } : {},
      i.duration > 0 ? { duration: i.duration } : {},
    );
  }));
}

/**
 * Choices from a stream: quality (in HLS the master playlist is sent and the quality is chosen here), audio track names (null: all) and
 * subtitles on the page (the selected ones are embedded in the video; the others can be chosen in the app's add window).
 */
function streamChoice(i, t) {
  const variant = i.streamType === "HLS" && i.variants && i.variants.length
    ? i.variants.find((v) => v.url === i.variantUrl) : null;
  const subtitles = i.subtitleChoice || (t ? subtitlesFor(t, i).map((s) => Object.assign({}, s, { selected: !!s.default })) : []);
  const audio = i.audioChoice && i.audioChoice.length ? i.audioChoice : null;
  if (!variant && !audio && !subtitles.length) return null;
  return {
    video: variant ? variant.url : null,
    bandwidth: variant && variant.bandwidth ? variant.bandwidth : 0,
    audio,
    subtitles: subtitles.map((s) => ({ url: s.url, label: s.label || null, language: s.language || null, selected: !!s.selected })),
  };
}

/** A request to the phone on the same Wi-Fi network; the response JSON, or `{ ok: false }` with an error message. */
async function phoneRequest(target, path, body) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 6000);
  try {
    const res = await fetch(`http://${target.address}${path}`, {
      method: body ? "POST" : "GET",
      headers: Object.assign({ "X-Saganak-Code": target.code }, body ? { "Content-Type": "application/json" } : {}),
      body: body ? JSON.stringify(body) : undefined,
      signal: controller.signal,
    });
    if (res.status === 401) return { ok: false, error: i18n("errWrongCode") };
    if (res.status === 429) return { ok: false, error: i18n("errTooManyCodes") };
    const data = await res.json().catch(() => ({}));
    return res.ok ? Object.assign({ ok: true }, data) : { ok: false, error: data.error || `HTTP ${res.status}` };
  } catch (e) {
    return { ok: false, error: controller.signal.aborted ? i18n("errPhoneNoReply") : i18n("errPhoneUnreachable") };
  } finally {
    clearTimeout(timer);
  }
}

/** Hands links to the app for a device paired there; the app delivers them, also later when the device is off. */
async function deviceRequest(device, add) {
  try {
    const res = await nativeSend({ type: "sendTo", device, add });
    if (res && res.ok) return res;
    const code = res && res.error;
    if (code === "device") appStatus(true);
    const key = sendErrorKey(code) || refusalKey(code);
    return { ok: false, error: i18n(key || "errAppRefused") };
  } catch (e) {
    return { ok: false, error: (e && e.message) || String(e) };
  }
}

/** Sends the selection to a paired device, or without one to Sağanak on the phone in the settings. */
async function sendToPhone(items, folder, tabId, device) {
  const target = phoneTarget(await loadSettings());
  if (!device && !target) return { ok: false, error: i18n("errPhoneNotSet"), sent: 0, skipped: items.length };
  const files = items.filter((i) => !i.url.startsWith("blob:") && (i.kind !== "stream" || streamRequest(i)));
  const skipped = items.length - files.length;
  if (!files.length) return { ok: false, error: i18n("errNothingToSend"), sent: 0, skipped };
  let tabUrl = null;
  try { tabUrl = tabId != null ? (await browser.tabs.get(tabId)).url : null; } catch (e) { /* tab closed */ }
  const add = { items: await payloadOf(files, tabUrl, tabId), userAgent: navigator.userAgent, title: folder || null };
  const res = device ? await deviceRequest(device, add) : await phoneRequest(target, "/add", Object.assign({ type: "add" }, add));
  return { ok: res.ok, error: res.ok ? null : appError(res.error), sent: res.ok ? files.length : 0, skipped, pending: !!res.pending };
}

/** An error from the app in the user's language, when it is one of its codes. */
function appError(error) {
  const key = refusalKey(error);
  return key ? i18n(key) : error;
}

/**
 * Forwards items to the app: whether they wait there to be accepted, or the error message and whether the app refused
 * them or may have them, rather than not being reached.
 */
async function sendToApp(items, title) {
  if (await onAndroid) {
    const target = localTarget(await loadSettings());
    if (!target) return { error: i18n("errEnterCode") };
    const res = await phoneRequest(target, "/add", { type: "add", items, userAgent: navigator.userAgent, title: title || null });
    if (res.ok) return { pending: !!res.pending };
    if (refusalKey(res.error)) return { error: appError(res.error), refused: true };
    return { error: res.error === i18n("errWrongCode") ? res.error : i18n("errEnableReceiving") };
  }
  try {
    const res = await nativeSend({ type: "add", items, userAgent: navigator.userAgent, title: title || null });
    if (res && res.ok) return { pending: !!res.pending };
    const code = res && res.error;
    return { error: i18n(refusalKey(code) || "errAppRefused"), refused: reachedApp(code), delivered: code === "reply" };
  } catch (e) {
    console.warn("Sağanak: could not reach the app", e);
    return { error: (e && e.message) || String(e) };
  }
}

async function downloadWithFirefox(items, folder) {
  const safeFolder = (folder || "").replace(/[\\/:*?"<>|]+/g, " ").trim().slice(0, 80);
  let started = 0;
  let skipped = 0;
  for (const item of items) {
    // Streams download segment by segment; Firefox's downloader can't do that (they download once sent to Sağanak).
    if (item.url.startsWith("blob:") || item.kind === "stream") { skipped++; continue; }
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
      console.warn("Sağanak: download failed", item.url, e);
    }
  }
  return { started, skipped };
}

// --- Download button over items ---
// On in every tab; turned off per tab, it stays off on every page opened in the tab until turned on or the tab closes.

const overlayOffTabs = new Set();
const overlayReady = browser.storage.session.get("overlayOffTabs")
  .then((r) => { for (const id of r.overlayOffTabs || []) overlayOffTabs.add(id); })
  .catch(() => {});

function saveOverlayTabs() {
  browser.storage.session.set({ overlayOffTabs: [...overlayOffTabs] }).catch(() => {});
}

browser.tabs.onRemoved.addListener((tabId) => overlayReady.then(() => {
  if (overlayOffTabs.delete(tabId)) saveOverlayTabs();
}));

function overlayOn(tabId) {
  return !overlayOffTabs.has(tabId);
}

function setOverlay(tabId, on) {
  if (on) overlayOffTabs.delete(tabId);
  else overlayOffTabs.add(tabId);
  saveOverlayTabs();
  // A message without a frame goes to all frames in the tab; embedded players get their button too.
  browser.tabs.sendMessage(tabId, { type: "overlay", on }).catch(() => {});
  return on;
}

/**
 * The real source of an item on the page; null if not found. [page]: address of the frame holding the item. If the
 * player's blob isn't linked to a stream yet (the video wasn't played or segments came another way), the stream that frame opened is used.
 */
function overlayItem(t, url, kind, page, duration) {
  if (url === WORKER_MEDIA) return workerItem(t, page, duration);
  if (url.startsWith("blob:")) {
    // The player feeds the video in segments; the stream or file the blob is linked to is sent.
    for (const src of t.streams.sources.values()) {
      if (src.blob === url && src.linked && t.items.has(src.linked)) return t.items.get(src.linked);
    }
    const blobItem = t.items.get(url);
    if (blobItem && blobItem.resolved && t.items.has(blobItem.resolved)) return t.items.get(blobItem.resolved);
    const streams = [...t.items.values()].filter((i) => i.kind === "stream");
    // The segments were fetched in a worker (TikTok): the file from the page data the worker requested.
    if (!streams.length) {
      const fromWorker = workerItem(t, page, duration);
      if (fromWorker) return fromWorker;
    }
    const own = streams.filter((i) => i.referer === page);
    const pool = own.length ? own : streams.length === 1 ? streams : [];
    if (pool.length <= 1) return pool[0] || null;
    const last = t.streams.last && (t.streams.parents.get(t.streams.last.url) || t.streams.last.url);
    return pool.find((i) => i.url === last) || pool[pool.length - 1];
  }
  let item = t.items.get(url) || { url, kind: kindOf(url) || kind, name: null };
  const ext = extensionOf(url);
  if (ext === "m3u8" && !item.streamType) item = Object.assign({}, item, { kind: "stream", streamType: "HLS" });
  if (ext === "mpd" && !item.streamType) item = Object.assign({}, item, { kind: "stream", streamType: "DASH" });
  return item;
}

/** Sends the real source (the chosen quality, if any) of the item whose button was pressed to Sağanak. */
async function overlayDownload(tabId, msg) {
  if (msg.ytdlp != null) return ytdlpDownload(msg.page, msg.ytdlp);
  const t = tabState(tabId);
  const item = overlayItem(t, msg.url, msg.kind, msg.page, msg.duration);
  if (!item) return { via: "none", error: i18n("errUnresolved") };
  const target = variantTarget(Object.assign({ referer: msg.page }, item), msg.variant || null);
  if (target.kind === "stream") Object.assign(target, { audioChoice: msg.audio || null, subtitleChoice: msg.subtitles || null });
  Object.assign(target, {
    output: msg.output || null,
    thumb: target.thumb || msg.poster || null,
    duration: target.duration || msg.duration || 0,
  });
  if (target.output && target.output.container) {
    const base = (target.name || fileNameOf(target.url) || "").replace(/\.[a-z0-9]{1,5}$/i, "");
    if (base) target.name = `${base}.${target.output.container.toLowerCase()}`;
  }
  return download([target], t.title || msg.title, tabId);
}

/** Opens the app's "download from a page" window for the page and the videos found on it. */
async function overlayOpenPage(tabId, msg) {
  const t = tabState(tabId);
  const items = [];
  for (const m of msg.members || []) {
    if (m.kind === "image") continue;
    const item = overlayItem(t, m.url, m.kind, msg.page, m.duration);
    if (item && !items.some((i) => i.url === item.url)) {
      items.push(Object.assign({ referer: msg.page, thumb: m.poster || null, duration: m.duration || 0 }, item));
    }
  }
  if (!items.length) return { ok: false, error: i18n("errUnresolved") };
  let tabUrl = null;
  try { tabUrl = (await browser.tabs.get(tabId)).url; } catch (e) { /* tab closed */ }
  const payload = await payloadOf(items, tabUrl, tabId);
  if (await onAndroid) {
    const sent = await sendToApp(payload, t.title || msg.title);
    return { ok: !sent.error, error: sent.error, pending: sent.pending };
  }
  try {
    const res = await nativeSend({
      type: "openPage", page: msg.page, title: t.title || msg.title || null, userAgent: navigator.userAgent,
      items: payload, focus: msg.focus || null,
    });
    return { ok: !!(res && res.ok), error: res && res.ok ? null : i18n(refusalKey(res && res.error) || "errAppRefused"), pending: !!(res && res.pending) };
  } catch (e) {
    return { ok: false, error: (e && e.message) || String(e) };
  }
}

// Opens the app's link collector for the page.
async function collectLinks(tab) {
  if (!tab || !/^(https?|ftp):/.test(tab.url || "")) return { ok: false, error: i18n("errUnresolved") };
  try {
    const res = await nativeSend({
      type: "openPage", page: tab.url, title: tab.title || null, userAgent: navigator.userAgent, items: [], focus: "links",
    });
    return { ok: !!(res && res.ok), error: res && res.ok ? null : i18n("errAppRefused") };
  } catch (e) {
    return { ok: false, error: (e && e.message) || String(e) };
  }
}

// What the app's ffmpeg can make, asked now and then; unknown (null) while the app isn't running.
let appCapabilities = { value: null, at: 0 };

async function capabilities() {
  if (await onAndroid) return { ffmpeg: false, containers: [], preciseCut: false };
  if (appCapabilities.value && Date.now() - appCapabilities.at < 5 * 60 * 1000) return appCapabilities.value;
  await appStatus(true);
  return appCapabilities.value;
}

/** The same, or what the app said last time while it isn't open. */
async function knownCapabilities() {
  const now = await capabilities();
  if (now) return now;
  return (await browser.storage.local.get("capabilities").catch(() => ({}))).capabilities || null;
}

/** Remembers the paired devices the app named; the menus follow a change. */
async function keepDevices(devices) {
  const { devices: known } = await browser.storage.local.get("devices");
  if (JSON.stringify(known || []) !== JSON.stringify(devices)) await browser.storage.local.set({ devices });
}

/** Hands a clicked magnet link to the app; false when it stays with the browser. */
async function takeMagnet(url) {
  if (Date.now() < bypassUntil || !/^magnet:\?/i.test(url)) return false;
  if (!takesMagnets(await loadSettings(), await knownCapabilities())) return false;
  const sent = await sendToApp([{ url, fileName: null, referer: null, cookies: null }], null);
  return !sent.error || !!sent.delivered;
}

/**
 * Whether the app answers: "running", "closed" (the helper is there, the app isn't open; sending a download
 * opens it) or "missing" (no helper). Remembered for the session so a popup doesn't wait for it.
 */
async function appStatus(fresh) {
  if (!fresh) {
    const { appStatus: saved } = await browser.storage.session.get("appStatus").catch(() => ({}));
    if (saved && Date.now() - saved.at < 60 * 1000) return saved;
  }
  let status;
  if (await onAndroid) {
    const res = await phoneRequest(localTarget(await loadSettings()), "/ping").catch(() => null);
    if (res && res.ok) await keepAppLanguage(res.language);
    status = { state: res && res.ok ? "running" : "missing" };
  } else {
    try {
      const res = await nativeSend({ type: "ping" });
      if (res && res.capabilities) {
        appCapabilities = { value: res.capabilities, at: Date.now() };
        browser.storage.local.set({ capabilities: res.capabilities }).catch(() => {});
      }
      if (res && res.ok) await keepDevices(res.devices || []);
      if (res && res.ok) await keepAppLanguage(res.language);
      status = { state: res && res.ok ? "running" : "closed", version: (res && res.version) || null, accent: (res && res.accent) || null };
    } catch (e) {
      status = { state: "missing" };
    }
  }
  status.at = Date.now();
  browser.storage.session.set({ appStatus: status }).catch(() => {});
  return status;
}

const AUDIO_FORMATS = [
  { container: "MP3", bitrate: 320 },
  { container: "MP3", bitrate: 256 },
  { container: "MP3", bitrate: 192 },
  { container: "MP3", bitrate: 128 },
  { container: "M4A", bitrate: 0 },
  { container: "OPUS", bitrate: 160 },
  { container: "FLAC", bitrate: 0 },
];

function codecName(codecs) {
  const names = { avc1: "H.264", avc3: "H.264", hev1: "H.265", hvc1: "H.265", vp09: "VP9", vp9: "VP9", vp8: "VP8", av01: "AV1", mp4a: "AAC", opus: "Opus", "ec-3": "E-AC-3", "ac-3": "AC-3", flac: "FLAC" };
  const found = String(codecs || "").toLowerCase().match(/\b(avc1|avc3|hev1|hvc1|vp09|vp9|vp8|av01|mp4a|opus|ec-3|ac-3|flac)\b/);
  return found ? names[found[1]] : null;
}

function bitrateLabel(bits) {
  if (!(bits > 0)) return null;
  return bits >= 1000000 ? `${decimal((bits / 1000000).toFixed(1))} Mbit/s` : `${Math.round(bits / 1000)} kbit/s`;
}

function choiceLabel(kind, parts) {
  return [kind, ...parts].filter(Boolean).join(" · ");
}

function hostOf(url) {
  try { return new URL(url).hostname.replace(/^www\./, ""); } catch (e) { return ""; }
}

function containerOf(item, variant) {
  if (variant && variant.direct) return (extensionOf(variant.url) || "mp4").toUpperCase();
  if (item.kind === "stream") return variant && /webm/i.test(variant.mimeType || "") ? "WEBM" : "MP4";
  return (extensionOf(item.url) || "").toUpperCase() || null;
}

/**
 * The button's menu: a header (title, site, length, picture), rows grouped as video, audio and image with quality,
 * details and size (estimated from the bit rate where the server doesn't say), the best video marked, and audio
 * files Sağanak can make from the video when the app's ffmpeg can.
 */
async function overlayOptions(tabId, msg) {
  const t = tabState(tabId);
  await Promise.all(msg.members.map((m) => {
    const item = m.kind !== "image" && overlayItem(t, m.url, m.kind, msg.page, m.duration);
    return item && item.kind === "stream" && !item.variants ? fetchManifest(tabId, item.url) : null;
  }));
  const caps = await capabilities();
  const android = await onAndroid;
  const rows = [];
  let tracks = null;
  let duration = 0;
  let poster = null;
  msg.members.forEach((m, member) => {
    if (m.kind === "image") {
      const seen = new Set();
      for (const c of m.candidates || []) {
        if (seen.has(c.url)) continue;
        seen.add(c.url);
        const known = t.items.get(c.url);
        rows.push({
          member, kind: "image", url: c.url, quality: c.desc || i18n("kindImage"), detail: null,
          container: (extensionOf(c.url) || "").toUpperCase() || null, size: known && known.size > 0 ? known.size : 0,
        });
      }
      return;
    }
    poster = poster || m.poster || null;
    const item = overlayItem(t, m.url, m.kind, msg.page, m.duration);
    const length = (item && item.duration) || m.duration || 0;
    duration = duration || length;
    if (!item) {
      rows.push({ member, kind: m.kind === "audio" ? "audio" : "video", url: m.url, quality: i18n("notRecognised"), unresolved: true });
      return;
    }
    if (!tracks) {
      const options = trackOptions(t, item);
      if (options.audio.length > 1 || options.subtitles.length) tracks = Object.assign({ member }, options);
    }
    const variants = item.variants && item.variants.length ? item.variants : [null];
    for (const v of variants) {
      const width = (v && v.width) || (variants.length === 1 && (item.width || m.width)) || 0;
      const height = (v && v.height) || (variants.length === 1 && (item.height || m.height)) || 0;
      const bandwidth = (v && v.bandwidth) || (item.size > 0 && length > 0 ? (item.size * 8) / length : 0);
      const size = !v && item.size > 0 ? item.size : bandwidth > 0 && length > 0 ? Math.round((bandwidth * length) / 8) : 0;
      const audioOnly = m.kind === "audio" || (v && !v.height && /audio/i.test(v.mimeType || ""));
      rows.push({
        member, kind: audioOnly ? "audio" : "video", url: m.url, variant: v ? v.url : null,
        quality: height ? `${height}p` : (v && v.label) || i18n(audioOnly ? "kindAudio" : "kindVideo"),
        detail: [width && height ? `${width}×${height}` : null, bitrateLabel(bandwidth), codecName((v && v.codecs) || item.codecs)]
          .filter(Boolean).join(" · ") || null,
        container: containerOf(item, v), size, estimated: !(!v && item.size > 0), height, bandwidth,
      });
    }
  });
  // On a video site yt-dlp offers every quality, so it's asked even when the playing file was found.
  const playing = msg.members.some((m) => m.kind !== "image");
  if (!android && playing && isVideoSite(msg.page)) {
    const offer = await videoOffer(msg.page);
    if (offer && offer.rows.length) {
      return {
        title: offer.title || t.title || msg.title || "", host: hostOf(msg.page), duration: offer.duration || duration, poster,
        rows: offer.rows, tracks: null, formats: [...new Set(offer.rows.map((r) => r.container))], canPage: true, canClip: false,
      };
    }
    if (offer && offer.error) {
      for (const r of rows) if (r.unresolved) r.quality = offer.error;
    }
  }
  const videos = rows.filter((r) => r.kind === "video" && !r.unresolved);
  const best = videos.slice().sort((a, b) => (b.height || 0) - (a.height || 0) || (b.bandwidth || 0) - (a.bandwidth || 0))[0]
    || rows.find((r) => r.kind === "audio" && !r.unresolved) || rows.find((r) => !r.unresolved) || null;
  if (best) best.best = true;
  const source = videos.find((r) => r.best) || rows.find((r) => r.kind === "audio" && !r.unresolved);
  const makeable = caps ? caps.containers || [] : android ? [] : AUDIO_FORMATS.map((f) => f.container);
  if (source && makeable.length) {
    for (const f of AUDIO_FORMATS) {
      if (!makeable.includes(f.container)) continue;
      const rate = f.bitrate || (f.container === "FLAC" ? 900 : 160);
      rows.push({
        member: source.member, kind: "audio", url: source.url, variant: source.variant, convert: true,
        quality: f.container,
        detail: f.bitrate ? `${f.bitrate} kbit/s` : i18n(f.container === "FLAC" ? "ovLossless" : "ovOriginal"),
        container: f.container, size: duration > 0 ? Math.round((rate * 1000 * duration) / 8) : 0, estimated: true,
        output: f.bitrate ? { container: f.container, audio_bitrate: f.bitrate } : { container: f.container },
      });
    }
  }
  const formats = [...new Set(rows.filter((r) => r.container && !r.unresolved).map((r) => r.container))];
  return {
    title: t.title || msg.title || "", host: hostOf(msg.page), duration, poster, rows, tracks, formats,
    canPage: !android, canClip: !android && !!source && source.kind === "video" && duration > 0,
  };
}

// --- Video sites read with yt-dlp in the app ---

const VIDEO_SITES = [
  "youtube.com", "youtu.be", "youtube-nocookie.com", "vimeo.com", "twitch.tv", "x.com", "twitter.com", "tiktok.com",
  "facebook.com", "fb.watch", "instagram.com", "dailymotion.com", "dai.ly", "reddit.com", "soundcloud.com", "bilibili.com",
  "rumble.com", "kick.com", "streamable.com", "bandcamp.com", "nicovideo.jp", "vk.com", "ok.ru", "bitchute.com", "odysee.com",
  "mixcloud.com", "threads.net", "bsky.app", "pinterest.com", "9gag.com",
  "douyin.com", "xiaohongshu.com", "xhslink.com", "kuaishou.com", "likee.video", "snapchat.com", "tumblr.com",
  "weibo.com", "weibo.cn", "linkedin.com", "imgur.com", "flickr.com", "coub.com", "truthsocial.com", "gettr.com",
  "parler.com", "substack.com", "patreon.com", "loom.com", "sooplive.co.kr", "afreecatv.com", "bigo.tv", "17.live",
  "weverse.io", "floatplane.com", "dropout.tv", "rokfin.com", "curiositystream.com", "puhutv.com", "trtcocuk.net.tr",
  "trtworld.com", "bbc.co.uk", "bbc.com", "itv.com", "ardmediathek.de", "zdf.de", "arte.tv", "france.tv", "nrk.no",
  "areena.yle.fi", "dr.dk", "tv2.dk", "tver.jp", "abema.tv", "nhk.or.jp", "cnn.com", "nbcnews.com", "abcnews.go.com",
  "espn.com", "ted.com", "imdb.com", "9now.com.au", "iq.com", "iqiyi.com", "youku.com", "wetv.vip", "viu.com",
  "tv.naver.com", "tv.kakao.com", "hotstar.com", "sonyliv.com", "mxplayer.in", "wistia.com", "archive.org",
  "dropbox.com", "disk.yandex.ru", "disk.yandex.com", "rutube.ru", "dzen.ru", "vkvideo.ru", "live.vkplay.ru",
];
const OFFER_TTL = 5 * 60 * 1000;
const offers = new Map();

function isVideoSite(url) {
  let host;
  try {
    host = new URL(url).hostname.toLowerCase();
  } catch (e) {
    return false;
  }
  return VIDEO_SITES.some((s) => host === s || host.endsWith(`.${s}`));
}

/** The qualities the app's yt-dlp finds on the page, as menu rows; `{ error }` when it can't read it. Kept a few minutes. */
function videoOffer(page) {
  const known = offers.get(page);
  if (known && Date.now() - known.at < OFFER_TTL) return known.offer;
  const offer = (async () => {
    try {
      const cookies = await cookieHeader(page, page);
      const res = await nativeSend({ type: "videoFormats", url: page, cookies });
      if (!res || !res.ok || !res.video) {
        offers.delete(page);
        const error = res && res.error;
        return { rows: [], error: error === "ytdlp" ? i18n("ovNeedsYtdlp") : error || null };
      }
      const rows = res.video.qualities.map((q, i) => {
        const parts = q.label.split(" · ");
        return {
          member: 0, kind: q.audioOnly ? "audio" : "video", url: page, ytdlp: i, best: i === 0,
          quality: parts[0], detail: parts.slice(1).join(" · ") || null, container: (q.ext || "").toUpperCase() || null,
          size: 0, estimated: true,
        };
      });
      return { rows, title: res.video.title, duration: res.video.duration || 0 };
    } catch (e) {
      offers.delete(page);
      return { rows: [], error: null };
    }
  })();
  offers.set(page, { at: Date.now(), offer });
  return offer;
}

async function ytdlpDownload(page, quality) {
  try {
    const cookies = await cookieHeader(page, page);
    const res = await nativeSend({ type: "videoDownload", url: page, quality, cookies });
    return res && res.ok ? { via: "saganak", pending: !!res.pending } : { via: "none", error: appError(res && res.error) || i18n("downloadFailed") };
  } catch (e) {
    return { via: "none", error: String(e.message || e) };
  }
}

// --- Context menu ---

async function buildMenus() {
  await textsReady;
  const { devices } = await browser.storage.local.get("devices");
  const targets = sendTargets(devices, phoneTarget(await loadSettings()));
  await browser.menus.removeAll();
  browser.menus.create({ id: "saganak-link", title: i18n("menuDownload"), contexts: ["link"] });
  browser.menus.create({ id: "saganak-media", title: i18n("menuDownload"), contexts: ["image", "video", "audio"] });
  for (const [kind, contexts] of [["link", ["link"]], ["media", ["image", "video", "audio"]]]) {
    for (const { id, parentId, message, name, title } of sendMenu(targets, kind)) {
      // An ampersand in a menu title marks a shortcut key.
      browser.menus.create({ id, parentId, title: (title || i18n(message, name)).replaceAll("&", "&&"), contexts });
    }
  }
  browser.menus.create({ id: "saganak-page", title: i18n("menuGrabPage"), contexts: ["page"] });
  browser.menus.create({ id: "saganak-links", title: i18n("menuCollectLinks"), contexts: ["page"] });
}

// Firefox on Android has no context menu.
if (browser.menus) {
  buildMenus();
  browser.storage.onChanged.addListener((changes, area) => { if (area === "local" && (changes.settings || changes.devices || changes.texts)) buildMenus(); });
  browser.menus.onClicked.addListener(onMenuClicked);
}

function onMenuClicked(info, tab) {
  if (info.menuItemId === "saganak-links") {
    collectLinks(tab).catch(() => {});
    return;
  }
  if (info.menuItemId === "saganak-page") {
    // A popup can only open inside a user action, without waiting.
    browser.action.openPopup().catch(() => {});
    browser.tabs.sendMessage(tab.id, { type: "autoscroll" }, { frameId: 0 }).catch(() => {});
    return;
  }
  const send = clickedSend(info.menuItemId);
  const url = info.menuItemId === "saganak-link" || (send && send.kind === "link") ? info.linkUrl : info.srcUrl;
  if (!url || url.startsWith("blob:") || url.startsWith("data:")) {
    // The real source of a video bound to a player is in the list; showing it is best.
    browser.action.openPopup().catch(() => {});
    return;
  }
  return ready.then(async () => {
    const ext = extensionOf(url);
    const item = { url, name: null, kind: kindOf(url), referer: info.frameUrl || info.pageUrl };
    if (ext === "m3u8") Object.assign(item, { kind: "stream", streamType: "HLS" });
    if (ext === "mpd") Object.assign(item, { kind: "stream", streamType: "DASH" });
    const t = tabs.get(tab.id);
    const title = (t && t.title) || tab.title;
    const device = send && send.device && ((await browser.storage.local.get("devices")).devices || []).find((d) => d.id === send.device);
    const sent = send ? sendToPhone([item], title, tab.id, send.device) : download([item], title, tab.id);
    const res = await sent.catch((e) => ({ via: send ? undefined : "none", error: (e && e.message) || String(e) }));
    const failure = menuFailure(res, device && device.name);
    setFailure(tab.id, failure && i18n(...failure));
  });
}

// --- Bot check for the desktop app ---
// The app opens the address to check in the default browser with a "#saganak-verify=<key>" suffix. When the user passes
// the check and the tab gets a successful response, cookies and browser identity go to the app; a download Firefox started is cancelled.

const VERIFY_MARK = /#saganak-verify=([\w-]+)/;
/** Tab id → check key; also kept in session storage since the background script can stop and start. */
const verifying = new Map();
/** Addresses Firefox itself shouldn't download after a check → time. */
const verifiedUrls = new Map();
/** Check keys whose result was passed to the app. */
const finishedTokens = new Set();

const verifyReady = browser.storage.session.get("verify")
  .then((r) => { for (const [id, token] of Object.entries(r.verify || {})) verifying.set(Number(id), token); })
  .catch(() => {});

function saveVerifying() {
  browser.storage.session.set({ verify: Object.fromEntries(verifying) }).catch(() => {});
}

browser.tabs.onUpdated.addListener((tabId, change) => verifyReady.then(() => {
  const m = change.url && change.url.match(VERIFY_MARK);
  if (!m || verifying.get(tabId) === m[1]) return;
  verifying.set(tabId, m[1]);
  saveVerifying();
}));
browser.tabs.onRemoved.addListener((tabId) => verifyReady.then(() => {
  if (verifying.delete(tabId)) saveVerifying();
}));

browser.webRequest.onHeadersReceived.addListener(
  (details) => {
    // Cloudflare's check page returns 403/503; a successful response means the check was passed.
    if (details.statusCode < 200 || details.statusCode >= 300 || header(details.responseHeaders, "cf-mitigated")) return;
    const mark = details.url.match(VERIFY_MARK);
    verifyReady.then(() => {
      const token = verifying.get(details.tabId) || (mark && mark[1]);
      if (token) finishVerify(details.tabId, token, details.url.split("#")[0]);
    });
  },
  { urls: ["<all_urls>"], types: ["main_frame"] },
  ["responseHeaders"],
);

async function finishVerify(tabId, token, url) {
  verifiedUrls.set(url, Date.now());
  if (verifying.delete(tabId)) saveVerifying();
  if (!finishedTokens.has(token)) {
    finishedTokens.add(token);
    const cookies = await cookieHeader(url, url);
    try {
      await nativeSend({ type: "verified", token, url, cookies, userAgent: navigator.userAgent });
    } catch (e) {
      console.warn("Sağanak: could not pass the check to the app", e);
      return;
    }
  }
  if (tabId >= 0) closeVerifyTab(tabId).catch(() => {});
}

/** If the window's last tab is closed Firefox closes too; in that case the tab is blanked. */
async function closeVerifyTab(tabId) {
  const tab = await browser.tabs.get(tabId);
  const siblings = await browser.tabs.query({ windowId: tab.windowId });
  if (siblings.length > 1) await browser.tabs.remove(tabId);
  else await browser.tabs.update(tabId, { url: "about:blank" });
}

function wasVerified(url) {
  const now = Date.now();
  for (const [u, at] of verifiedUrls) if (now - at > 60_000) verifiedUrls.delete(u);
  return verifiedUrls.delete(url.split("#")[0]);
}

// --- Firefox indirmelerini devralma ---

let bypassUntil = 0;

if (browser.downloads && browser.downloads.onCreated) browser.downloads.onCreated.addListener((d) => ready.then(() => takeOver(d)));

async function takeOver(d) {
  if (keepsInBrowser(d.url) || keepsInBrowser(d.finalUrl)) return;
  await verifyReady;
  // Firefox often reports the download before the tab's response event; the marker in the address means it's the check itself.
  const mark = d.url.match(VERIFY_MARK);
  if (mark) finishVerify(-1, mark[1], (d.finalUrl || d.url).split("#")[0]);
  if (mark || wasVerified(d.url) || (d.finalUrl && wasVerified(d.finalUrl))) {
    await browser.downloads.cancel(d.id).catch(() => {});
    await browser.downloads.erase({ id: d.id }).catch(() => {});
    return;
  }
  const torrents = !!((await knownCapabilities()) || {}).torrent;
  if (!shouldTakeOver(d, await loadSettings(), browser.runtime.id, Date.now(), bypassUntil, torrents)) return;
  // Firefox's download is held until the app accepts; if it doesn't, it continues.
  await browser.downloads.pause(d.id).catch(() => {});
  const url = d.finalUrl || d.url;
  const name = (d.filename || "").split(/[\\/]/).pop() || null;
  const referer = d.referrer || null;
  const sent = await sendToApp([{ url, fileName: name, referer, cookies: await cookieHeader(url, referer) }], null);
  if (sent.error) {
    browser.downloads.resume(d.id).catch(() => {});
    return;
  }
  await browser.downloads.cancel(d.id).catch(() => {});
  await browser.downloads.erase({ id: d.id }).catch(() => {});
}
