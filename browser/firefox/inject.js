"use strict";

// Sayfanın kendi bağlamında (MAIN world) çalışır. Videolar çoğu zaman MediaSource ile "blob:" adresinden oynatılır;
// gerçek kaynak, sayfanın fetch/XHR ile indirdiği manifest (HLS/DASH) ya da parçalardır. Bu betik oynatıcının
// kullandığı API'leri sarar, hangi blob'un hangi manifest ve parçalardan beslendiğini içerik betiğine bildirir.
(() => {
  if (window.__saganakHook) return;
  window.__saganakHook = true;

  const TAG = "__saganak_stream__";
  const MANIFEST_URL = /\.(m3u8|mpd)(\?|$)/i;
  const MANIFEST_TYPE = /mpegurl|dash\+xml/i;

  const sources = new WeakMap(); // MediaSource → { id, blob, mimes: [], segments: [] }
  const bufferUrls = new WeakMap(); // ArrayBuffer → istenen adres
  const bufferOwner = new WeakMap(); // SourceBuffer → MediaSource
  let nextId = 1;

  function post(data) {
    try {
      window.postMessage({ [TAG]: true, ...data }, "*");
    } catch (e) { /* sayfa kapanıyor */ }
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

  function reportManifest(url, text) {
    post({ kind: "manifest", url, text: text.length > 2_000_000 ? text.slice(0, 2_000_000) : text });
  }

  // --- MediaSource ve blob eşleşmesi ---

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
        const url = buffer && bufferUrls.get(buffer);
        const ms = bufferOwner.get(this);
        const info = ms && sources.get(ms);
        if (url && info && info.segments.length < 400 && !info.segments.includes(url)) {
          info.segments.push(url);
          // İlk birkaç parça eşleşme için yeterli; sonrası seyrek bildirilir.
          if (info.segments.length <= 6 || info.segments.length % 50 === 0) {
            post({ kind: "segment", id: info.id, blob: info.blob || null, url, mimes: info.mimes });
          }
        }
      } catch (e) { /* oynatmayı asla bozma */ }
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
        if (looksLikeManifest(url, type)) {
          resp.clone().text().then((text) => { if (looksLikeManifest(url, type, text)) reportManifest(url, text); }).catch(() => {});
        }
        const origArrayBuffer = resp.arrayBuffer;
        resp.arrayBuffer = function () {
          return origArrayBuffer.apply(this, arguments).then((buf) => {
            bufferUrls.set(buf, url);
            return buf;
          });
        };
      } catch (e) { /* yanıtı olduğu gibi bırak */ }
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
        if (xhr.responseType === "arraybuffer" && xhr.response) {
          bufferUrls.set(xhr.response, url);
        } else if ((xhr.responseType === "" || xhr.responseType === "text") && looksLikeManifest(url, type, xhr.responseText)) {
          reportManifest(url, xhr.responseText);
        }
      } catch (e) { /* yok say */ }
    });
    return origSend.apply(this, arguments);
  };
})();
