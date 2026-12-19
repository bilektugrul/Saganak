"use strict";

// Runs in the page's own context (MAIN world). Videos often play from a "blob:" address via MediaSource; the real
// source is the manifest (HLS/DASH) or segments the page fetches with fetch/XHR. This script wraps the APIs the player
// uses and tells the content script which blob is fed from which manifest and segments.
(() => {
  if (window.__saganakHook) return;
  window.__saganakHook = true;

  const TAG = "__saganak_stream__";
  const MANIFEST_URL = /\.(m3u8|mpd)(\?|$)/i;
  const MANIFEST_TYPE = /mpegurl|dash\+xml/i;

  const sources = new WeakMap(); // MediaSource → { id, blob, mimes: [], segments: [] }
  const bufferUrls = new WeakMap(); // ArrayBuffer → istenen adres
  const bufferOwner = new WeakMap(); // SourceBuffer → MediaSource
  const streamUrls = new WeakMap(); // response body (ReadableStream) → requested address
  const finished = []; // responses whose body was read in chunks and finished: { url, bytes, at }
  const aliases = new Map(); // segment address path → single file in the page data
  let nextId = 1;

  function post(data) {
    try {
      window.postMessage({ [TAG]: true, ...data }, "*");
    } catch (e) { /* page is closing */ }
  }

  function absolute(url) {
    try { return new URL(url, location.href).href; } catch (e) { return null; }
  }

  function looksLikeManifest(url, type, text) {
    if (MANIFEST_URL.test(url) || MANIFEST_TYPE.test(type || "")) return true;
    if (!text) return false;
    const head = text.slice(0, 512).trimStart();
    return head.startsWith("#EXTM3U") || /^<\?xml[^>]*>\s*<MPD|^<MPD/i.test(head);
  }

  /** Responses whose content is checked even if name and type don't say manifest (e.g. ".txt", "text/plain", no extension). */
  function worthSniffing(type, length) {
    if (length > 2_000_000) return false;
    return !type || /text\/|json|mpegurl|dash|xml/i.test(type);
  }

  const MANIFEST_MAGIC = [0x23, 0x45, 0x58, 0x54, 0x4d, 0x33, 0x55]; // "#EXTM3U"

  /** Is a response read as binary actually an HLS playlist? (Some players fetch the playlist as an arraybuffer too.) */
  function sniffBuffer(url, buf) {
    try {
      if (!buf || buf.byteLength < 7 || buf.byteLength > 5_000_000) return;
      const head = new Uint8Array(buf, 0, Math.min(16, buf.byteLength));
      let i = head[0] === 0xef ? 3 : 0;
      for (const b of MANIFEST_MAGIC) if (head[i++] !== b) return;
      reportManifest(url, new TextDecoder().decode(buf));
    } catch (e) { /* yok say */ }
  }

  function reportManifest(url, text) {
    post({ kind: "manifest", url, text: text.length > 2_000_000 ? text.slice(0, 2_000_000) : text });
  }

  /**
   * Some players (e.g. Instagram) read the body in chunks and join them before adding to the video; the added data is a
   * new memory area, so its address is lost. If its size matches a response that finished reading recently, that
   * response's address is used.
   */
  function finishedUrl(length) {
    const now = Date.now();
    for (let i = finished.length - 1; i >= 0; i--) {
      const f = finished[i];
      if (now - f.at > 60000) break;
      if (f.bytes === length) {
        finished.splice(i, 1);
        return f.url;
      }
    }
    return null;
  }

  const origGetReader = ReadableStream.prototype.getReader;
  ReadableStream.prototype.getReader = function () {
    const reader = origGetReader.apply(this, arguments);
    const url = streamUrls.get(this);
    if (!url || typeof reader.read !== "function") return reader;
    const origRead = reader.read;
    let bytes = 0;
    reader.read = function () {
      return origRead.apply(this, arguments).then((r) => {
        try {
          if (r.value && r.value.byteLength) {
            bytes += r.value.byteLength;
            if (r.value.buffer && !bufferUrls.has(r.value.buffer)) bufferUrls.set(r.value.buffer, url);
          }
          if (r.done) {
            finished.push({ url, bytes, at: Date.now() });
            if (finished.length > 60) finished.shift();
          }
        } catch (e) { /* never break reading */ }
        return r;
      });
    };
    return reader;
  };

  // --- Videos in the page data ---
  // Instagram and Facebook give the player DASH segments; the same data has a single file with audio (Instagram's
  // "video_versions", Facebook's "browser_native_hd_url"). Segment addresses are linked to that file.

  const mediaKeys = ["video_versions", "browser_native_hd_url", "browser_native_sd_url", "playAddr"];
  const hasMedia = (text) => mediaKeys.some((k) => text.indexOf(k) >= 0);

  function scanMediaJson(text) {
    if (!text || !hasMedia(text)) return;
    const start = text.indexOf("{");
    const candidates = [text.slice(start)];
    if (text.indexOf("\n") > 0) candidates.push(...text.split("\n"));
    for (const chunk of candidates) {
      if (!hasMedia(chunk)) continue;
      let data;
      try { data = JSON.parse(chunk.replace(/^for \(;;\);/, "")); } catch (e) { continue; }
      walkMedia(data, 0);
    }
  }

  // Facebook plays from a worker (srcObject is a MediaSourceHandle), out of reach of the hooks below; the background
  // matches the worker's requests against these addresses instead.
  const reportedAliases = new Set();

  function linkAlias(alias, reps, manifest) {
    for (const m of (manifest || "").matchAll(/<BaseURL>([^<]+)<\/BaseURL>/g)) reps.push(m[1].replace(/&amp;/g, "&"));
    const keys = [];
    for (const rep of reps) {
      try {
        const key = new URL(rep).pathname;
        aliases.set(key, alias);
        keys.push(key);
      } catch (e) { /* invalid address */ }
    }
    if (keys.length && !reportedAliases.has(alias.url)) {
      reportedAliases.add(alias.url);
      post({ kind: "alias", keys, alias });
    }
  }

  /** A TikTok post: its best quality (bitrateInfo) or the player's file; every address it has points to that file. */
  function tiktokAlias(post) {
    const video = post.video;
    const urls = [];
    const add = (u) => { if (typeof u === "string" && u.startsWith("http")) urls.push(u); };
    add(video.playAddr);
    add(video.downloadAddr);
    let best = null;
    for (const rate of Array.isArray(video.bitrateInfo) ? video.bitrateInfo : []) {
      const play = rate && rate.PlayAddr;
      const list = play && Array.isArray(play.UrlList) ? play.UrlList : [];
      list.forEach(add);
      if (list.length && (!best || (rate.Bitrate || 0) > (best.rate.Bitrate || 0))) best = { rate, play, url: list[0] };
    }
    const url = best ? best.url : typeof video.playAddr === "string" ? video.playAddr : urls[0];
    if (!url) return;
    const user = post.author && typeof post.author === "object" ? post.author.uniqueId || "" : "";
    const desc = typeof post.desc === "string" ? post.desc.split("\n")[0].trim().slice(0, 80) : "";
    linkAlias({
      url,
      width: (best && best.play.Width) || video.width || 0,
      height: (best && best.play.Height) || video.height || 0,
      title: [user, desc].filter(Boolean).join(" - "),
      id: String(post.id),
      duration: video.duration || 0,
    }, urls, "");
  }

  function walkMedia(node, depth) {
    if (!node || typeof node !== "object" || depth > 80) return;
    const native = typeof node.browser_native_hd_url === "string" && node.browser_native_hd_url
      ? node.browser_native_hd_url
      : typeof node.browser_native_sd_url === "string" ? node.browser_native_sd_url : "";
    if (native) {
      const manifest = typeof node.dash_manifest_xml_string === "string" ? node.dash_manifest_xml_string : "";
      linkAlias({ url: native, width: 0, height: 0, title: "", id: node.id ? String(node.id) : "" }, [native], manifest);
    }
    const tiktok = node.video && typeof node.video === "object" && node.id && (node.video.playAddr || Array.isArray(node.video.bitrateInfo));
    if (tiktok) tiktokAlias(node);
    if (Array.isArray(node.video_versions) && node.video_versions.length) {
      const best = node.video_versions
        .filter((v) => v && typeof v.url === "string")
        .sort((a, b) => (b.width || 0) * (b.height || 0) - (a.width || 0) * (a.height || 0))[0];
      if (best) {
        const reps = node.video_versions.map((v) => v && v.url).filter(Boolean);
        const manifest = typeof node.video_dash_manifest === "string" ? node.video_dash_manifest : "";
        const caption = node.caption && typeof node.caption.text === "string" ? node.caption.text.split("\n")[0].trim().slice(0, 80) : "";
        const user = node.user && typeof node.user.username === "string" ? node.user.username : "";
        const title = [user, caption].filter(Boolean).join(" - ");
        linkAlias({ url: best.url, width: best.width || node.original_width || 0, height: best.height || node.original_height || 0, title }, reps, manifest);
      }
    }
    for (const key in node) {
      const value = node[key];
      if (value && typeof value === "object") walkMedia(value, depth + 1);
    }
  }

  function scanScripts(root) {
    for (const script of root.querySelectorAll ? root.querySelectorAll("script[type='application/json']") : []) scanMediaJson(script.textContent);
  }

  document.addEventListener("DOMContentLoaded", () => {
    scanScripts(document);
    new MutationObserver((mutations) => {
      for (const m of mutations) {
        for (const node of m.addedNodes) {
          if (node.nodeType !== 1) continue;
          if (node.tagName === "SCRIPT" && node.type === "application/json") scanMediaJson(node.textContent);
          else if (node.childElementCount) scanScripts(node);
        }
      }
    }).observe(document.documentElement, { childList: true, subtree: true });
  }, { once: true });

  // --- Player subtitles ---
  // Subtitle files look nameless on the network (e.g. ".../vtt/k/…"); their languages are read from the player's own list:
  // JW Player's track list and <track> elements in videos (Video.js and Plyr use those too).

  let lastSubtitles = "";

  function playerSubtitles() {
    const found = [];
    const add = (url, label, language, isDefault) => {
      const abs = url && absolute(String(url));
      if (!abs || abs.startsWith("blob:") || abs.startsWith("data:") || found.some((s) => s.url === abs)) return;
      found.push({ url: abs, label: label || null, language: language || null, default: !!isDefault });
    };
    try {
      if (typeof window.jwplayer === "function") {
        const ids = [...document.querySelectorAll(".jwplayer[id], [id].jw-wrapper")].map((e) => e.id);
        for (const id of ids.length ? ids : [undefined]) {
          const p = id ? window.jwplayer(id) : window.jwplayer();
          const item = p && typeof p.getPlaylistItem === "function" ? p.getPlaylistItem() : null;
          for (const t of (item && item.tracks) || []) {
            if (t && t.file && (!t.kind || t.kind === "captions" || t.kind === "subtitles")) add(t.file, t.label, t.language || t.srclang, t.default);
          }
        }
      }
    } catch (e) { /* player not ready */ }
    for (const t of document.querySelectorAll("video track[src], audio track[src]")) {
      const kind = (t.getAttribute("kind") || "subtitles").toLowerCase();
      if (kind === "subtitles" || kind === "captions") add(t.src, t.label, t.srclang, t.default);
    }
    return found;
  }

  function reportSubtitles() {
    const list = playerSubtitles();
    const key = JSON.stringify(list);
    if (key === lastSubtitles) return;
    lastSubtitles = key;
    post({ kind: "subtitles", list });
  }

  // Players fill their subtitle list after setup or the first play; it's checked at intervals for a short while.
  let subtitleChecks = 0;
  const subtitleTimer = setInterval(() => {
    reportSubtitles();
    if (++subtitleChecks >= 30) clearInterval(subtitleTimer);
  }, 2000);
  document.addEventListener("play", reportSubtitles, true);
  document.addEventListener("loadedmetadata", reportSubtitles, true);

  // --- MediaSource and blob matching ---

  const origCreateObjectURL = URL.createObjectURL;
  URL.createObjectURL = function (obj) {
    const blob = origCreateObjectURL.apply(this, arguments);
    if (typeof MediaSource !== "undefined" && obj instanceof MediaSource) {
      const info = sources.get(obj) || { id: nextId++, mimes: [], segments: [] };
      info.blob = blob;
      sources.set(obj, info);
      post({ kind: "mediasource", id: info.id, blob });
    }
    return blob;
  };

  if (typeof MediaSource !== "undefined") {
    const origAdd = MediaSource.prototype.addSourceBuffer;
    MediaSource.prototype.addSourceBuffer = function (mime) {
      const sb = origAdd.apply(this, arguments);
      const info = sources.get(this) || { id: nextId++, mimes: [], segments: [] };
      sources.set(this, info);
      info.mimes.push(String(mime));
      bufferOwner.set(sb, this);
      post({ kind: "sourcebuffer", id: info.id, blob: info.blob || null, mime: String(mime) });
      return sb;
    };

    const origAppend = SourceBuffer.prototype.appendBuffer;
    SourceBuffer.prototype.appendBuffer = function (data) {
      try {
        const buffer = data instanceof ArrayBuffer ? data : data && data.buffer;
        const url = buffer && (bufferUrls.get(buffer) || finishedUrl(data.byteLength));
        const ms = bufferOwner.get(this);
        const info = ms && sources.get(ms);
        if (url && info && info.segments.length < 400 && !info.segments.includes(url)) {
          info.segments.push(url);
          // The first few segments are enough for matching; later ones are reported sparsely.
          if (info.segments.length <= 6 || info.segments.length % 50 === 0) {
            let alias = null;
            try { alias = aliases.get(new URL(url).pathname) || null; } catch (e) { /* invalid address */ }
            post({ kind: "segment", id: info.id, blob: info.blob || null, url, mimes: info.mimes, alias });
          }
        }
      } catch (e) { /* never break playback */ }
      return origAppend.apply(this, arguments);
    };
  }

  // --- fetch ---

  const origFetch = window.fetch;
  window.fetch = function (input, init) {
    const url = absolute(typeof input === "string" ? input : input && input.url);
    const promise = origFetch.apply(this, arguments);
    if (!url) return promise;
    return promise.then((resp) => {
      try {
        const type = resp.headers.get("content-type") || "";
        const length = parseInt(resp.headers.get("content-length") || "0", 10) || 0;
        if (looksLikeManifest(url, type) || worthSniffing(type, length)) {
          resp.clone().text().then((text) => {
            if (looksLikeManifest(url, type, text)) reportManifest(url, text);
            else scanMediaJson(text);
          }).catch(() => {});
        }
        if (resp.body) streamUrls.set(resp.body, url);
        const origArrayBuffer = resp.arrayBuffer;
        resp.arrayBuffer = function () {
          return origArrayBuffer.apply(this, arguments).then((buf) => {
            bufferUrls.set(buf, url);
            sniffBuffer(url, buf);
            return buf;
          });
        };
      } catch (e) { /* leave the response as is */ }
      return resp;
    });
  };

  // --- XMLHttpRequest ---

  const origOpen = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (method, url) {
    this.__saganakUrl = absolute(url);
    return origOpen.apply(this, arguments);
  };
  const origSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function () {
    const xhr = this;
    xhr.addEventListener("load", () => {
      try {
        const url = xhr.responseURL || xhr.__saganakUrl;
        if (!url) return;
        const type = xhr.getResponseHeader("content-type") || "";
        if (xhr.responseType === "" || xhr.responseType === "text") {
          if (looksLikeManifest(url, type, xhr.responseText)) reportManifest(url, xhr.responseText);
          else if (worthSniffing(type, 0)) scanMediaJson(xhr.responseText);
        } else if (xhr.responseType === "json" && xhr.response && typeof xhr.response === "object") {
          walkMedia(xhr.response, 0);
        }
      } catch (e) { /* yok say */ }
    });
    return origSend.apply(this, arguments);
  };

  // The page's own "load" handler may run before ours and add the data to the video right away; so the address of a
  // binary response is recorded the moment the page reads the response.
  const responseGetter = Object.getOwnPropertyDescriptor(XMLHttpRequest.prototype, "response");
  if (responseGetter && responseGetter.get) {
    Object.defineProperty(XMLHttpRequest.prototype, "response", {
      configurable: true,
      enumerable: responseGetter.enumerable,
      get() {
        const value = responseGetter.get.call(this);
        try {
          if (value instanceof ArrayBuffer && !bufferUrls.has(value)) {
            const url = this.responseURL || this.__saganakUrl;
            if (url) {
              bufferUrls.set(value, url);
              sniffBuffer(url, value);
            }
          }
        } catch (e) { /* yok say */ }
        return value;
      },
    });
  }
})();
