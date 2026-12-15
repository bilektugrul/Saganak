"use strict";

/** Sekme kimliği → { page, title, items: Map<url, item> } */
const tabs = new Map();

/** Ağdan yakalanan resimlerin en küçük boyutu; simge ve izleme pikselleri listeyi doldurmasın. */
const MIN_NETWORK_IMAGE = 40 * 1024;
/** HLS/DASH parçaları tek tek listelenmez; akış manifestleri listelenir. */
const SEGMENT = /\.(ts|m4s|m4v|m4a|aac|cmfv|cmfa|vtt)(\?|$)|\/seg(ment)?[-_]?\d+|[?&](range|bytestart)=/i;

function newTab(page = "", title = "") {
  return {
    page, title, items: new Map(),
    // Akış çözümlemesi: manifestler, ana-alt liste ilişkisi, parça → liste dizini, MediaSource'lar.
    streams: { manifests: new Map(), parents: new Map(), segmentIndex: new Map(), sources: new Map(), fetching: new Set(), appended: new Set(), last: null, aliases: new Map() },
    // Çerçeve adresi → o çerçevedeki oynatıcının altyazıları.
    subtitles: new Map(),
  };
}

/** Akışın oynatıldığı çerçevedeki altyazılar; çerçeve bilinmiyorsa ve sayfada tek oynatıcının altyazısı varsa onlar. */
function subtitlesFor(t, item) {
  const own = item.referer && t.subtitles.get(item.referer);
  if (own && own.length) return own;
  const all = [...t.subtitles.values()].filter((l) => l.length);
  return all.length === 1 ? all[0] : [];
}

/** Akışta seçilebilecekler: ses izlerinin adları ve altyazılar. */
function trackOptions(t, item) {
  if (item.kind !== "stream") return { audio: [], subtitles: [] };
  const audio = (item.audioTracks || []).filter((a) => a.url).map((a) => a.label).filter(Boolean);
  return { audio: [...new Set(audio)], subtitles: subtitlesFor(t, item) };
}

/** Aynı dosyanın farklı sunuculardan ve farklı sorgularla istenen adreslerini eşleştiren anahtar. */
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

// --- Kalıcılık ---
// Arka plan betiği boşta kalınca kapatılır ve bellekteki her şey kaybolur; bulunanlar oturum deposunda saklanır.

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
  return t;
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
    console.warn("Sağanak: liste saklanamadı", e);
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
    console.warn("Sağanak: saklanan liste okunamadı", e);
  }
})();

function upsert(tabId, item) {
  const t = tabState(tabId);
  // Ana listesi bilinen alt listeler (kaliteler) ve akış parçaları ayrı öğe olmaz.
  if (item.kind === "stream" && t.streams.parents.has(item.url)) return;
  if (t.streams.segmentIndex.has(item.url) || t.streams.appended.has(item.url)) return;
  const old = t.items.get(item.url);
  if (old) {
    // Sayfa ve ağdan gelen bilgiler birleştirilir; dolu alanlar korunur.
    for (const [k, v] of Object.entries(item)) if (v != null && v !== "" && v !== 0 && (old[k] == null || old[k] === "" || old[k] === 0)) old[k] = v;
    if (item.source === "network" && old.source === "page") old.source = "both";
    return;
  }
  if (item.url.startsWith("blob:")) {
    // Kaynağı daha önce bulunmuş bir blob sonradan sayfada görünürse doğrudan bağlanır.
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
        markDirty(job.tabId);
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
    ready.then(() => onResponse(details));
  },
  { urls: ["<all_urls>"], types: ["media", "image", "xmlhttprequest", "object", "sub_frame", "main_frame", "other"] },
  ["responseHeaders"],
);

function onResponse(details) {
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
    // Oynatıcı çoğu zaman başka alan adındaki bir çerçevededir; sunucu o çerçeveyi Referer olarak bekler.
    referer: details.documentUrl || details.originUrl || null,
  });
}

// --- Sekme yaşam döngüsü ---

browser.tabs.onUpdated.addListener((tabId, change, tab) => ready.then(() => {
  if (change.status === "loading" && change.url) {
    tabs.set(tabId, newTab(change.url, tab.title || ""));
    markDirty(tabId);
    updateBadge(tabId);
  }
  if (change.title) tabState(tabId).title = change.title;
}));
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
      }
      for (const item of msg.items) upsert(tabId, Object.assign({ referer: msg.page }, item));
      return undefined;
    }
    case "stream-event": {
      const tabId = sender.tab && sender.tab.id;
      if (tabId != null) handleStreamEvent(tabId, msg.event, msg.page);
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
    case "send-link":
      return sendLink(msg.url);
    case "send-phone":
      return sendToPhone(msg.items, msg.folder, msg.tabId);
    case "phone-ping":
      return onAndroid.then((android) => {
        const target = android ? localTarget(msg.settings) : phoneTarget(msg.settings);
        return target ? phoneRequest(target, "/ping") : { ok: false, error: android ? "kod gerekli" : "adres ve kod gerekli" };
      });
    case "bypass":
      bypassUntil = Date.now() + 5000;
      return undefined;
    case "overlay-get":
      return overlayReady.then(() => overlayTabs.has(msg.tabId));
    case "overlay-set":
      return overlayReady.then(() => setOverlay(msg.tabId, msg.on));
    case "overlay-state":
      return overlayReady.then(() => !!sender.tab && overlayTabs.has(sender.tab.id));
    case "overlay-options":
      return sender.tab ? overlayOptions(sender.tab.id, msg) : Promise.resolve([]);
    case "overlay-download":
      return sender.tab ? overlayDownload(sender.tab.id, msg) : Promise.resolve({ via: "none" });
  }
  return undefined;
}

// --- Akışların gerçek kaynağı ---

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
    case "segment": {
      const src = source(s, ev.id);
      if (ev.blob) src.blob = ev.blob;
      if (ev.alias) s.aliases.set(aliasKey(ev.url), ev.alias);
      src.segments.push(ev.url);
      // Oynatıcının videoya eklediği veri, adı ne olursa olsun bir akış parçasıdır.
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
    console.warn("Sağanak: manifest alınamadı", url, e);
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
      // Ana liste gelmeden alt liste ayrıca listelenmişse kaldırılır; tek öğe kalır.
      const listed = t.items.get(child.url);
      if (listed && listed.kind === "stream") t.items.delete(child.url);
    }
  } else {
    for (const seg of parsed.segmentUrls || []) {
      if (s.segmentIndex.size < 20000) s.segmentIndex.set(seg, url);
      // Parçalar çoğu zaman .jpg/.png kılığındadır; resim olarak listelendiyse kaldırılır.
      if (t.items.has(seg)) t.items.delete(seg);
    }
  }

  const top = s.parents.get(url) || url;
  if (top !== url) {
    // Alt liste: ana listenin süresini ve şifre durumunu tamamlar.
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
  // Ana listede süre yoksa en iyi kalitenin listesi okunur.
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

/** Oynatıcının SourceBuffer'a eklediği parçadan blob'un hangi akışa ait olduğunu bulur. */
function linkSource(tabId, src, segmentUrl) {
  const t = tabState(tabId);
  const s = t.streams;
  const playlist = s.segmentIndex.get(segmentUrl);
  const alias = src.linked ? null : src.segments.map((u) => s.aliases.get(aliasKey(u))).find(Boolean);
  let top = null;
  if (alias) {
    // Parçalar sayfa verisindeki tek dosyaya ait; o dosya (görüntü ve sesiyle) listelenir.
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
    // DASH şablonlu parçalar listede yazmaz; aynı sekmede son görülen manifest kullanılır.
    top = s.parents.get(s.last.url) || s.last.url;
  } else if (src.segments.length >= 2) {
    // Manifestsiz MSE: aynı dosyanın bayt aralıkları isteniyorsa gerçek kaynak o dosyadır.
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
  // Sayfa taramasında bulunan blob: öğesi gerçek kaynağa bağlanır ve listede onun yerine akış gösterilir.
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

function siteOf(url) {
  try {
    const host = new URL(url).hostname.split(".");
    return `${new URL(url).protocol}//${host.slice(-2).join(".")}`;
  } catch (e) {
    return null;
  }
}

/** Sekmedeki çerçevenin gördüğü çerezler: bölümlenmemiş olanlar ve bu sekmenin sitesine ayrılmış bölüm. */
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

/** Sağanak'ın indirebildiği akışlar: DRM'siz HLS ve DASH. Ayrı ses izleri uygulamada ffmpeg ile birleştirilir. */
function streamRequest(item) {
  if (item.drm) return null;
  // DASH'te görüntü ve ses hep ayrıdır: tanım gönderilir, uygulama en iyi kaliteyi ve tüm ses izlerini indirip birleştirir.
  if (item.streamType === "DASH") return { url: item.url, fileName: item.name ? `${item.name}.mp4` : null };
  if (item.streamType !== "HLS") return null;
  const separateAudio = (item.audioTracks || []).some((a) => a.url);
  // Ana liste gönderilir, seçilen kalite yanında gider (bkz. streamChoice); uygulama ses izlerini ve altyazıları
  // ffmpeg ile birleştirir.
  const url = item.variants && item.variants.length ? item.url : item.variantUrl || item.url;
  const merged = separateAudio || (item.subtitleChoice || []).some((s) => s.selected);
  return { url, fileName: item.name ? `${item.name}.${merged ? "mp4" : "ts"}` : null };
}

/** Seçilenleri Sağanak'a gönderir; Sağanak kurulu değilse ya da yanıt vermezse Firefox'un indiricisine düşer. */
async function download(items, folder, tabId) {
  const files = items.filter((i) => !i.url.startsWith("blob:") && (i.kind !== "stream" || streamRequest(i)));
  const skipped = items.length - files.length;
  if (!files.length) return { via: "none", started: 0, skipped };
  let tabUrl = null;
  try { tabUrl = tabId != null ? (await browser.tabs.get(tabId)).url : null; } catch (e) { /* sekme kapanmış */ }
  const payload = await payloadOf(files, tabUrl, tabId);
  const error = await sendToApp(payload, folder);
  if (!error) return { via: "saganak", started: files.length, skipped };
  const res = await downloadWithFirefox(files, folder);
  return { via: "firefox", started: res.started, skipped, error };
}

/** Elle yapıştırılan bağlantıyı, Firefox'ta o adres için kayıtlı çerezlerle uygulamaya gönderir. */
async function sendLink(url) {
  let parsed;
  try { parsed = new URL(url); } catch (e) { return { ok: false, error: "geçersiz bağlantı" }; }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return { ok: false, error: "yalnızca http ve https bağlantıları" };
  const cookies = await cookieHeader(parsed.href, parsed.href);
  const error = await sendToApp([{ url: parsed.href, fileName: null, referer: null, cookies }], null);
  if (error) return { ok: false, error, unreachable: true };
  return { ok: true, cookies: cookies ? cookies.split("; ").length : 0 };
}

function payloadOf(files, tabUrl, tabId) {
  const t = tabId != null ? tabs.get(tabId) : null;
  return Promise.all(files.map(async (i) => {
    const req = i.kind === "stream" ? streamRequest(i) : { url: i.url, fileName: i.name || null };
    const stream = i.kind === "stream" ? streamChoice(i, t) : null;
    return Object.assign(
      { url: req.url, fileName: req.fileName, referer: i.referer || tabUrl, cookies: await cookieHeader(req.url, tabUrl) },
      stream ? { stream } : {},
    );
  }));
}

/**
 * Akıştan seçilenler: kalite (HLS'te ana liste gönderilir, kalite burada seçilir), ses izlerinin adları (null: hepsi) ve
 * sayfadaki altyazılar (seçili olanlar videoya gömülür; seçilmemişler uygulamanın ekleme penceresinde seçilebilir).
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

/** Aynı Wi-Fi ağındaki telefona yapılan istek; yanıt JSON'u ya da hata iletisiyle `{ ok: false }`. */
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
    if (res.status === 401) return { ok: false, error: "kod yanlış" };
    if (res.status === 429) return { ok: false, error: "çok fazla yanlış kod; bir dakika sonra deneyin" };
    const data = await res.json().catch(() => ({}));
    return res.ok ? Object.assign({ ok: true }, data) : { ok: false, error: data.error || `HTTP ${res.status}` };
  } catch (e) {
    return { ok: false, error: controller.signal.aborted ? "telefon yanıt vermedi (aynı Wi-Fi'de ve ayar açık mı?)" : "telefona ulaşılamadı" };
  } finally {
    clearTimeout(timer);
  }
}

/** Seçilenleri telefondaki Sağanak'a gönderir. */
async function sendToPhone(items, folder, tabId) {
  const target = phoneTarget(await loadSettings());
  if (!target) return { ok: false, error: "telefon ayarlanmamış", sent: 0, skipped: items.length };
  const files = items.filter((i) => !i.url.startsWith("blob:") && (i.kind !== "stream" || streamRequest(i)));
  const skipped = items.length - files.length;
  if (!files.length) return { ok: false, error: "gönderilecek dosya yok", sent: 0, skipped };
  let tabUrl = null;
  try { tabUrl = tabId != null ? (await browser.tabs.get(tabId)).url : null; } catch (e) { /* sekme kapanmış */ }
  const res = await phoneRequest(target, "/add", { type: "add", items: await payloadOf(files, tabUrl, tabId), userAgent: navigator.userAgent, title: folder || null });
  return { ok: res.ok, error: res.error, sent: res.ok ? files.length : 0, skipped };
}

/** Öğeleri uygulamaya iletir; başarılıysa null, değilse hata iletisi. */
async function sendToApp(items, title) {
  if (await onAndroid) {
    const target = localTarget(await loadSettings());
    if (!target) return "eklenti ayarlarına uygulamadaki kodu girin";
    const res = await phoneRequest(target, "/add", { type: "add", items, userAgent: navigator.userAgent, title: title || null });
    if (res.ok) return null;
    return res.error === "kod yanlış" ? "kod yanlış" : "uygulamada Ayarlar → Ağ → bağlantı almayı açın";
  }
  try {
    const res = await browser.runtime.sendNativeMessage(NATIVE_HOST, { type: "add", items, userAgent: navigator.userAgent, title: title || null });
    return res && res.ok ? null : "uygulama isteği kabul etmedi";
  } catch (e) {
    console.warn("Sağanak: uygulamaya ulaşılamadı", e);
    return (e && e.message) || String(e);
  }
}

async function downloadWithFirefox(items, folder) {
  const safeFolder = (folder || "").replace(/[\\/:*?"<>|]+/g, " ").trim().slice(0, 80);
  let started = 0;
  let skipped = 0;
  for (const item of items) {
    // Akışlar parça parça indirilir; Firefox'un indiricisi bunu yapamaz (Sağanak'a gönderilince indirilecek).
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
      console.warn("Sağanak: indirilemedi", item.url, e);
    }
  }
  return { started, skipped };
}

// --- Öğelerin üstündeki indirme düğmesi ---
// Sekme başına açılır ve kapatılana ya da sekme kapanana kadar sekmede açılan her sayfada kalır.

const overlayTabs = new Set();
const overlayReady = browser.storage.session.get("overlayTabs")
  .then((r) => { for (const id of r.overlayTabs || []) overlayTabs.add(id); })
  .catch(() => {});

function saveOverlayTabs() {
  browser.storage.session.set({ overlayTabs: [...overlayTabs] }).catch(() => {});
}

browser.tabs.onRemoved.addListener((tabId) => overlayReady.then(() => {
  if (overlayTabs.delete(tabId)) saveOverlayTabs();
}));

function setOverlay(tabId, on) {
  if (on) overlayTabs.add(tabId);
  else overlayTabs.delete(tabId);
  saveOverlayTabs();
  // Çerçevesiz gönderim sekmedeki bütün çerçevelere gider; gömülü oynatıcılar da düğmesini alır.
  browser.tabs.sendMessage(tabId, { type: "overlay", on }).catch(() => {});
  return on;
}

/**
 * Sayfadaki öğenin asıl kaynağı; bulunamazsa null. [page]: öğenin bulunduğu çerçevenin adresi. Oynatıcının blob'u
 * henüz bir akışa bağlanmadıysa (video oynatılmadı ya da parçalar başka yoldan indi) o çerçevenin açtığı akış alınır.
 */
function overlayItem(t, url, kind, page) {
  if (url.startsWith("blob:")) {
    // Oynatıcı videoyu parça parça besliyor; blob'un bağlandığı akış ya da dosya gönderilir.
    for (const src of t.streams.sources.values()) {
      if (src.blob === url && src.linked && t.items.has(src.linked)) return t.items.get(src.linked);
    }
    const blobItem = t.items.get(url);
    if (blobItem && blobItem.resolved && t.items.has(blobItem.resolved)) return t.items.get(blobItem.resolved);
    const streams = [...t.items.values()].filter((i) => i.kind === "stream");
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

const UNRESOLVED = "akış henüz tanınmadı; videoyu birkaç saniye oynatıp yeniden deneyin";

/** Düğmesine basılan öğenin asıl kaynağını (seçildiyse o kalitesini) Sağanak'a gönderir. */
async function overlayDownload(tabId, msg) {
  const t = tabState(tabId);
  const item = overlayItem(t, msg.url, msg.kind, msg.page);
  if (!item) return { via: "none", error: UNRESOLVED };
  const target = variantTarget(Object.assign({ referer: msg.page }, item), msg.variant || null);
  if (target.kind === "stream") Object.assign(target, { audioChoice: msg.audio || null, subtitleChoice: msg.subtitles || null });
  return download([target], t.title || msg.title, tabId);
}

function codecName(codecs) {
  const names = { avc1: "H.264", avc3: "H.264", hev1: "H.265", hvc1: "H.265", vp09: "VP9", vp9: "VP9", vp8: "VP8", av01: "AV1", mp4a: "AAC", opus: "Opus", "ec-3": "E-AC-3", "ac-3": "AC-3", flac: "FLAC" };
  const found = String(codecs || "").toLowerCase().match(/\b(avc1|avc3|hev1|hvc1|vp09|vp9|vp8|av01|mp4a|opus|ec-3|ac-3|flac)\b/);
  return found ? names[found[1]] : null;
}

function bitrateLabel(bits) {
  if (!(bits > 0)) return null;
  return bits >= 1000000 ? `${(bits / 1000000).toFixed(1).replace(".", ",")} Mbit/s` : `${Math.round(bits / 1000)} kbit/s`;
}

function choiceLabel(kind, parts) {
  return [kind, ...parts].filter(Boolean).join(" · ");
}

/** Düğmenin menüsünde gösterilecek seçenekler: her öğe için varsa kaliteleri, boyut, bit hızı ve kodekle. */
async function overlayOptions(tabId, msg) {
  const t = tabState(tabId);
  // Kaliteleri bilinmeyen akışın listesi önce okunur.
  await Promise.all(msg.members.map((m) => {
    const item = m.kind !== "image" && overlayItem(t, m.url, m.kind, msg.page);
    return item && item.kind === "stream" && !item.variants ? fetchManifest(tabId, item.url) : null;
  }));
  const choices = [];
  let tracks = null;
  msg.members.forEach((m, member) => {
    if (m.kind === "image") {
      const seen = new Set();
      for (const c of m.candidates || []) {
        if (seen.has(c.url)) continue;
        seen.add(c.url);
        const known = t.items.get(c.url);
        choices.push({ member, url: c.url, label: choiceLabel("Resim", [c.desc, known && known.size > 0 ? formatBytes(known.size) : null]) });
      }
      return;
    }
    const kind = m.kind === "audio" ? "Ses" : "Video";
    const item = overlayItem(t, m.url, m.kind, msg.page);
    if (!item) {
      choices.push({ member, url: m.url, label: choiceLabel(kind, ["akış henüz tanınmadı"]) });
      return;
    }
    if (!tracks) {
      const options = trackOptions(t, item);
      if (options.audio.length > 1 || options.subtitles.length) tracks = Object.assign({ member }, options);
    }
    if (item.variants && item.variants.length > 1) {
      for (const v of item.variants) {
        const resolution = v.height ? `${v.height}p` : null;
        const label = resolution ? null : v.label;
        choices.push({
          member, url: m.url, variant: v.url,
          label: choiceLabel(kind, [resolution, label, v.width && v.height ? `${v.width}×${v.height}` : null, bitrateLabel(v.bandwidth), codecName(v.codecs)]),
        });
      }
      return;
    }
    const v = item.variants && item.variants[0];
    const width = item.width || (v && v.width) || m.width;
    const height = item.height || (v && v.height) || m.height;
    choices.push({
      member, url: m.url,
      label: choiceLabel(kind, [
        height ? `${height}p` : null,
        width && height ? `${width}×${height}` : null,
        bitrateLabel((v && v.bandwidth) || (item.size > 0 && (item.duration || m.duration) > 0 ? (item.size * 8) / (item.duration || m.duration) : 0)),
        codecName((v && v.codecs) || item.codecs),
        item.size > 0 ? formatBytes(item.size) : null,
      ]),
    });
  });
  return { choices, tracks };
}

// --- Sağ tık menüsü ---

async function buildMenus() {
  const phone = phoneTarget(await loadSettings());
  await browser.menus.removeAll();
  browser.menus.create({ id: "saganak-link", title: "Sağanak ile indir", contexts: ["link"] });
  browser.menus.create({ id: "saganak-media", title: "Sağanak ile indir", contexts: ["image", "video", "audio"] });
  if (phone) {
    browser.menus.create({ id: "saganak-phone-link", title: "Telefona gönder", contexts: ["link"] });
    browser.menus.create({ id: "saganak-phone-media", title: "Telefona gönder", contexts: ["image", "video", "audio"] });
  }
  browser.menus.create({ id: "saganak-page", title: "Sayfadaki tüm medyayı yakala", contexts: ["page"] });
}

// Android'deki Firefox'ta sağ tık menüsü yoktur.
if (browser.menus) {
  buildMenus();
  browser.storage.onChanged.addListener((changes, area) => { if (area === "local" && changes.settings) buildMenus(); });
  browser.menus.onClicked.addListener(onMenuClicked);
}

function onMenuClicked(info, tab) {
  if (info.menuItemId === "saganak-page") {
    // Açılır pencere yalnızca kullanıcı eyleminin içinde, beklemeden açılabilir.
    browser.action.openPopup().catch(() => {});
    browser.tabs.sendMessage(tab.id, { type: "autoscroll" }, { frameId: 0 }).catch(() => {});
    return;
  }
  const toPhone = String(info.menuItemId).startsWith("saganak-phone");
  const url = String(info.menuItemId).endsWith("-link") ? info.linkUrl : info.srcUrl;
  if (!url || url.startsWith("blob:") || url.startsWith("data:")) {
    // Oynatıcıya bağlı videonun asıl kaynağı listede; onu göstermek en doğrusu.
    browser.action.openPopup().catch(() => {});
    return;
  }
  ready.then(() => {
    const ext = extensionOf(url);
    const item = { url, name: null, kind: kindOf(url), referer: info.frameUrl || info.pageUrl };
    if (ext === "m3u8") Object.assign(item, { kind: "stream", streamType: "HLS" });
    if (ext === "mpd") Object.assign(item, { kind: "stream", streamType: "DASH" });
    const t = tabs.get(tab.id);
    const title = (t && t.title) || tab.title;
    return toPhone ? sendToPhone([item], title, tab.id) : download([item], title, tab.id);
  });
}

// --- Masaüstü uygulamasının bot doğrulaması ---
// Uygulama doğrulanacak adresi "#saganak-verify=<anahtar>" ekiyle varsayılan tarayıcıda açar. Kullanıcı doğrulamayı geçip
// sekme başarılı yanıt alınca çerezler ve tarayıcı kimliği uygulamaya iletilir; Firefox'un başlattığı indirme iptal edilir.

const VERIFY_MARK = /#saganak-verify=([\w-]+)/;
/** Sekme kimliği → doğrulama anahtarı; arka plan betiği kapanıp açılabildiğinden oturum deposunda da tutulur. */
const verifying = new Map();
/** Doğrulamadan sonra Firefox'un kendisinin indirmemesi gereken adresler → zaman. */
const verifiedUrls = new Map();
/** Sonucu uygulamaya iletilmiş doğrulama anahtarları. */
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
    // Cloudflare'in doğrulama sayfası 403/503 döner; başarılı yanıt doğrulamanın geçildiği anlamına gelir.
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
      await browser.runtime.sendNativeMessage(NATIVE_HOST, { type: "verified", token, url, cookies, userAgent: navigator.userAgent });
    } catch (e) {
      console.warn("Sağanak: doğrulama uygulamaya iletilemedi", e);
      return;
    }
  }
  if (tabId >= 0) closeVerifyTab(tabId).catch(() => {});
}

/** Pencerenin son sekmesi kapanırsa Firefox da kapanır; o durumda sekme boşaltılır. */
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
  await verifyReady;
  // Firefox indirmeyi çoğu zaman sekmenin yanıt olayından önce bildirir; adresteki işaret doğrulamanın kendisi demektir.
  const mark = d.url.match(VERIFY_MARK);
  if (mark) finishVerify(-1, mark[1], (d.finalUrl || d.url).split("#")[0]);
  if (mark || wasVerified(d.url) || (d.finalUrl && wasVerified(d.finalUrl))) {
    await browser.downloads.cancel(d.id).catch(() => {});
    await browser.downloads.erase({ id: d.id }).catch(() => {});
    return;
  }
  if (!shouldTakeOver(d, await loadSettings(), browser.runtime.id, Date.now(), bypassUntil)) return;
  // Uygulama kabul edene kadar Firefox'un indirmesi bekletilir; kabul etmezse sürdürülür.
  await browser.downloads.pause(d.id).catch(() => {});
  const url = d.finalUrl || d.url;
  const name = (d.filename || "").split(/[\\/]/).pop() || null;
  const referer = d.referrer || null;
  const error = await sendToApp([{ url, fileName: name, referer, cookies: await cookieHeader(url, referer) }], null);
  if (error) {
    browser.downloads.resume(d.id).catch(() => {});
    return;
  }
  await browser.downloads.cancel(d.id).catch(() => {});
  await browser.downloads.erase({ id: d.id }).catch(() => {});
}
