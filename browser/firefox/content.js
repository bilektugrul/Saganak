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
    }
    return undefined;
  });

  // A download from a link clicked with Alt or Shift stays in Firefox.
  document.addEventListener("click", (e) => {
    if ((e.altKey || e.shiftKey) && e.target instanceof Element && e.target.closest("a[href]")) {
      browser.runtime.sendMessage({ type: "bypass" }).catch(() => {});
    }
  }, true);

  // inject.js (page context) forwards MediaSource, manifest and segment events here.
  window.addEventListener("message", (e) => {
    if (e.source !== window || !e.data || e.data.__saganak_stream__ !== true) return;
    const { __saganak_stream__, ...event } = e.data;
    browser.runtime.sendMessage({ type: "stream-event", event, page: location.href }).catch(() => {});
  });

  // --- "Download with Sağanak" button over items ---
  // So page styles don't interfere, buttons are drawn in a closed Shadow DOM, pinned to where the items are on screen.
  // Overlapping items (e.g. a video and its cover image) share one button, which opens a menu asking what to download.

  const i18n = (key, ...subs) => browser.i18n.getMessage(key, subs.map(String)) || key;
  const OVERLAY_LABEL = i18n("menuDownload");
  const OVERLAY_STYLE = `
    .box {
      position: fixed;
      transform: translateX(-100%);
      pointer-events: auto;
      font: 600 12px/1.3 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
    }
    button {
      font: inherit;
      color: #fff;
      background: #3d6bff;
      border: 0;
      cursor: pointer;
      text-align: left;
    }
    .box { width: max-content; }
    .main {
      display: block;
      margin-left: auto;
      white-space: nowrap;
      border-radius: 999px;
      padding: 6px 12px;
      box-shadow: 0 2px 8px rgba(0, 0, 0, 0.35);
      opacity: 0.92;
    }
    .main:hover { opacity: 1; }
    .main[disabled] { cursor: default; border-radius: 12px; }
    .menu {
      margin-top: 4px;
      min-width: 190px;
      background: #1f2330;
      border-radius: 10px;
      padding: 4px;
      box-shadow: 0 4px 16px rgba(0, 0, 0, 0.45);
    }
    .menu[hidden] { display: none; }
    .menu button {
      display: block;
      width: 100%;
      background: transparent;
      border-radius: 6px;
      padding: 7px 10px;
      font-weight: 500;
      white-space: nowrap;
    }
    .menu button:hover { background: #3d6bff; }
    .menu .section {
      padding: 8px 10px 3px;
      color: #9aa3b8;
      font-size: 11px;
      font-weight: 600;
      white-space: nowrap;
    }
    .menu label {
      display: flex;
      align-items: center;
      gap: 7px;
      padding: 4px 10px;
      color: #fff;
      font-weight: 500;
      white-space: nowrap;
      cursor: pointer;
      border-radius: 6px;
    }
    .menu label:hover { background: rgba(255, 255, 255, 0.08); }
    .menu input { margin: 0; accent-color: #3d6bff; }
  `;

  const overlay = { on: false, outer: true, host: null, root: null, boxes: new Map(), timer: 0, frame: 0 };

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

  function mediaKind(el) {
    return el.tagName === "IMG" ? "image" : el.tagName === "AUDIO" ? "audio" : "video";
  }

  function overlayCandidate(el, rect) {
    if (rect.bottom <= 0 || rect.right <= 0 || rect.top >= innerHeight || rect.left >= innerWidth) return false;
    if (el.tagName === "IMG") return rect.width >= 150 && rect.height >= 150 && el.naturalWidth >= 200;
    if (el.tagName === "AUDIO") return rect.width >= 150 && rect.height >= 20;
    return rect.width >= 160 && rect.height >= 90;
  }

  function commonAncestor(a, b) {
    for (let n = a; n; n = n.parentElement) if (n.contains(b)) return n;
    return null;
  }

  /**
   * Whether the item is really visible on screen or behind a dialog or overlay. Players put transparent layers over the
   * video; if the top layer is inside the same small box as the item, the item counts as visible.
   */
  function onTop(el, rect) {
    const points = [[0.5, 0.5], [0.25, 0.25], [0.75, 0.25], [0.25, 0.75], [0.75, 0.75]];
    for (const [fx, fy] of points) {
      const x = rect.left + rect.width * fx;
      const y = rect.top + rect.height * fy;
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
    for (const el of document.querySelectorAll("video, audio, img")) {
      const rect = el.getBoundingClientRect();
      if (!overlayCandidate(el, rect) || !mediaUrl(el) || !onTop(el, rect)) continue;
      found.push({ el, rect });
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

  function memberInfo(el) {
    const kind = mediaKind(el);
    const info = { url: mediaUrl(el), kind };
    if (kind === "image") info.candidates = imageCandidates(el);
    else {
      info.width = el.videoWidth || 0;
      info.height = el.videoHeight || 0;
      info.duration = Number.isFinite(el.duration) ? el.duration : 0;
    }
    return info;
  }

  async function sendMember(box, el, choice, picks) {
    const main = box.main;
    const url = choice ? choice.url : mediaUrl(el);
    if (!url || main.disabled) return;
    box.menu.hidden = true;
    main.disabled = true;
    main.textContent = i18n("sending");
    const tracks = picks && choice && choice.member === picks.member ? picks : {};
    const res = await browser.runtime.sendMessage({
      type: "overlay-download", url, variant: choice && choice.variant, kind: mediaKind(el), page: location.href, title: document.title,
      audio: tracks.audio ? tracks.audio() : null, subtitles: tracks.subtitles ? tracks.subtitles() : null,
    })
      .catch((err) => ({ via: "none", error: String(err) }));
    main.textContent = res.via === "saganak" ? i18n("sentToApp")
      : res.via === "firefox" ? i18n("fallbackFirefox")
      : res.error ? i18n("downloadFailedReason", res.error)
      : res.skipped ? i18n("streamUnsupported") : i18n("downloadFailed");
    setTimeout(() => {
      main.disabled = false;
      labelBox(box);
    }, 3500);
  }

  function section(text) {
    const el = document.createElement("div");
    el.className = "section";
    el.textContent = text;
    return el;
  }

  function checkRow(text, checked, onChange) {
    const label = document.createElement("label");
    const input = document.createElement("input");
    input.type = "checkbox";
    input.checked = checked;
    input.addEventListener("change", () => onChange(input));
    label.append(input, document.createTextNode(text));
    return label;
  }

  /**
   * Checkboxes for audio tracks (all selected; at least one stays selected) and subtitles (the player's default
   * selected); returns functions that read the selection.
   */
  function trackPicks(tracks, parts) {
    const audio = new Set(tracks.audio);
    if (tracks.audio.length > 1) {
      parts.push(section(i18n("kindAudio")));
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
      parts.push(section(i18n("subtitlesEmbedded")));
      subs.forEach((s, i) => parts.push(checkRow(s.label || s.language || i18n("subtitleN", i + 1), s.selected, (input) => { s.selected = input.checked; })));
    }
    return {
      member: tracks.member,
      audio: () => (audio.size < tracks.audio.length ? [...audio] : null),
      subtitles: () => subs,
    };
  }

  function labelBox(box) {
    const many = box.members.length > 1 || box.members.some((el) => el.tagName === "IMG" && el.hasAttribute("srcset"));
    if (!box.main.disabled) box.main.textContent = many ? `${OVERLAY_LABEL} ▾` : OVERLAY_LABEL;
  }

  function overlayBox() {
    const box = { el: document.createElement("div"), main: document.createElement("button"), menu: document.createElement("div"), members: [] };
    box.el.className = "box";
    box.main.className = "main";
    box.menu.className = "menu";
    box.menu.hidden = true;
    box.el.append(box.main, box.menu);
    // So the player doesn't take the click as play/pause.
    for (const type of ["pointerdown", "pointerup", "mousedown", "mouseup", "click", "dblclick"]) {
      box.el.addEventListener(type, (e) => e.stopPropagation());
    }
    box.main.addEventListener("click", async (e) => {
      e.preventDefault();
      if (!box.menu.hidden) {
        box.menu.hidden = true;
        return;
      }
      const members = box.members.slice();
      const options = await browser.runtime.sendMessage({ type: "overlay-options", members: members.map(memberInfo), page: location.href })
        .catch(() => ({ choices: [], tracks: null }));
      const { choices, tracks } = options;
      if (choices.length <= 1 && !tracks) {
        sendMember(box, members[0], choices[0]);
        return;
      }
      const parts = [];
      const picks = tracks ? trackPicks(tracks, parts) : null;
      if (picks) parts.push(section(i18n(choices.length > 1 ? "qualityPick" : "download")));
      for (const choice of choices) {
        const entry = document.createElement("button");
        entry.textContent = choice.label;
        entry.addEventListener("click", (ev) => {
          ev.preventDefault();
          sendMember(box, members[choice.member], choice, picks);
        });
        parts.push(entry);
      }
      box.menu.replaceChildren(...parts);
      box.menu.hidden = false;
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
    if (!overlay.host.isConnected) document.documentElement.append(overlay.host);
    const shown = new Set();
    for (const group of overlayGroups()) {
      const { el, rect } = group[0];
      shown.add(el);
      let box = overlay.boxes.get(el);
      if (!box) {
        box = overlayBox();
        overlay.boxes.set(el, box);
        overlay.root.append(box.el);
      }
      box.members = group.map((g) => g.el);
      labelBox(box);
      // Outside, the button sits just above the item's top edge; if there's no room above it goes inside.
      const height = box.main.offsetHeight || 26;
      const outside = overlay.outer && rect.top - height - 4 >= 0;
      box.el.style.top = `${outside ? rect.top - height - 4 : Math.max(rect.top, 0) + 8}px`;
      box.el.style.left = `${Math.min(rect.right, innerWidth) - (outside ? 0 : 8)}px`;
    }
    for (const [el, box] of overlay.boxes) {
      if (!shown.has(el)) {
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
    for (const box of overlay.boxes.values()) box.el.remove();
    overlay.boxes.clear();
    if (overlay.host) overlay.host.remove();
  }

  // Clicks inside the button don't reach here; a click outside closes open menus.
  document.addEventListener("click", () => {
    for (const box of overlay.boxes.values()) box.menu.hidden = true;
  });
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
