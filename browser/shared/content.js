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
  const WORKER_MEDIA = "worker-media:";
  let pending = [];
  let flushTimer = 0;
  /** The page being read during a deep scan; addresses resolve against it and items are sent with its address. */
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

  /** Picks the largest candidate in a srcset ("a.jpg 320w, b.jpg 1080w" or "1x, 2x"). */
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
    // The largest srcset candidate first; smaller copies aren't added separately.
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
      } catch (e) { /* broken JSON-LD is ignored */ }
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

  /** Walks the document and open Shadow DOMs. */
  function scanTree(root) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
    let el = walker.currentNode;
    let count = 0;
    while (el) {
      if (el.nodeType === 1) {
        scanElement(el);
        // Computed style is costly; it's checked only on a reasonable number of elements. Parsed pages have no style.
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

  // --- Deep scan: linked pages on the same site are downloaded and scanned the same way ---

  let deep = null;

  function sameSiteLinks(doc, baseUrl, origin) {
    const links = new Set();
    for (const a of doc.querySelectorAll("a[href]")) {
      try {
        const u = new URL(a.getAttribute("href"), baseUrl);
        u.hash = "";
        if (u.origin === origin && !FILE_LINK.test(u.pathname)) links.add(u.href);
      } catch (e) { /* invalid address */ }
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
    } else if (msg.type === "featured-members") {
      const featured = featuredMembers();
      if (featured) return Promise.resolve(featured);
    }
    return undefined;
  });

  // A download from a link clicked with Alt or Shift stays in Firefox.
  document.addEventListener("click", (e) => {
    if ((e.altKey || e.shiftKey) && e.target instanceof Element && e.target.closest("a[href]")) {
      browser.runtime.sendMessage({ type: "bypass" }).catch(() => {});
    }
  }, true);

  // Magnet links open in the app; when it doesn't want or get them, the browser goes on as if nothing had happened.
  window.addEventListener("click", (e) => {
    const magnet = clickedMagnet(e);
    if (!magnet) return;
    e.preventDefault();
    browser.runtime.sendMessage({ type: "magnet", url: magnet })
      .catch(() => null)
      .then((res) => { if (!res || !res.taken) location.href = magnet; });
  });

  // inject.js (page context) forwards MediaSource, manifest and segment events here.
  window.addEventListener("message", (e) => {
    if (e.source !== window || !e.data || e.data.__saganak_stream__ !== true) return;
    const { __saganak_stream__, ...event } = e.data;
    browser.runtime.sendMessage({ type: "stream-event", event, page: location.href }).catch(() => {});
  });

  // --- "Download with Sağanak" button over items ---
  // So page styles don't interfere, buttons are drawn in a closed Shadow DOM, pinned to where the items are on screen.
  // Overlapping items (e.g. a video and its cover image) share one button, which opens a menu asking what to download.

  const OVERLAY_STYLE = `
    :host { all: initial; }
    .box {
      position: fixed;
      transform: translateX(-100%) scale(var(--scale, 1));
      transform-origin: top right;
      pointer-events: auto;
      font: 500 13px/1.35 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
      color: #eef1f8;
      width: max-content;
    }
    button { font: inherit; color: inherit; border: 0; background: none; cursor: pointer; padding: 0; text-align: start; }
    .bar {
      display: flex;
      align-items: stretch;
      margin-left: auto;
      width: max-content;
      height: 34px;
      background: #3d6bff;
      border-radius: 10px;
      box-shadow: 0 4px 14px rgba(10, 20, 60, 0.35), 0 1px 0 rgba(255, 255, 255, 0.18) inset;
      overflow: hidden;
      opacity: 0.94;
      transition: opacity 0.15s, box-shadow 0.15s;
    }
    .bar:hover { opacity: 1; box-shadow: 0 6px 20px rgba(10, 20, 60, 0.45), 0 1px 0 rgba(255, 255, 255, 0.2) inset; }
    .bar > * { display: flex; align-items: center; }
    .bar > * + * { border-inline-start: 1px solid rgba(255, 255, 255, 0.18); }
    .bar button:hover { background: rgba(255, 255, 255, 0.12); }
    .handle { width: 16px; justify-content: center; cursor: grab; color: rgba(255, 255, 255, 0.7); }
    .handle:active { cursor: grabbing; }
    .handle svg { width: 8px; height: 14px; }
    .main { gap: 8px; padding: 0 12px 0 10px; font-weight: 600; white-space: nowrap; }
    .main svg { width: 16px; height: 16px; flex: none; }
    .main[disabled] { cursor: default; }
    .badge {
      font-size: 11px;
      font-weight: 700;
      padding: 2px 6px;
      border-radius: 6px;
      background: rgba(255, 255, 255, 0.22);
      min-width: 28px;
      text-align: center;
    }
    .badge.loading {
      color: transparent;
      background: linear-gradient(90deg, rgba(255,255,255,.15) 0%, rgba(255,255,255,.4) 50%, rgba(255,255,255,.15) 100%);
      background-size: 200% 100%;
      animation: shimmer 1.1s linear infinite;
    }
    @keyframes shimmer { from { background-position: 200% 0; } to { background-position: -200% 0; } }
    .chev, .close { width: 30px; justify-content: center; }
    .chev svg, .close svg { width: 12px; height: 12px; }
    .menu {
      margin-top: 6px;
      margin-left: auto;
      width: 340px;
      max-height: min(70vh, 560px);
      overflow: auto;
      overscroll-behavior: contain;
      background: #171b26;
      border: 1px solid rgba(255, 255, 255, 0.08);
      border-radius: 14px;
      padding: 6px;
      box-shadow: 0 12px 40px rgba(0, 0, 0, 0.5);
      scrollbar-width: thin;
    }
    .menu[hidden] { display: none; }
    .box.open { z-index: 2; }
    .box.up .menu { position: absolute; right: 0; bottom: 40px; margin: 0; }
    .head { display: flex; gap: 10px; padding: 8px; align-items: center; }
    .thumb { width: 72px; height: 40px; border-radius: 6px; object-fit: cover; background: #2a3042; flex: none; }
    .head .text { min-width: 0; }
    .title { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 230px; }
    .sub { color: #8d96ad; font-size: 12px; margin-top: 2px; }
    .chips { display: flex; flex-wrap: wrap; gap: 6px; padding: 4px 8px 6px; align-items: center; }
    .chips .label { color: #8d96ad; font-size: 11px; margin-inline-end: 2px; }
    .chip {
      padding: 4px 10px;
      border-radius: 999px;
      border: 1px solid rgba(255, 255, 255, 0.14);
      font-size: 12px;
    }
    .chip:hover { background: rgba(255, 255, 255, 0.06); }
    .chip.on { background: #3d6bff; border-color: #3d6bff; color: #fff; }
    .best {
      display: flex;
      align-items: center;
      gap: 10px;
      width: calc(100% - 8px);
      margin: 4px;
      padding: 10px 12px;
      border-radius: 10px;
      background: linear-gradient(135deg, #3d6bff, #5b4dff);
      color: #fff;
      box-sizing: border-box;
    }
    .best svg { width: 18px; height: 18px; flex: none; }
    .best .what { flex: 1; font-weight: 600; }
    .best .info { font-size: 12px; opacity: 0.9; white-space: nowrap; }
    .section { padding: 10px 10px 4px; color: #8d96ad; font-size: 11px; font-weight: 700; letter-spacing: 0.06em; }
    .row {
      display: flex;
      align-items: center;
      gap: 10px;
      width: 100%;
      padding: 8px 10px;
      border-radius: 8px;
      box-sizing: border-box;
    }
    .row:hover, .row:focus-visible, .row.focus { background: rgba(61, 107, 255, 0.18); outline: none; }
    .row .q { font-weight: 600; min-width: 52px; }
    .row .d { flex: 1; color: #a3abbf; font-size: 12px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .row .s { color: #c9cfdd; font-size: 12px; white-space: nowrap; }
    .tag { font-size: 10px; font-weight: 700; padding: 1px 5px; border-radius: 4px; background: #2a3a7a; color: #b9c8ff; }
    .tag.best-tag { background: #1f5133; color: #9de6b6; }
    .check { display: flex; align-items: center; gap: 8px; padding: 6px 10px; border-radius: 8px; cursor: pointer; }
    .check:hover { background: rgba(255, 255, 255, 0.06); }
    .check input { margin: 0; accent-color: #3d6bff; }
    .sep { height: 1px; background: rgba(255, 255, 255, 0.08); margin: 6px 4px; }
    .action { display: flex; align-items: center; gap: 10px; width: 100%; padding: 8px 10px; border-radius: 8px; box-sizing: border-box; color: #d5dae6; }
    .action:hover, .action.focus { background: rgba(255, 255, 255, 0.07); }
    .action .k { margin-inline-start: auto; font-size: 11px; color: #8d96ad; border: 1px solid rgba(255,255,255,.15); border-radius: 4px; padding: 0 5px; }
    .action .tick { margin-inline-start: auto; color: #6f8dff; }
    .empty { padding: 14px 10px; color: #8d96ad; text-align: center; }
    .status { padding: 0 12px; display: flex; align-items: center; white-space: nowrap; font-weight: 600; }
  `;

  const ICONS = {
    download: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v11m0 0-4.5-4.5M12 15l4.5-4.5M5 19h14"/></svg>',
    chevron: '<svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 4.5 6 7.5l3-3"/></svg>',
    close: '<svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M3 3l6 6M9 3 3 9"/></svg>',
    handle: '<svg viewBox="0 0 8 14" fill="currentColor"><circle cx="2" cy="2" r="1.2"/><circle cx="6" cy="2" r="1.2"/><circle cx="2" cy="7" r="1.2"/><circle cx="6" cy="7" r="1.2"/><circle cx="2" cy="12" r="1.2"/><circle cx="6" cy="12" r="1.2"/></svg>',
  };

  const overlay = {
    on: false, outer: true, badge: true, hideFullscreen: false, blocked: [], scale: 1, label: true,
    host: null, root: null, boxes: new Map(), hidden: new WeakSet(), timer: 0, frame: 0, open: null,
  };
  const SITE = location.hostname.replace(/^www\./, "");

  function readOverlaySettings(settings) {
    const s = settings || {};
    overlay.outer = s.overlayPosition !== "inner";
    overlay.badge = s.overlayBadge !== false;
    const size = OVERLAY_SIZES[s.overlaySize];
    overlay.scale = size ? size.scale : Math.min(160, Math.max(60, Number(s.overlayScale) || 100)) / 100;
    overlay.label = size ? size.label : s.overlayLabel !== false;
    if (overlay.root) for (const box of overlay.boxes.values()) sizeBox(box);
    overlay.hideFullscreen = !!s.overlayHideFullscreen;
    overlay.blocked = Array.isArray(s.overlayBlocked) ? s.overlayBlocked : [];
    scheduleOverlay();
  }

  /** The button sizes the settings offer; any other value means the custom size. */
  const OVERLAY_SIZES = {
    small: { scale: 0.85, label: false },
    normal: { scale: 1, label: true },
    large: { scale: 1.2, label: true },
  };

  function sizeBox(box) {
    box.el.style.setProperty("--scale", String(overlay.scale));
    box.text.hidden = !overlay.label;
    box.main.title = overlay.label ? "" : box.text.textContent;
  }

  function siteBlocked() {
    return overlay.blocked.some((h) => SITE === h || SITE.endsWith("." + h));
  }

  browser.storage.local.get("settings").then((r) => {
    readOverlaySettings(r.settings);
  }, () => {});
  browser.storage.onChanged.addListener((changes, area) => {
    if (area !== "local") return;
    if (changes.settings) readOverlaySettings(changes.settings.newValue);
  });

  function saveSettingsPatch(patch) {
    browser.storage.local.get("settings").then((r) => {
      browser.storage.local.set({ settings: Object.assign({}, r.settings, patch) });
    }, () => {});
  }

  function mediaUrl(el) {
    if (el.tagName === "IMG") return absolute(largestFromSrcset(el.getAttribute("srcset")) || el.currentSrc || el.src);
    const source = el.querySelector("source[src]");
    const url = absolute(el.currentSrc || el.src || (source && source.src));
    // A player in a worker hands the video a MediaSourceHandle; the background knows which file it plays.
    return url || (el.srcObject && !(el.srcObject instanceof MediaStream) ? WORKER_MEDIA : null);
  }

  function mediaKind(el) {
    return el.tagName === "IMG" ? "image" : el.tagName === "AUDIO" ? "audio" : "video";
  }

  function overlayCandidate(el, rect) {
    if (!overlayInView(rect)) return false;
    if (el.tagName === "IMG") return rect.width >= 150 && rect.height >= 150 && el.naturalWidth >= 200;
    if (el.tagName === "AUDIO") return rect.width >= 150 && rect.height >= 20;
    return rect.width >= 160 && rect.height >= 90;
  }

  /** How an element's box cuts off and holds what is inside it. */
  function boxTraits(el, seen) {
    let traits = seen.get(el);
    if (!traits) {
      const s = getComputedStyle(el);
      const holdsFixed = s.transform !== "none" || s.filter !== "none" || s.perspective !== "none";
      const boxed = s.display !== "inline" && s.display !== "contents";
      const x = boxed && s.overflowX !== "visible";
      const y = boxed && s.overflowY !== "visible";
      traits = {
        position: s.position,
        holdsFixed,
        holdsAbsolute: holdsFixed || s.position !== "static",
        x,
        y,
        scrolls: y && /auto|scroll/.test(s.overflowY),
        rect: x || y ? el.getBoundingClientRect() : null,
      };
      seen.set(el, traits);
    }
    return traits;
  }

  /**
   * The part of the item its scrolling lists and other boxes around let through, or null when too little of it is left;
   * `ceiling` is the top of the innermost list it scrolls in. `seen` keeps what was read about the boxes.
   */
  function visiblePart(el, rect, seen) {
    const part = { top: rect.top, left: rect.left, right: rect.right, bottom: rect.bottom, ceiling: 0 };
    let position = getComputedStyle(el).position;
    for (let n = el.parentElement; n && n !== document.body && n !== document.documentElement; n = n.parentElement) {
      const box = boxTraits(n, seen);
      if (position === "fixed" ? !box.holdsFixed : position === "absolute" && !box.holdsAbsolute) continue;
      if (box.x) {
        part.left = Math.max(part.left, box.rect.left);
        part.right = Math.min(part.right, box.rect.right);
      }
      if (box.y) {
        part.top = Math.max(part.top, box.rect.top);
        part.bottom = Math.min(part.bottom, box.rect.bottom);
        if (box.scrolls) part.ceiling = Math.max(part.ceiling, box.rect.top);
      }
      position = box.position;
    }
    part.width = part.right - part.left;
    part.height = part.bottom - part.top;
    const enough = part.width >= Math.min(rect.width, 80) && part.height >= Math.min(rect.height, 40);
    return enough && overlayInView(part) ? part : null;
  }

  function overlayInView(rect) {
    return rect.bottom > 0 && rect.right > 0 && rect.top < innerHeight && rect.left < innerWidth;
  }

  function commonAncestor(a, b) {
    for (let n = a; n; n = n.parentElement) if (n.contains(b)) return n;
    return null;
  }

  /**
   * Whether the item is really visible on screen or behind a dialog or overlay. Players put transparent layers over the
   * video; if the top layer is inside the same small box as the item, the item counts as visible.
   */
  function onTop(el, rect, part) {
    const points = [[0.5, 0.5], [0.25, 0.25], [0.75, 0.25], [0.25, 0.75], [0.75, 0.75]];
    for (const [fx, fy] of points) {
      const x = part.left + part.width * fx;
      const y = part.top + part.height * fy;
      if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) continue;
      const top = document.elementsFromPoint(x, y).find((n) => n !== overlay.host);
      if (!top) continue;
      if (top === el || el.contains(top) || top.contains(el)) return true;
      const common = commonAncestor(top, el);
      if (!common || common === document.body || common === document.documentElement) continue;
      const box = common.getBoundingClientRect();
      if (box.width <= rect.width * 1.6 + 120 && box.height <= rect.height * 1.6 + 120) return true;
    }
    return false;
  }

  function overlapRatio(a, b) {
    const w = Math.min(a.right, b.right) - Math.max(a.left, b.left);
    const h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
    if (w <= 0 || h <= 0) return 0;
    return (w * h) / Math.min(a.width * a.height, b.width * b.height);
  }

  /** Groups visible items: largely overlapping ones in one group; a video leads the group, otherwise the largest. */
  function overlayGroups() {
    const found = [];
    const seen = new Map();
    for (const el of document.querySelectorAll("video, audio, img")) {
      const rect = el.getBoundingClientRect();
      if (!overlayCandidate(el, rect) || !mediaUrl(el)) continue;
      const part = visiblePart(el, rect, seen);
      if (!part || !onTop(el, rect, part)) continue;
      found.push({ el, rect, part });
    }
    const rank = (x) => (x.el.tagName === "VIDEO" ? 2 : x.el.tagName === "AUDIO" ? 1 : 0);
    found.sort((a, b) => rank(b) - rank(a) || b.rect.width * b.rect.height - a.rect.width * a.rect.height);
    const groups = [];
    for (const item of found) {
      const group = groups.find((g) => overlapRatio(g[0].rect, item.rect) >= 0.6);
      if (group) group.push(item);
      else groups.push([item]);
    }
    return groups;
  }

  /** The video the page is about: the one playing, else the largest on screen; with what overlaps it. */
  function featuredMembers() {
    const groups = overlayGroups().filter((g) => g[0].el.tagName === "VIDEO");
    const playing = groups.find((g) => !g[0].el.paused && g[0].el.currentTime > 0);
    const group = playing || groups.find((g) => g[0].rect.width >= 240 && g[0].rect.height >= 135);
    if (!group) return null;
    return { members: group.map((x) => memberInfo(x.el)), page: pageOf(group.map((x) => x.el)), title: document.title, playing: !!playing };
  }

  /** Downloadable sizes of an image: srcset candidates (largest first) and the copy on screen. */
  function imageCandidates(el) {
    const list = [];
    for (const attr of ["srcset", "data-srcset"]) {
      const srcset = el.getAttribute(attr);
      if (!srcset) continue;
      for (const part of srcset.split(/,\s+(?=\S)/)) {
        const [raw, descriptor] = part.trim().split(/\s+/);
        const url = absolute(raw);
        if (!url) continue;
        const n = parseFloat(descriptor) || 1;
        const wide = descriptor && descriptor.endsWith("w");
        list.push({ url, score: wide ? n : n * 1000, desc: wide ? i18n("pxWide", n) : `${n}x` });
      }
    }
    const current = absolute(el.currentSrc || el.src);
    if (current) {
      const shown = list.find((c) => c.url === current);
      if (shown) shown.desc = i18n("onScreen", shown.desc);
      else list.push({ url: current, score: el.naturalWidth || 0, desc: el.naturalWidth ? `${el.naturalWidth}×${el.naturalHeight}` : null });
    }
    return list.sort((a, b) => b.score - a.score).map(({ url, desc }) => ({ url, desc }));
  }

  /**
   * The address of the video an item plays, when it differs from the page's: a feed shows many videos under one
   * address, and yt-dlp needs the video's own.
   */
  function itemPage(el) {
    if (!/(^|\.)tiktok\.com$/.test(SITE)) return null;
    for (let n = el, i = 0; n && i < 12; n = n.parentElement, i++) {
      const id = /^xgwrapper-\d+-(\d+)$/.exec(n.id || "");
      if (id) return `https://www.tiktok.com/@/video/${id[1]}`;
    }
    return null;
  }

  /** The page yt-dlp reads for a button: its video's own address, else the page's. */
  function pageOf(members) {
    for (const el of members) {
      const page = el.tagName !== "IMG" && itemPage(el);
      if (page) return page;
    }
    return location.href;
  }

  function memberInfo(el) {
    const kind = mediaKind(el);
    const info = { url: mediaUrl(el), kind };
    if (kind === "image") info.candidates = imageCandidates(el);
    else {
      info.width = el.videoWidth || 0;
      info.height = el.videoHeight || 0;
      info.duration = Number.isFinite(el.duration) ? el.duration : 0;
      info.poster = el.poster ? absolute(el.poster) : null;
    }
    return info;
  }

  function node(tag, cls, text) {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text != null) el.textContent = text;
    return el;
  }

  function icon(name) {
    const span = node("span");
    span.innerHTML = ICONS[name];
    return span.firstChild;
  }

  function clock(seconds) {
    const s = Math.round(seconds);
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const pad = (n) => String(n).padStart(2, "0");
    return h ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
  }

  function sizeText(row) {
    if (!(row.size > 0)) return "";
    return (row.estimated ? "~" : "") + formatBytes(row.size);
  }

  function formatBytes(n) {
    const units = ["B", "KB", "MB", "GB", "TB"];
    let i = 0;
    let v = n;
    while (v >= 1024 && i < units.length - 1) {
      v /= 1024;
      i++;
    }
    const text = i === 0 ? String(v) : v.toFixed(v >= 100 ? 0 : 1);
    return `${text.replace(".", i18n("decimalSeparator"))} ${units[i]}`;
  }

  function mainLabel(box) {
    const kind = box.members[0] ? mediaKind(box.members[0]) : "video";
    return i18n(kind === "image" ? "ovDownloadImage" : kind === "audio" ? "ovDownloadAudio" : "ovDownloadVideo");
  }

  function bestRow(options) {
    return options && options.rows.find((r) => r.best);
  }

  /** Fills the button: its label, and the best quality on the badge once the menu's options are known. */
  function labelBox(box) {
    if (box.busy) return;
    box.text.textContent = mainLabel(box);
    if (!overlay.label) box.main.title = box.text.textContent;
    const best = bestRow(box.options);
    box.badge.hidden = !overlay.badge || (box.options && !best);
    box.badge.classList.toggle("loading", !box.options);
    box.badge.textContent = best ? (best.kind === "video" ? best.quality : best.container || best.quality) : "";
  }

  async function loadOptions(box, force) {
    const key = box.members.map(mediaUrl).join("\n");
    if (!force && box.options && box.optionsKey === key) return box.options;
    if (box.loading && box.optionsKey === key) return box.loading;
    box.optionsKey = key;
    const members = box.members.slice();
    box.loading = browser.runtime.sendMessage({ type: "overlay-options", members: members.map(memberInfo), page: pageOf(members) })
      .catch(() => null)
      .then((options) => {
        box.loading = null;
        box.options = options && Array.isArray(options.rows) ? options : { rows: [], formats: [], title: document.title, host: SITE };
        box.optionMembers = members;
        labelBox(box);
        return box.options;
      });
    return box.loading;
  }

  function flash(box, text) {
    box.busy = true;
    box.text.textContent = text;
    box.badge.hidden = true;
    setTimeout(() => {
      box.busy = false;
      box.main.disabled = false;
      labelBox(box);
    }, 3500);
  }

  async function sendRow(box, row, picks) {
    if (!row || row.unresolved || box.main.disabled) return;
    closeMenu();
    box.main.disabled = true;
    flash(box, i18n("sending"));
    const el = box.optionMembers[row.member] || box.members[0];
    const info = memberInfo(el);
    const tracks = picks && picks.member === row.member ? picks : {};
    const res = await browser.runtime.sendMessage({
      type: "overlay-download", url: row.url, variant: row.variant || null, kind: mediaKind(el), page: pageOf(box.optionMembers || box.members),
      title: document.title, audio: tracks.audio ? tracks.audio() : null, subtitles: tracks.subtitles ? tracks.subtitles() : null,
      output: row.output || null, poster: info.poster || null, duration: info.duration || 0, ytdlp: row.ytdlp == null ? null : row.ytdlp,
    }).catch((err) => ({ via: "none", error: String(err) }));
    box.text.textContent = res.via === "saganak" ? i18n(res.pending ? "sentWaiting" : "sentToApp")
      : res.via === "firefox" ? i18n("fallbackFirefox")
      : res.error ? i18n("downloadFailedReason", res.error)
      : res.skipped ? i18n("streamUnsupported") : i18n("downloadFailed");
  }

  async function openPage(box, focus) {
    closeMenu();
    const res = await browser.runtime.sendMessage({
      type: "overlay-open-page", members: box.members.map(memberInfo), page: pageOf(box.members), title: document.title, focus,
    }).catch((err) => ({ ok: false, error: String(err) }));
    if (!res || !res.ok) {
      box.main.disabled = true;
      flash(box, i18n("downloadFailedReason", (res && res.error) || ""));
    } else if (res.pending) {
      flash(box, i18n("sentWaiting"));
    }
  }

  function hideBox(box) {
    for (const el of box.members) overlay.hidden.add(el);
    closeMenu();
    scheduleOverlay();
  }

  /** Checkboxes for audio tracks (all on; one always stays on) and subtitles (the player's default on). */
  function trackPicks(tracks, parts) {
    const audio = new Set(tracks.audio);
    if (tracks.audio.length > 1) {
      parts.push(node("div", "section", i18n("ovGroupTracks")));
      for (const name of tracks.audio) {
        parts.push(checkRow(name, true, (input) => {
          if (input.checked) audio.add(name);
          else if (audio.size > 1) audio.delete(name);
          else input.checked = true;
        }));
      }
    }
    const subs = tracks.subtitles.map((s) => Object.assign({}, s, { selected: !!s.default }));
    if (subs.length) {
      parts.push(node("div", "section", i18n("ovGroupSubtitles")));
      subs.forEach((s, i) => parts.push(checkRow(s.label || s.language || i18n("subtitleN", i + 1), s.selected, (input) => { s.selected = input.checked; })));
    }
    return {
      member: tracks.member,
      audio: () => (audio.size < tracks.audio.length ? [...audio] : null),
      subtitles: () => subs,
    };
  }

  function checkRow(text, checked, onChange) {
    const label = node("label", "check");
    const input = node("input");
    input.type = "checkbox";
    input.checked = checked;
    input.addEventListener("change", () => onChange(input));
    label.append(input, document.createTextNode(text));
    return label;
  }

  function chip(text, on, onClick) {
    const b = node("button", on ? "chip on" : "chip", text);
    b.addEventListener("click", (e) => {
      e.preventDefault();
      onClick();
    });
    return b;
  }

  function action(text, onClick, extra) {
    const b = node("button", "action", text);
    if (extra) b.append(extra);
    b.addEventListener("click", (e) => {
      e.preventDefault();
      onClick();
    });
    return b;
  }

  function rowButton(box, row, picks) {
    const b = node("button", "row");
    b.append(node("span", "q", row.quality), node("span", "d", row.detail || ""));
    if (row.best) b.append(node("span", "tag best-tag", i18n("ovBestBadge")));
    else if (row.container && row.kind !== "image") b.append(node("span", "tag", row.container));
    b.append(node("span", "s", sizeText(row)));
    if (row.convert) b.title = i18n("ovConverted");
    b.addEventListener("click", (e) => {
      e.preventDefault();
      sendRow(box, row, picks());
    });
    return b;
  }

  /** The menu: header, type and file-type chips, the best quality, grouped rows, track choices and actions. */
  function renderMenu(box) {
    const o = box.options;
    const view = box.view || (box.view = { type: "all", format: null });
    const parts = [];
    const head = node("div", "head");
    if (o.poster) {
      const img = node("img", "thumb");
      img.src = o.poster;
      img.alt = "";
      head.append(img);
    }
    const text = node("div", "text");
    text.append(node("div", "title", o.title || document.title));
    text.append(node("div", "sub", [o.host, o.duration > 0 ? clock(o.duration) : null].filter(Boolean).join(" · ")));
    head.append(text);
    parts.push(head);

    const usable = o.rows.filter((r) => !r.unresolved);
    const hasVideo = usable.some((r) => r.kind === "video");
    const hasAudio = usable.some((r) => r.kind === "audio");
    if (hasVideo && hasAudio) {
      const types = node("div", "chips");
      for (const [type, key] of [["all", "ovAll"], ["video", "ovVideo"], ["audio", "ovAudioOnly"]]) {
        types.append(chip(i18n(key), view.type === type, () => {
          view.type = type;
          view.format = null;
          renderMenu(box);
        }));
      }
      parts.push(types);
    }
    const shown = usable.filter((r) => view.type === "all" || r.kind === view.type || (view.type === "video" && r.kind === "image"));
    const formats = [...new Set(shown.map((r) => r.container).filter(Boolean))];
    if (formats.length > 1) {
      const row = node("div", "chips");
      row.append(node("span", "label", i18n("ovFileType")));
      for (const f of formats) {
        row.append(chip(f, view.format === f, () => {
          view.format = view.format === f ? null : f;
          renderMenu(box);
        }));
      }
      parts.push(row);
    }
    const list = shown.filter((r) => !view.format || r.container === view.format);

    let picks = null;
    const getPicks = () => picks;
    const best = list.find((r) => r.best) || (view.type === "audio" ? list.find((r) => r.kind === "audio") : null);
    if (best) {
      const b = node("button", "best");
      b.append(icon("download"), node("span", "what", i18n("ovBest")));
      b.append(node("span", "info", [best.kind === "video" ? best.quality : null, best.container, sizeText(best)].filter(Boolean).join(" ")));
      b.addEventListener("click", (e) => {
        e.preventDefault();
        sendRow(box, best, getPicks());
      });
      parts.push(b);
    }
    for (const [kind, key] of [["video", "ovGroupVideo"], ["audio", "ovGroupAudio"], ["image", "ovGroupImage"]]) {
      const rows = list.filter((r) => r.kind === kind);
      if (!rows.length) continue;
      parts.push(node("div", "section", i18n(key)));
      for (const row of rows) parts.push(rowButton(box, row, getPicks));
    }
    if (!list.length) parts.push(node("div", "empty", i18n("ovNothing")));
    if (o.tracks && view.type !== "audio") picks = trackPicks(o.tracks, parts);

    parts.push(node("div", "sep"));
    if (o.canPage) parts.push(action(i18n("ovAllQualities"), () => openPage(box, "all")));
    if (o.canClip) parts.push(action(i18n("ovClip"), () => openPage(box, "clip")));
    parts.push(action(i18n("ovHideHere"), () => hideBox(box), node("span", "k", "Esc")));
    parts.push(action(i18n("ovHideFullscreen"), () => {
      overlay.hideFullscreen = !overlay.hideFullscreen;
      saveSettingsPatch({ overlayHideFullscreen: overlay.hideFullscreen });
      renderMenu(box);
    }, overlay.hideFullscreen ? node("span", "tick", "✓") : null));
    parts.push(action(i18n("ovBlockSite", SITE), () => {
      overlay.blocked = [...new Set([...overlay.blocked, SITE])];
      saveSettingsPatch({ overlayBlocked: overlay.blocked });
      closeMenu();
      scheduleOverlay();
    }));
    parts.push(action(i18n("ovButtonSettings"), () => {
      closeMenu();
      browser.runtime.sendMessage({ type: "open-options" }).catch(() => {});
    }));
    box.menu.replaceChildren(...parts);
  }

  /** Opens the menu below the button, or above it when there's more room there, never past the window's edge. */
  function placeMenu(box) {
    const bar = box.el.firstChild.getBoundingClientRect();
    const below = innerHeight - bar.bottom - 14;
    const above = bar.top - 14;
    const up = below < 320 && above > below;
    box.el.classList.toggle("up", up);
    box.menu.style.maxHeight = `${Math.max(160, Math.min(560, up ? above : below)) / overlay.scale}px`;
  }

  async function openMenu(box) {
    closeMenu();
    overlay.open = box;
    box.el.classList.add("open");
    box.menu.replaceChildren(node("div", "empty", i18n("ovLoading")));
    box.menu.hidden = false;
    placeMenu(box);
    await loadOptions(box, true);
    if (overlay.open !== box) return;
    renderMenu(box);
    const first = box.menu.querySelector(".best, .row");
    if (first) first.focus({ preventScroll: true });
  }

  function closeMenu() {
    if (overlay.open) {
      overlay.open.menu.hidden = true;
      overlay.open.el.classList.remove("open", "up");
    }
    overlay.open = null;
  }

  function focusables(box) {
    return [...box.menu.querySelectorAll(".best, .row, .action, .chip")];
  }

  function onMenuKey(e) {
    const box = overlay.open;
    if (!box) return;
    const items = focusables(box);
    const at = items.indexOf(overlay.root.activeElement);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      e.stopPropagation();
      const next = items[(at + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length];
      if (next) next.focus();
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      hideBox(box);
    }
  }

  function startDrag(box, e) {
    e.preventDefault();
    const start = { x: e.clientX, y: e.clientY };
    const base = Object.assign({ x: 0, y: 0 }, box.offset);
    const move = (ev) => {
      box.offset = { x: base.x + ev.clientX - start.x, y: base.y + ev.clientY - start.y };
      scheduleOverlay();
    };
    const up = () => {
      removeEventListener("pointermove", move, true);
      removeEventListener("pointerup", up, true);
    };
    addEventListener("pointermove", move, true);
    addEventListener("pointerup", up, true);
  }

  /** While the menu is open, the wheel over it scrolls only the menu, never the page behind. */
  function keepWheel(box, e) {
    const { menu } = box;
    if (menu.hidden || e.ctrlKey) return;
    e.stopPropagation();
    const room = e.deltaY < 0 ? menu.scrollTop > 0 : e.deltaY > 0 && menu.scrollTop + menu.clientHeight < menu.scrollHeight - 1;
    if (!room || !menu.contains(e.target)) e.preventDefault();
  }

  function overlayBox() {
    const box = { el: node("div", "box"), members: [], options: null, view: null };
    box.el.dir = texts && texts.rtl ? "rtl" : "ltr";
    const bar = node("div", "bar");
    const handle = node("div", "handle");
    handle.title = i18n("ovDrag");
    handle.append(icon("handle"));
    box.main = node("button", "main");
    box.text = node("span");
    box.badge = node("span", "badge loading");
    box.main.append(icon("download"), box.text, box.badge);
    const chev = node("button", "chev");
    chev.title = i18n("ovMore");
    chev.append(icon("chevron"));
    const close = node("button", "close");
    close.title = i18n("ovClose");
    close.append(icon("close"));
    bar.append(handle, box.main, chev, close);
    box.menu = node("div", "menu");
    box.menu.hidden = true;
    box.el.append(bar, box.menu);
    // So the player doesn't take the click as play/pause.
    for (const type of ["pointerdown", "pointerup", "mousedown", "mouseup", "click", "dblclick", "keydown"]) {
      box.el.addEventListener(type, (e) => e.stopPropagation());
    }
    box.menu.addEventListener("keydown", onMenuKey);
    box.el.addEventListener("wheel", (e) => keepWheel(box, e), { passive: false });
    handle.addEventListener("pointerdown", (e) => startDrag(box, e));
    box.main.addEventListener("click", async (e) => {
      e.preventDefault();
      const options = await loadOptions(box);
      const best = bestRow(options);
      const many = options.rows.filter((r) => !r.unresolved).length > 1 || options.tracks;
      if (best && !best.unresolved) sendRow(box, best, null);
      else if (many) openMenu(box);
      else sendRow(box, options.rows[0], null);
    });
    chev.addEventListener("click", (e) => {
      e.preventDefault();
      if (overlay.open === box) closeMenu();
      else openMenu(box);
    });
    close.addEventListener("click", (e) => {
      e.preventDefault();
      hideBox(box);
    });
    return box;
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
    const parent = document.fullscreenElement || document.documentElement;
    if (overlay.host.parentNode !== parent) parent.append(overlay.host);
    const suppressed = siteBlocked() || (overlay.hideFullscreen && document.fullscreenElement);
    const shown = new Set();
    for (const group of suppressed ? [] : overlayGroups()) {
      const { el, rect, part } = group[0];
      if (group.some((g) => overlay.hidden.has(g.el))) continue;
      shown.add(el);
      let box = overlay.boxes.get(el);
      if (!box) {
        box = overlayBox();
        sizeBox(box);
        overlay.boxes.set(el, box);
        overlay.root.append(box.el);
      }
      const members = group.map((g) => g.el);
      if (members.map(mediaUrl).join("\n") !== box.optionsKey) {
        box.members = members;
        box.options = null;
        loadOptions(box);
      }
      box.members = members;
      labelBox(box);
      const offset = Object.assign({ x: 0, y: 0 }, box.offset);
      // Outside, the button sits just above the item's top edge; if there's no room above it goes inside what is seen.
      const height = 34 * overlay.scale;
      const outside = overlay.outer && part.top <= rect.top + 1 && rect.top - height - 6 >= part.ceiling;
      const top = (outside ? rect.top - height - 6 : Math.max(part.top, 0) + 8) + offset.y;
      const left = Math.min(part.right, innerWidth) - (outside ? 0 : 8) + offset.x;
      box.el.style.top = `${Math.max(0, Math.min(top, innerHeight - height))}px`;
      box.el.style.left = `${Math.max(120, Math.min(left, innerWidth))}px`;
    }
    if (overlay.open && shown.has([...overlay.boxes].find(([, b]) => b === overlay.open)?.[0])) placeMenu(overlay.open);
    for (const [el, box] of overlay.boxes) {
      if (!shown.has(el)) {
        if (overlay.open === box) closeMenu();
        box.el.remove();
        overlay.boxes.delete(el);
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
      // Players can change size and position; besides scrolling, buttons are repositioned now and then.
      overlay.timer = setInterval(scheduleOverlay, 500);
      scheduleOverlay();
      return;
    }
    closeMenu();
    for (const box of overlay.boxes.values()) box.el.remove();
    overlay.boxes.clear();
    if (overlay.host) overlay.host.remove();
  }

  // Clicks inside the button don't reach here; a click outside closes the open menu.
  document.addEventListener("click", closeMenu);
  document.addEventListener("fullscreenchange", scheduleOverlay);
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
