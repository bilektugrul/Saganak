"use strict";

(() => {
  if (window.__saganakScanner) return;
  window.__saganakScanner = true;

  const LAZY_ATTRIBUTES = [
    "data-src", "data-srcset", "data-original", "data-lazy", "data-lazy-src", "data-full", "data-full-src",
    "data-zoom", "data-zoom-image", "data-large", "data-large-file", "data-hi-res", "data-hires", "data-image",
    "data-video", "data-video-src", "data-url", "data-href", "data-mp4", "data-webm", "data-poster",
  ];
  const FILE_LINK = /\.(mp4|m4v|mkv|webm|mov|avi|wmv|flv|mpe?g|3gp|ts|ogv|mp3|m4a|aac|flac|wav|ogg|oga|opus|wma|jpe?g|png|gif|webp|avif|bmp|svg|tiff?|heic|jxl|m3u8|mpd|pdf|epub|docx?|xlsx?|pptx?|zip|rar|7z|tar|gz|tgz|bz2|xz|iso|exe|msi|apk|deb|rpm|dmg)(\?|$)/i;

  const seen = new Set();
  let pending = [];
  let flushTimer = 0;
  /** Derin taramada o an okunan sayfa; adresler ona göre çözülür ve öğeler onun adresiyle gönderilir. */
  let crawled = null;

  function absolute(raw) {
    if (!raw) return null;
    const value = String(raw).trim();
    if (!value || value.startsWith("data:") || value.startsWith("javascript:")) return null;
    try {
      const u = new URL(value, crawled ? crawled.url : document.baseURI);
      if (u.protocol !== "http:" && u.protocol !== "https:" && u.protocol !== "blob:") return null;
      u.hash = "";
      return u.href;
    } catch (e) {
      return null;
    }
  }

  /** srcset içinden en büyük adayı seçer ("a.jpg 320w, b.jpg 1080w" ya da "1x, 2x"). */
  function largestFromSrcset(srcset) {
    if (!srcset) return null;
    let best = null;
    let bestScore = -1;
    for (const part of srcset.split(/,\s+(?=\S)/)) {
      const [url, descriptor] = part.trim().split(/\s+/);
      if (!url) continue;
      const n = parseFloat(descriptor) || 1;
      const score = descriptor && descriptor.endsWith("w") ? n : n * 1000;
      if (score > bestScore) { bestScore = score; best = url; }
    }
    return best;
  }

  function add(raw, info) {
    const url = absolute(raw);
    if (!url || seen.has(url)) return;
    seen.add(url);
    pending.push(Object.assign({ url, source: "page" }, crawled ? { referer: crawled.url, via: "deep" } : null, info));
    if (!flushTimer) flushTimer = setTimeout(flush, 250);
  }

  function flush() {
    flushTimer = 0;
    if (!pending.length) return;
    const items = pending;
    pending = [];
    browser.runtime.sendMessage({ type: "found", items, page: location.href, title: document.title }).catch(() => {});
  }

  function scanImage(img) {
    const info = {
      kind: "image",
      width: img.naturalWidth || img.width || 0,
      height: img.naturalHeight || img.height || 0,
      title: img.alt || img.title || "",
    };
    // Önce en büyük srcset adayı; küçük kopyalar ayrıca eklenmez.
    const big = largestFromSrcset(img.getAttribute("srcset")) || largestFromSrcset(img.getAttribute("data-srcset"));
    if (big) add(big, Object.assign({}, info, { width: 0, height: 0 }));
    else add(img.currentSrc || img.src, info);
    for (const attr of LAZY_ATTRIBUTES) {
      const v = img.getAttribute(attr);
      if (v) add(attr.endsWith("srcset") ? largestFromSrcset(v) : v, { kind: "image", title: info.title });
    }
    const link = img.closest("a[href]");
    if (link && FILE_LINK.test(link.href)) add(link.href, { title: info.title, thumb: img.currentSrc || img.src });
  }

  function scanMedia(el) {
    const kind = el.tagName === "AUDIO" ? "audio" : "video";
    const info = {
      kind,
      width: el.videoWidth || 0,
      height: el.videoHeight || 0,
      duration: Number.isFinite(el.duration) ? Math.round(el.duration) : 0,
      title: el.title || (crawled ? crawled.title : document.title),
      thumb: el.poster ? absolute(el.poster) : null,
    };
    add(el.currentSrc || el.src, info);
    for (const source of el.querySelectorAll("source[src]")) add(source.src, Object.assign({}, info, { mime: source.type || null }));
    for (const track of el.querySelectorAll("track[src]")) add(track.src, { kind: "document", title: track.label || "" });
    if (el.poster) add(el.poster, { kind: "image", title: info.title });
  }

  function scanElement(el) {
    switch (el.tagName) {
      case "IMG":
        scanImage(el);
        break;
      case "VIDEO":
      case "AUDIO":
        scanMedia(el);
        break;
      case "SOURCE":
        if (el.parentElement && el.parentElement.tagName === "PICTURE") {
          add(largestFromSrcset(el.getAttribute("srcset")), { kind: "image" });
        }
        break;
      case "A": {
        const href = el.getAttribute("href");
        if (href && (FILE_LINK.test(href) || el.hasAttribute("download"))) {
          const download = (el.getAttribute("download") || "").trim();
          add(el.href, { name: download || undefined, title: (download || el.textContent || "").trim().slice(0, 200) });
        }
        break;
      }
      case "EMBED":
      case "OBJECT":
        add(el.getAttribute("src") || el.getAttribute("data"), {});
        break;
    }
    if (el.tagName !== "IMG") {
      for (const attr of LAZY_ATTRIBUTES) {
        const v = el.getAttribute && el.getAttribute(attr);
        if (v && (FILE_LINK.test(v) || attr.includes("video") || attr.includes("image"))) {
          add(attr.endsWith("srcset") ? largestFromSrcset(v) : v, {});
        }
      }
    }
  }

  function scanBackground(el) {
    const bg = getComputedStyle(el).backgroundImage;
    if (!bg || bg === "none") return;
    for (const m of bg.matchAll(/url\(["']?([^"')]+)["']?\)/g)) {
      const rect = el.getBoundingClientRect();
      add(m[1], { kind: "image", width: Math.round(rect.width), height: Math.round(rect.height), background: true });
    }
  }

  function scanMeta(doc = document) {
    const props = {
      "og:image": "image", "og:image:url": "image", "og:image:secure_url": "image", "twitter:image": "image",
      "og:video": "video", "og:video:url": "video", "og:video:secure_url": "video", "twitter:player:stream": "video",
      "og:audio": "audio", "og:audio:url": "audio",
    };
    for (const meta of doc.querySelectorAll("meta[property], meta[name]")) {
      const key = (meta.getAttribute("property") || meta.getAttribute("name") || "").toLowerCase();
      if (props[key]) add(meta.content, { kind: props[key], title: doc.title });
    }
    for (const link of doc.querySelectorAll("link[rel~='image_src'], link[rel='preload'][as='image'], link[rel='preload'][as='video']")) {
      add(link.href, { kind: link.getAttribute("as") === "video" ? "video" : "image" });
    }
    for (const script of doc.querySelectorAll("script[type='application/ld+json']")) {
      try {
        walkJsonLd(JSON.parse(script.textContent));
      } catch (e) { /* bozuk JSON-LD yok sayılır */ }
    }
  }

  function walkJsonLd(node, depth = 0) {
    if (!node || depth > 8) return;
    if (Array.isArray(node)) {
      for (const n of node) walkJsonLd(n, depth + 1);
      return;
    }
    if (typeof node !== "object") return;
    const type = String(node["@type"] || "").toLowerCase();
    const kind = type.includes("video") ? "video" : type.includes("audio") ? "audio" : type.includes("image") ? "image" : null;
    for (const key of ["contentUrl", "embedUrl"]) {
      if (typeof node[key] === "string" && (kind || FILE_LINK.test(node[key]))) add(node[key], { kind, title: node.name || "" });
    }
    if (typeof node.thumbnailUrl === "string") add(node.thumbnailUrl, { kind: "image" });
    for (const value of Object.values(node)) if (value && typeof value === "object") walkJsonLd(value, depth + 1);
  }

  /** Belgeyi ve açık Shadow DOM'ları dolaşır. */
  function scanTree(root) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
    let el = walker.currentNode;
    let count = 0;
    while (el) {
      if (el.nodeType === 1) {
        scanElement(el);
        // Hesaplanmış stil pahalı; yalnızca makul sayıda öğede bakılır. Ayrıştırılan sayfaların stili yoktur.
        if (!crawled && count++ < 4000) scanBackground(el);
        if (el.shadowRoot) scanTree(el.shadowRoot);
      }
      el = walker.nextNode();
    }
  }

  function scanAll() {
    scanTree(document.documentElement);
    scanMeta();
    flush();
  }

  let mutationTimer = 0;
  const observer = new MutationObserver((mutations) => {
    for (const m of mutations) {
      for (const node of m.addedNodes) if (node.nodeType === 1) pendingRoots.add(node);
      if (m.type === "attributes" && m.target.nodeType === 1) pendingRoots.add(m.target);
    }
    if (!mutationTimer) mutationTimer = setTimeout(scanPendingRoots, 500);
  });
  const pendingRoots = new Set();

  function scanPendingRoots() {
    mutationTimer = 0;
    const roots = [...pendingRoots];
    pendingRoots.clear();
    for (const root of roots) if (root.isConnected) scanTree(root);
    flush();
  }

  async function autoScroll(maxSteps = 60) {
    let lastHeight = -1;
    let still = 0;
    for (let i = 0; i < maxSteps && still < 3; i++) {
      window.scrollBy(0, Math.max(400, window.innerHeight * 0.9));
      await new Promise((r) => setTimeout(r, 450));
      const h = document.documentElement.scrollHeight;
      if (window.innerHeight + window.scrollY >= h - 4 && h === lastHeight) still++;
      else still = 0;
      lastHeight = h;
    }
    scanAll();
  }

  // --- Derin tarama: aynı sitedeki bağlantılı sayfalar indirilip aynı yolla taranır ---

  let deep = null;

  function sameSiteLinks(doc, baseUrl, origin) {
    const links = new Set();
    for (const a of doc.querySelectorAll("a[href]")) {
      try {
        const u = new URL(a.getAttribute("href"), baseUrl);
        u.hash = "";
        if (u.origin === origin && !FILE_LINK.test(u.pathname)) links.add(u.href);
      } catch (e) { /* geçersiz adres */ }
    }
    return [...links];
  }

  function report(state) {
    browser.runtime.sendMessage(Object.assign({ type: "deep-progress" }, state)).catch(() => {});
  }

  async function deepScan(depth, maxPages) {
    const controller = new AbortController();
    const state = { running: true, done: 0, total: 0, found: 0 };
    deep = { controller, state };
    const origin = location.origin;
    const visited = new Set([location.href.split("#")[0]]);
    let level = sameSiteLinks(document, document.baseURI, origin).filter((u) => !visited.has(u));
    const before = seen.size;
    try {
      for (let d = 1; d <= depth && level.length && !controller.signal.aborted; d++) {
        const next = new Set();
        const batch = level.slice(0, Math.max(0, maxPages - visited.size + 1));
        for (const u of batch) visited.add(u);
        state.total += batch.length;
        report(state);
        let index = 0;
        const worker = async () => {
          while (index < batch.length && !controller.signal.aborted) {
            const url = batch[index++];
            try {
              const res = await fetch(url, { credentials: "include", signal: controller.signal });
              const type = res.headers.get("content-type") || "";
              if (res.ok && type.includes("html")) {
                const doc = new DOMParser().parseFromString(await res.text(), "text/html");
                const finalUrl = res.url || url;
                const base = doc.createElement("base");
                base.href = finalUrl;
                doc.head.prepend(base);
                crawled = { url: finalUrl, title: doc.title };
                scanTree(doc.documentElement);
                scanMeta(doc);
                crawled = null;
                flush();
                if (d < depth) for (const link of sameSiteLinks(doc, finalUrl, origin)) if (!visited.has(link)) next.add(link);
              }
            } catch (e) {
              crawled = null;
            }
            state.done++;
            state.found = seen.size - before;
            report(state);
          }
        };
        await Promise.all([worker(), worker(), worker(), worker()]);
        level = [...next];
      }
    } finally {
      state.running = false;
      state.cancelled = controller.signal.aborted;
      deep = null;
      report(state);
    }
    return state;
  }

  browser.runtime.onMessage.addListener((msg) => {
    if (msg.type === "rescan") {
      seen.clear();
      scanAll();
    } else if (msg.type === "autoscroll" && window === window.top) {
      return autoScroll().then(() => ({ ok: true }));
    } else if (msg.type === "deep-start" && window === window.top) {
      if (!deep) deepScan(msg.depth || 1, msg.maxPages || 50);
      return Promise.resolve({ ok: true });
    } else if (msg.type === "deep-cancel" && window === window.top) {
      if (deep) deep.controller.abort();
      return Promise.resolve({ ok: true });
    } else if (msg.type === "deep-state" && window === window.top) {
      return Promise.resolve(deep ? deep.state : null);
    } else if (msg.type === "overlay") {
      setOverlay(msg.on);
    }
    return undefined;
  });

  // Alt ya da Shift ile tıklanan bağlantının indirmesi Firefox'ta kalır.
  document.addEventListener("click", (e) => {
    if ((e.altKey || e.shiftKey) && e.target instanceof Element && e.target.closest("a[href]")) {
      browser.runtime.sendMessage({ type: "bypass" }).catch(() => {});
    }
  }, true);

  // inject.js (sayfa bağlamı) MediaSource, manifest ve parça olaylarını buraya iletir.
  window.addEventListener("message", (e) => {
    if (e.source !== window || !e.data || e.data.__saganak_stream__ !== true) return;
    const { __saganak_stream__, ...event } = e.data;
    browser.runtime.sendMessage({ type: "stream-event", event, page: location.href }).catch(() => {});
  });

  // --- Öğelerin üstündeki "Sağanak ile indir" düğmesi ---
  // Sayfanın stilleri karışmasın diye düğmeler kapalı bir Shadow DOM'da, öğelerin ekrandaki yerine sabitlenerek çizilir.

  const OVERLAY_LABEL = "Sağanak ile indir";
  const OVERLAY_STYLE = `
    button {
      position: fixed;
      transform: translateX(-100%);
      max-width: 300px;
      pointer-events: auto;
      font: 600 12px/1.3 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
      color: #fff;
      background: #3d6bff;
      border: 0;
      border-radius: 999px;
      padding: 6px 12px;
      box-shadow: 0 2px 8px rgba(0, 0, 0, 0.35);
      cursor: pointer;
      opacity: 0.92;
      text-align: left;
    }
    button:hover { opacity: 1; }
    button[disabled] { cursor: default; border-radius: 12px; }
  `;

  const overlay = { on: false, outer: true, host: null, root: null, buttons: new Map(), timer: 0, frame: 0 };

  function readOverlayPosition(settings) {
    overlay.outer = !settings || settings.overlayPosition !== "inner";
    scheduleOverlay();
  }

  browser.storage.local.get("settings").then((r) => readOverlayPosition(r.settings), () => {});
  browser.storage.onChanged.addListener((changes, area) => {
    if (area === "local" && changes.settings) readOverlayPosition(changes.settings.newValue);
  });

  function mediaUrl(el) {
    if (el.tagName === "IMG") return absolute(largestFromSrcset(el.getAttribute("srcset")) || el.currentSrc || el.src);
    const source = el.querySelector("source[src]");
    return absolute(el.currentSrc || el.src || (source && source.src));
  }

  function overlayCandidate(el, rect) {
    if (rect.bottom <= 0 || rect.right <= 0 || rect.top >= innerHeight || rect.left >= innerWidth) return false;
    if (el.tagName === "IMG") return rect.width >= 150 && rect.height >= 150 && el.naturalWidth >= 200;
    if (el.tagName === "AUDIO") return rect.width >= 150 && rect.height >= 20;
    return rect.width >= 160 && rect.height >= 90;
  }

  function overlayButton(el) {
    const button = document.createElement("button");
    button.textContent = OVERLAY_LABEL;
    // Oynatıcı tıklamayı oynat/duraklat sanmasın.
    for (const type of ["pointerdown", "pointerup", "mousedown", "mouseup", "dblclick"]) {
      button.addEventListener(type, (e) => e.stopPropagation());
    }
    button.addEventListener("click", async (e) => {
      e.preventDefault();
      e.stopPropagation();
      const url = mediaUrl(el);
      if (!url || button.disabled) return;
      button.disabled = true;
      button.textContent = "Gönderiliyor…";
      const kind = el.tagName === "IMG" ? "image" : el.tagName === "AUDIO" ? "audio" : "video";
      const res = await browser.runtime.sendMessage({ type: "overlay-download", url, kind, page: location.href, title: document.title })
        .catch((err) => ({ via: "none", error: String(err) }));
      button.textContent = res.via === "saganak" ? "Sağanak'a gönderildi"
        : res.via === "firefox" ? "Sağanak'a ulaşılamadı; Firefox ile indiriliyor"
        : res.error ? `İndirilemedi: ${res.error}`
        : res.skipped ? "Bu akış indirilemiyor (DRM ya da canlı yayın)" : "İndirilemedi";
      setTimeout(() => {
        button.disabled = false;
        button.textContent = OVERLAY_LABEL;
      }, 3500);
    });
    return button;
  }

  function refreshOverlay() {
    overlay.frame = 0;
    if (!overlay.on) return;
    if (!overlay.host) {
      overlay.host = document.createElement("saganak-overlay");
      overlay.host.style.cssText = "all: initial; position: fixed; inset: 0; pointer-events: none; z-index: 2147483647;";
      overlay.root = overlay.host.attachShadow({ mode: "closed" });
      const style = document.createElement("style");
      style.textContent = OVERLAY_STYLE;
      overlay.root.append(style);
    }
    if (!overlay.host.isConnected) document.documentElement.append(overlay.host);
    const shown = new Set();
    for (const el of document.querySelectorAll("video, audio, img")) {
      const rect = el.getBoundingClientRect();
      if (!overlayCandidate(el, rect) || !mediaUrl(el)) continue;
      shown.add(el);
      let button = overlay.buttons.get(el);
      if (!button) {
        button = overlayButton(el);
        overlay.buttons.set(el, button);
        overlay.root.append(button);
      }
      // Dışta düğme öğenin üst kenarının hemen üstünde durur; üstte yer yoksa içe girer.
      const height = button.offsetHeight || 26;
      const outside = overlay.outer && rect.top - height - 4 >= 0;
      button.style.top = `${outside ? rect.top - height - 4 : Math.max(rect.top, 0) + 8}px`;
      button.style.left = `${Math.min(rect.right, innerWidth) - (outside ? 0 : 8)}px`;
    }
    for (const [el, button] of overlay.buttons) {
      if (!shown.has(el)) {
        button.remove();
        overlay.buttons.delete(el);
      }
    }
  }

  function scheduleOverlay() {
    if (overlay.on && !overlay.frame) overlay.frame = requestAnimationFrame(refreshOverlay);
  }

  function setOverlay(on) {
    overlay.on = on;
    clearInterval(overlay.timer);
    if (on) {
      // Oynatıcılar boyut ve yer değiştirebilir; kaydırma dışında da arada bir yeniden yerleştirilir.
      overlay.timer = setInterval(scheduleOverlay, 500);
      scheduleOverlay();
      return;
    }
    for (const button of overlay.buttons.values()) button.remove();
    overlay.buttons.clear();
    if (overlay.host) overlay.host.remove();
  }

  addEventListener("scroll", scheduleOverlay, { capture: true, passive: true });
  addEventListener("resize", scheduleOverlay, { passive: true });

  function start() {
    scanAll();
    observer.observe(document.documentElement, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["src", "srcset", "href", "poster", ...LAZY_ATTRIBUTES],
    });
    browser.runtime.sendMessage({ type: "overlay-state" }).then((on) => setOverlay(!!on), () => {});
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start, { once: true });
  else start();
})();
