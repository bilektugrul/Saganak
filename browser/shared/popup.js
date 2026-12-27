"use strict";

const KIND_LABELS = {
  all: "kindAll", video: "kindVideo", audio: "kindAudio", image: "kindImage", stream: "kindStream",
  document: "kindDocument", archive: "kindArchive", program: "kindProgram", other: "kindOther",
};
const SIZE_STEPS = [0, 102400, 1048576, 10485760, 104857600];
const DIM_STEPS = [0, 200, 500, 1000];
const PAGE_SIZE = 200;

const state = {
  tabId: null,
  page: "",
  title: "",
  items: [],
  kind: "all",
  minSize: 0,
  minDim: 0,
  shown: PAGE_SIZE,
  // Entry key → chosen member's address, for files that come in several qualities.
  pick: new Map(),
  selected: new Set(),
  variant: new Map(),
  // Stream address → names of chosen audio tracks / addresses of subtitles to embed.
  audio: new Map(),
  subs: new Map(),
  rows: new Map(),
  deepRunning: false,
};

const $ = (id) => document.getElementById(id);

function host(url) {
  try { return new URL(url).hostname; } catch (e) { return ""; }
}

function filteredItems(ignoreKind = false) {
  const q = $("search").value.trim().toLowerCase();
  return state.items.filter((i) => {
    if (i.resolved) return false;
    if (!ignoreKind && state.kind !== "all" && i.kind !== state.kind) return false;
    if (state.minSize && i.size != null && i.size >= 0 && i.size < state.minSize) return false;
    if (state.minDim && i.kind === "image" && i.width && i.height && Math.max(i.width, i.height) < state.minDim) return false;
    if (q && !`${i.name} ${i.url} ${i.title || ""}`.toLowerCase().includes(q)) return false;
    return true;
  });
}

function entries() {
  return groupItems(filteredItems());
}

function chosen(entry) {
  if (entry.members.length === 1) return entry.members[0];
  const url = state.pick.get(entry.key);
  return entry.members.find((m) => m.url === url) || entry.members[0];
}

function downloadable(item) {
  return !(item.kind === "stream" && item.drm);
}

function duration(sec) {
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  const s = String(sec % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

/** The visible second line; everything else about the item goes into its tooltip. */
function describe(i) {
  const parts = [];
  if (i.kind === "stream") {
    parts.push(i.streamType || i18n("kindStream"));
    if (i.duration) parts.push(duration(i.duration));
  } else {
    if (i.width && i.height) parts.push(`${i.width}×${i.height}`);
    if (i.duration) parts.push(duration(i.duration));
  }
  parts.push(host(i.url));
  return parts.join(" · ");
}

function details(i) {
  const parts = [i.url];
  if (i.kind === "stream") {
    if (i.playing) parts.push(i.playingLabel ? i18n("playingAs", i.playingLabel) : i18n("playingOnPage"));
    if (i.segments) parts.push(i18n("segmentsN", i.segments));
    if (i.drm) parts.push(i18n("drmProtected"));
    else if (i.encrypted) parts.push(i18n("aesEncrypted"));
  }
  if (i.via === "mse") parts.push(i18n("viaPlayer"));
  if (i.via === "deep") parts.push(i18n("viaDeep"));
  if (i.url.startsWith("blob:")) parts.push(i18n("blobNote"));
  if (i.source === "network") parts.push(i18n("viaNetwork"));
  return parts.join("\n");
}

function badge(cls, text, iconName) {
  const b = document.createElement("span");
  b.className = `badge ${cls}`;
  if (iconName) b.append(icon(iconName, 12));
  b.append(text);
  return b;
}

function sizeText(i) {
  if (!(i.size > 0)) return "";
  return (i.kind === "stream" ? "~" : "") + formatBytes(i.size);
}

function renderKinds() {
  const counts = { all: 0 };
  for (const i of filteredItems(true)) {
    counts.all++;
    counts[i.kind] = (counts[i.kind] || 0) + 1;
  }
  const nav = $("kinds");
  const buttons = [];
  for (const kind of ["all", ...Kinds]) {
    if (kind !== "all" && !counts[kind]) continue;
    const b = document.createElement("button");
    b.type = "button";
    b.setAttribute("aria-pressed", String(state.kind === kind));
    b.append(i18n(KIND_LABELS[kind]) + " ", Object.assign(document.createElement("span"), { className: "n", textContent: counts[kind] || 0 }));
    b.onclick = () => { state.kind = kind; state.shown = PAGE_SIZE; render(); };
    buttons.push(b);
  }
  nav.replaceChildren(...buttons);
  if (state.kind !== "all" && !counts[state.kind]) { state.kind = "all"; renderKinds(); }
}

function variantPicker(item) {
  const select = document.createElement("select");
  select.className = "variant";
  select.setAttribute("aria-label", i18n("qualityLabel"));
  for (const v of item.variants) {
    const o = document.createElement("option");
    o.value = v.url;
    o.textContent = v.label;
    select.append(o);
  }
  select.value = state.variant.get(item.url) || item.variants[0].url;
  select.onclick = (e) => e.stopPropagation();
  select.onchange = () => state.variant.set(item.url, select.value);
  return select;
}

function memberPicker(entry) {
  const select = document.createElement("select");
  select.className = "variant";
  select.setAttribute("aria-label", i18n("qualityLabel"));
  for (const m of entry.members) {
    const o = document.createElement("option");
    o.value = m.url;
    const size = sizeText(m);
    o.textContent = [variantLabel(m), size].filter(Boolean).join(" · ");
    select.append(o);
  }
  select.value = chosen(entry).url;
  select.onclick = (e) => e.stopPropagation();
  select.onchange = () => { state.pick.set(entry.key, select.value); updateRow(entry, true); renderSelection(); };
  return select;
}

function chip(text, on, onClick) {
  const el = document.createElement("button");
  el.type = "button";
  el.className = "chip";
  el.setAttribute("aria-pressed", String(on));
  el.textContent = text;
  el.onclick = (e) => {
    e.stopPropagation();
    if (onClick()) el.setAttribute("aria-pressed", String(el.getAttribute("aria-pressed") !== "true"));
  };
  return el;
}

/** Audio tracks (all selected, at least one stays) and subtitles to embed in the video (the player's default selected). */
function trackPickers(item) {
  const rows = [];
  const { audio, subtitles } = item.tracks;
  if (audio.length > 1) {
    if (!state.audio.has(item.url)) state.audio.set(item.url, new Set(audio));
    const picked = state.audio.get(item.url);
    const row = document.createElement("div");
    row.className = "tracks";
    row.append(Object.assign(document.createElement("span"), { textContent: i18n("audioLabel") }));
    for (const name of audio) {
      row.append(chip(name, picked.has(name), () => {
        if (!picked.has(name)) return picked.add(name), true;
        if (picked.size === 1) return false;
        return picked.delete(name), true;
      }));
    }
    rows.push(row);
  }
  if (subtitles.length) {
    if (!state.subs.has(item.url)) state.subs.set(item.url, new Set(subtitles.filter((s) => s.default).map((s) => s.url)));
    const picked = state.subs.get(item.url);
    const row = document.createElement("div");
    row.className = "tracks";
    row.title = i18n("subtitlesTitle");
    row.append(Object.assign(document.createElement("span"), { textContent: i18n("subtitlesLabel") }));
    subtitles.forEach((s, i) => {
      row.append(chip(s.label || s.language || `${i + 1}`, picked.has(s.url), () => {
        if (picked.has(s.url)) picked.delete(s.url);
        else picked.add(s.url);
        return true;
      }));
    });
    rows.push(row);
  }
  return rows;
}

/** The address to send: the chosen quality for a stream (the best if none), the item itself otherwise; with the stream's chosen tracks. */
function target(item) {
  const t = variantTarget(item, state.variant.get(item.url));
  if (t.kind !== "stream" || !item.tracks) return t;
  const audio = state.audio.get(item.url);
  const subs = state.subs.get(item.url) || new Set(item.tracks.subtitles.filter((s) => s.default).map((s) => s.url));
  return Object.assign(t, {
    audioChoice: audio && audio.size < item.tracks.audio.length ? [...audio] : null,
    subtitleChoice: item.tracks.subtitles.map((s) => Object.assign({}, s, { selected: subs.has(s.url) })),
  });
}

/** What makes a row look different; a row is rebuilt only when this changes. */
function signature(entry) {
  const i = chosen(entry);
  return JSON.stringify([i.url, i.size, i.kind, i.name, i.thumb, i.playing, i.drm, i.encrypted, i.width, i.height,
    i.duration, i.variants && i.variants.length, i.tracks && [i.tracks.audio.length, i.tracks.subtitles.length], entry.members.length]);
}

function buildRow(entry) {
  const i = chosen(entry);
  const li = document.createElement("li");
  const ok = downloadable(i);
  if (!ok) li.classList.add("disabled");
  const box = document.createElement("input");
  box.type = "checkbox";
  box.disabled = !ok;
  box.setAttribute("aria-label", i.name || i.url);
  box.onclick = (e) => e.stopPropagation();
  box.onchange = () => toggle(entry.key, box.checked);

  const thumb = document.createElement("div");
  thumb.className = "thumb";
  const preview = i.kind === "image" ? i.url : i.thumb;
  if (preview && !preview.startsWith("blob:")) {
    const img = document.createElement("img");
    img.loading = "lazy";
    img.decoding = "async";
    img.alt = "";
    img.src = preview;
    img.onerror = () => { img.remove(); thumb.textContent = extensionOf(i.url) || i.kind.slice(0, 3); };
    thumb.append(img);
  } else {
    thumb.textContent = extensionOf(i.url) || i.kind.slice(0, 3);
  }

  const meta = document.createElement("div");
  meta.className = "meta";
  const name = document.createElement("div");
  name.className = "name";
  name.textContent = i.name || i.url;
  const sub = document.createElement("div");
  sub.className = "sub";
  if (i.kind === "stream" && i.drm) sub.append(badge("drm", i18n("badgeDrm"), "lock"));
  else if (i.kind === "stream" && i.encrypted) sub.append(badge("enc", i18n("badgeEncrypted")));
  if (i.playing) sub.append(badge("playing", i18n("badgePlaying"), "play"));
  sub.append(Object.assign(document.createElement("span"), { textContent: describe(i) }));
  meta.append(name, sub);
  meta.title = details(i);
  if (entry.members.length > 1) meta.append(memberPicker(entry));
  if (i.kind === "stream" && i.variants && i.variants.length > 1) meta.append(variantPicker(i));
  if (i.kind === "stream" && i.tracks) meta.append(...trackPickers(i));

  const end = document.createElement("div");
  end.className = "end";
  end.append(Object.assign(document.createElement("span"), { className: "size", textContent: sizeText(i) }));
  const actions = document.createElement("div");
  actions.className = "row-actions";
  const copyOne = document.createElement("button");
  copyOne.type = "button";
  copyOne.className = "copy-one";
  copyOne.title = i18n("rowCopy");
  copyOne.setAttribute("aria-label", i18n("rowCopy"));
  copyOne.append(icon("copy", 18));
  copyOne.onclick = async (e) => {
    e.stopPropagation();
    const t = target(chosen(entry));
    await navigator.clipboard.writeText(t.variantUrl || t.url);
    say(i18n("copied", 1));
  };
  actions.append(copyOne);
  if (ok) {
    const get = document.createElement("button");
    get.type = "button";
    get.title = i18n("rowDownload");
    get.setAttribute("aria-label", i18n("rowDownload"));
    get.append(icon("download", 18));
    get.onclick = async (e) => {
      e.stopPropagation();
      get.disabled = true;
      const res = await sendDownload([chosen(entry)]);
      get.disabled = false;
      if (res.via === "saganak" || res.via === "firefox") {
        get.classList.add("done");
        get.replaceChildren(icon("check", 18));
      }
    };
    actions.append(get);
  }
  end.append(actions);

  li.append(box, thumb, meta, end);
  li.onclick = () => { if (ok) toggle(entry.key, !state.selected.has(entry.key)); };
  return li;
}

function updateRow(entry, force) {
  const sig = signature(entry);
  let row = state.rows.get(entry.key);
  if (!row || force || row.sig !== sig) {
    const li = buildRow(entry);
    if (row && row.li.isConnected) row.li.replaceWith(li);
    row = { li, sig };
    state.rows.set(entry.key, row);
  }
  const on = state.selected.has(entry.key);
  row.li.classList.toggle("checked", on);
  row.li.querySelector("input[type=checkbox]").checked = on;
  return row.li;
}

function toggle(key, on) {
  if (on) state.selected.add(key);
  else state.selected.delete(key);
  const row = state.rows.get(key);
  if (row) {
    row.li.classList.toggle("checked", on);
    row.li.querySelector("input[type=checkbox]").checked = on;
  }
  renderSelection();
}

function renderList() {
  const list = $("list");
  const all = entries();
  const visible = all.slice(0, state.shown);
  const keys = new Set(visible.map((e) => e.key));
  for (const key of state.rows.keys()) if (!keys.has(key)) state.rows.delete(key);
  const nodes = visible.map((e) => updateRow(e));
  if (all.length > visible.length) {
    const more = document.createElement("li");
    more.className = "more-row";
    const b = document.createElement("button");
    b.type = "button";
    b.className = "text-btn";
    b.textContent = i18n("showMore", all.length - visible.length);
    b.onclick = () => { state.shown += PAGE_SIZE; renderList(); };
    more.append(b);
    nodes.push(more);
  }
  const same = nodes.length === list.children.length && nodes.every((n, idx) => list.children[idx] === n);
  if (!same) list.replaceChildren(...nodes);
  $("empty").hidden = all.length > 0;
  $("list").hidden = all.length === 0;
  renderSelection();
}

function selectedEntries() {
  return entries().filter((e) => state.selected.has(e.key)).map(chosen);
}

function renderSelection() {
  const visible = entries().filter((e) => downloadable(chosen(e)));
  const picked = visible.filter((e) => state.selected.has(e.key));
  const total = picked.reduce((s, e) => s + (chosen(e).size > 0 ? chosen(e).size : 0), 0);
  $("all").checked = visible.length > 0 && picked.length === visible.length;
  $("all").indeterminate = picked.length > 0 && picked.length < visible.length;
  $("all").disabled = visible.length === 0;
  $("summary").textContent = picked.length ? i18n("countSelected", picked.length, visible.length)
    : visible.length ? `${i18n("countItems", visible.length)} · ${i18n("selectHint")}` : i18n("countItems", 0);
  $("selinfo").textContent = picked.length && total ? formatBytes(total) : "";
  $("download").disabled = picked.length === 0;
  $("downloadText").textContent = picked.length ? i18n("downloadN", picked.length) : i18n("downloadSelected");
  $("copy").disabled = entries().length === 0;
  $("copyText").textContent = picked.length ? i18n("copyN", picked.length) : i18n("copyAll");
  $("phone").disabled = picked.length === 0;
}

function renderFilters() {
  const make = (box, steps, value, label, set) => {
    box.replaceChildren(...steps.map((v) => chip(v ? label(v) : i18n(v === 0 && steps === DIM_STEPS ? "allSizes" : "anySize"), v === value, () => {
      set(v);
      return false;
    })));
  };
  make($("sizeChips"), SIZE_STEPS, state.minSize, formatBytes, (v) => { state.minSize = v; saveFilters(); render(); renderFilters(); });
  make($("dimChips"), DIM_STEPS, state.minDim, (v) => `${v} px`, (v) => { state.minDim = v; saveFilters(); render(); renderFilters(); });
  const n = (state.minSize ? 1 : 0) + (state.minDim ? 1 : 0);
  $("filterCount").hidden = n === 0;
  $("filterCount").textContent = String(n);
}

async function saveFilters() {
  const settings = await loadSettings();
  await saveSettings(Object.assign(settings, { popupMinSize: state.minSize, popupMinDim: state.minDim }));
}

function render() {
  renderKinds();
  renderList();
}

function say(text) {
  $("status").textContent = text || "";
}

async function load() {
  const res = await browser.runtime.sendMessage({ type: "list", tabId: state.tabId });
  state.page = res.page;
  state.title = res.title;
  state.items = res.items.sort((a, b) => Kinds.indexOf(a.kind) - Kinds.indexOf(b.kind) || (b.size || 0) - (a.size || 0));
  $("page").textContent = state.title || host(state.page);
  $("page").title = state.page || "";
  render();
}

function showDeep(s) {
  state.deepRunning = !!(s && s.running);
  $("mDeep").querySelector("span").textContent = i18n(state.deepRunning ? "menuDeepStop" : "menuDeep");
  const box = $("deepStatus");
  if (!s) { box.hidden = true; return; }
  box.hidden = false;
  const found = s.found ? i18n("deepFound", s.found) : "";
  $("deepText").textContent = s.running ? i18n("deepRunning", s.done, s.total, found)
    : i18n(s.cancelled ? "deepCancelled" : "deepDone", s.done, found);
  $("deepBar").style.width = s.total ? `${Math.min(100, Math.round((s.done / s.total) * 100))}%` : "0";
  $("deepStop").hidden = !s.running;
}

const featured = { info: null, options: null, rows: [], audio: null, subs: null };

function optionLabel(r) {
  return [r.quality, r.container, r.detail, r.size ? (r.estimated ? "~" : "") + formatBytes(r.size) : null].filter(Boolean).join(" · ");
}

async function loadFeatured() {
  const info = await browser.tabs.sendMessage(state.tabId, { type: "featured-members" }).catch(() => null);
  if (!info || !info.members || !info.members.length) { $("featured").hidden = true; return; }
  const options = await browser.runtime.sendMessage({ type: "overlay-options", tabId: state.tabId, members: info.members, page: info.page, title: info.title }).catch(() => null);
  const rows = options && Array.isArray(options.rows) ? options.rows.filter((r) => !r.unresolved && r.kind !== "image") : [];
  if (!rows.length) { $("featured").hidden = true; return; }
  featured.info = info;
  featured.options = options;
  featured.rows = rows;
  $("fLabel").textContent = i18n(info.playing ? "featuredPlaying" : "featuredOnPage");
  $("featuredTitle").textContent = options.title || info.title || "";
  $("featuredTitle").title = options.title || info.title || "";
  $("fMeta").textContent = [options.duration ? duration(Math.round(options.duration)) : null, options.host].filter(Boolean).join(" · ");
  const thumb = $("fThumb");
  thumb.replaceChildren();
  if (options.poster) {
    const img = document.createElement("img");
    img.alt = "";
    img.src = options.poster;
    img.onerror = () => { img.remove(); thumb.append(icon("play", 28)); };
    thumb.append(img);
  } else {
    thumb.append(icon("play", 28));
  }
  const select = $("fQuality");
  select.replaceChildren();
  for (const kind of ["video", "audio"]) {
    const group = document.createElement("optgroup");
    group.label = i18n(kind === "video" ? "ovGroupVideo" : "ovGroupAudio");
    rows.forEach((r, i) => {
      if (r.kind !== kind) return;
      const o = document.createElement("option");
      o.value = String(i);
      o.textContent = optionLabel(r);
      if (r.best) o.selected = true;
      group.append(o);
    });
    if (group.children.length) select.append(group);
  }
  featured.audio = null;
  featured.subs = null;
  const tracks = options.tracks;
  const box = $("fTracks");
  box.replaceChildren();
  if (tracks) {
    featured.audio = new Set(tracks.audio);
    featured.subs = tracks.subtitles.map((s) => Object.assign({}, s, { selected: !!s.default }));
    if (tracks.audio.length > 1) {
      const row = document.createElement("div");
      row.className = "tracks";
      row.append(Object.assign(document.createElement("span"), { textContent: i18n("audioLabel") }));
      for (const name of tracks.audio) {
        row.append(chip(name, true, () => {
          if (!featured.audio.has(name)) return featured.audio.add(name), true;
          if (featured.audio.size === 1) return false;
          return featured.audio.delete(name), true;
        }));
      }
      box.append(row);
    }
    if (featured.subs.length) {
      const row = document.createElement("div");
      row.className = "tracks";
      row.title = i18n("subtitlesTitle");
      row.append(Object.assign(document.createElement("span"), { textContent: i18n("subtitlesLabel") }));
      featured.subs.forEach((s, i) => row.append(chip(s.label || s.language || `${i + 1}`, s.selected, () => { s.selected = !s.selected; return true; })));
      box.append(row);
    }
  }
  $("featured").hidden = false;
}

async function downloadFeatured() {
  const row = featured.rows[Number($("fQuality").value)];
  if (!row) return;
  const info = featured.info;
  const member = info.members[row.member] || info.members[0];
  const tracks = featured.options.tracks;
  const own = tracks && tracks.member === row.member;
  $("fDownload").disabled = true;
  const res = await browser.runtime.sendMessage({
    type: "overlay-download", tabId: state.tabId, url: row.url, variant: row.variant || null, kind: member.kind, page: info.page,
    title: info.title, audio: own && featured.audio && featured.audio.size < tracks.audio.length ? [...featured.audio] : null,
    subtitles: own ? featured.subs : null, output: row.output || null, poster: member.poster || null, duration: member.duration || 0,
  }).catch((err) => ({ via: "none", error: String(err) }));
  $("fDownload").disabled = false;
  say(res.via === "saganak" ? i18n(res.pending ? "sentWaiting" : "sentToApp") : res.via === "firefox" ? i18n("fallbackFirefox")
    : res.error ? i18n("downloadFailedReason", res.error) : res.skipped ? i18n("streamUnsupported") : i18n("downloadFailed"));
  if (res.via === "firefox") { $("installText").textContent = i18n("noAppBanner"); $("install").hidden = false; }
}

async function sendDownload(items) {
  const res = await browser.runtime.sendMessage({ type: "download", items: items.map(target), folder: state.title, tabId: state.tabId });
  const head = res.via === "saganak" && res.pending ? (res.started > 1 ? i18n("sentWaitingN", res.started) : i18n("sentWaiting"))
    : res.via === "saganak" ? i18n("sentN", res.started)
    : res.via === "firefox" ? i18n("firefoxStarted", res.error, res.started)
    : res.error ? i18n("downloadFailedReason", res.error) : i18n("nothingToDownload");
  if (res.via === "firefox") {
    $("installText").textContent = i18n("noAppBanner");
    $("install").hidden = false;
  }
  say(res.skipped ? i18n("skippedStreams", head, res.skipped) : head);
  return res;
}

function openMenu(open) {
  $("menu").hidden = !open;
  $("more").setAttribute("aria-expanded", String(open));
  if (open) $("menu").querySelector("button:not([hidden])").focus();
}

function menuKeys(e) {
  const items = [...$("menu").querySelectorAll("button:not([hidden])")];
  const at = items.indexOf(document.activeElement);
  if (e.key === "Escape") { openMenu(false); $("more").focus(); e.preventDefault(); }
  else if (e.key === "ArrowDown") { items[(at + 1) % items.length].focus(); e.preventDefault(); }
  else if (e.key === "ArrowUp") { items[(at - 1 + items.length) % items.length].focus(); e.preventDefault(); }
  else if (e.key === "Home") { items[0].focus(); e.preventDefault(); }
  else if (e.key === "End") { items[items.length - 1].focus(); e.preventDefault(); }
  else if (e.key === "Tab") openMenu(false);
}

function setChecked(el, on) {
  el.setAttribute("aria-checked", String(on));
}

function showAppStatus(s) {
  if (!s) return;
  const el = $("appState");
  el.hidden = false;
  el.className = `app-state ${s.state}`;
  $("appStateText").textContent = i18n(s.state === "running" ? "appRunning" : s.state === "closed" ? "appClosed" : "appMissing");
  el.title = i18n(s.state === "running" ? "appRunningHint" : s.state === "closed" ? "appClosedHint" : "appMissingHint") + (s.version ? ` (${s.version})` : "");
  if (s.state === "missing" && $("install").hidden) {
    $("installText").textContent = i18n("appMissingBanner");
    $("install").hidden = false;
  }
  if (s.accent && /^#[0-9a-f]{6}$/i.test(s.accent) && !matchMedia("(prefers-color-scheme: dark)").matches) {
    document.documentElement.style.setProperty("--primary", s.accent);
  }
}

async function init() {
  await textsReady;
  localize(document);
  fillIcons(document);
  const fromTab = Number(new URLSearchParams(location.search).get("tab"));
  if (fromTab) {
    state.tabId = fromTab;
    document.body.classList.add("full");
    $("mExpand").hidden = true;
  } else {
    const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
    state.tabId = tab.id;
  }
  browser.runtime.sendMessage({ type: "app-status" }).then((s) => {
    showAppStatus(s);
    if (s && Date.now() - s.at > 5000) browser.runtime.sendMessage({ type: "app-status", fresh: true }).then(showAppStatus, () => {});
  }, () => {});
  browser.runtime.sendMessage({ type: "take-failure", tabId: state.tabId }).then((text) => {
    $("failure").textContent = text || "";
    $("failure").hidden = !text;
  }, () => {});
  const android = await onAndroid;
  const settings = await loadSettings();
  state.minSize = SIZE_STEPS.includes(settings.popupMinSize) ? settings.popupMinSize : 0;
  state.minDim = DIM_STEPS.includes(settings.popupMinDim) ? settings.popupMinDim : 0;
  renderFilters();

  $("more").onclick = (e) => { e.stopPropagation(); openMenu($("menu").hidden); };
  $("menu").addEventListener("keydown", menuKeys);
  document.addEventListener("click", (e) => { if (!$("menu").hidden && !$("menu").contains(e.target)) openMenu(false); });
  const menuAction = (id, fn) => { $(id).onclick = async () => { openMenu(false); await fn(); }; };

  menuAction("mLink", () => { $("linkForm").hidden = false; $("link").focus(); });
  $("closeLink").onclick = () => { $("linkForm").hidden = true; };
  const rescan = async () => {
    await browser.runtime.sendMessage({ type: "rescan", tabId: state.tabId });
    setTimeout(load, 600);
  };
  const deep = () => browser.tabs.sendMessage(state.tabId, state.deepRunning ? { type: "deep-cancel" }
    : { type: "deep-start", depth: settings.deepDepth, maxPages: settings.deepMaxPages }, { frameId: 0 }).catch(() => {});
  menuAction("mRescan", rescan);
  menuAction("mDeep", deep);
  $("deepStop").onclick = () => browser.tabs.sendMessage(state.tabId, { type: "deep-cancel" }, { frameId: 0 }).catch(() => {});
  $("emptyRescan").onclick = rescan;
  $("emptyDeep").onclick = deep;
  menuAction("mScroll", async () => {
    say(i18n("scrolling"));
    await browser.runtime.sendMessage({ type: "autoscroll", tabId: state.tabId });
    say("");
    load();
  });
  menuAction("mExpand", async () => {
    await browser.tabs.create({ url: browser.runtime.getURL(`popup.html?tab=${state.tabId}`) });
    window.close();
  });
  $("mOpenApp").hidden = android;
  menuAction("mOpenApp", async () => {
    const res = await browser.runtime.sendMessage({ type: "collect-links", tabId: state.tabId });
    say(res && res.ok ? i18n("openedInApp") : i18n("sendFailed", (res && res.error) || ""));
  });
  menuAction("mOptions", () => browser.runtime.openOptionsPage());

  setChecked($("mOverlay"), await browser.runtime.sendMessage({ type: "overlay-get", tabId: state.tabId }));
  $("mOverlay").onclick = async () => {
    const on = $("mOverlay").getAttribute("aria-checked") !== "true";
    setChecked($("mOverlay"), on);
    await browser.runtime.sendMessage({ type: "overlay-set", tabId: state.tabId, on });
  };
  const [tab] = await browser.tabs.query({}).then((all) => all.filter((t) => t.id === state.tabId));
  const site = host((tab && tab.url) || "").replace(/^www\./, "");
  $("mBlockText").textContent = i18n("menuOverlaySite", site || "—");
  $("mBlock").hidden = !site;
  const blocked = () => (settings.overlayBlocked || []).includes(site);
  setChecked($("mBlock"), blocked());
  $("mBlock").onclick = async () => {
    const list = new Set(settings.overlayBlocked || []);
    if (list.has(site)) list.delete(site);
    else list.add(site);
    settings.overlayBlocked = [...list];
    const fresh = await loadSettings();
    await saveSettings(Object.assign(fresh, { overlayBlocked: settings.overlayBlocked }));
    setChecked($("mBlock"), blocked());
  };

  browser.runtime.onMessage.addListener((msg, sender) => {
    if (msg.type === "deep-progress" && sender.tab && sender.tab.id === state.tabId) {
      showDeep(msg);
      if (!msg.running) load();
    }
  });
  browser.tabs.sendMessage(state.tabId, { type: "deep-state" }, { frameId: 0 }).then(showDeep, () => {});

  $("search").addEventListener("input", () => { state.shown = PAGE_SIZE; render(); });
  $("filterBtn").onclick = () => {
    const open = $("filters").hidden;
    $("filters").hidden = !open;
    $("filterBtn").setAttribute("aria-expanded", String(open));
  };
  $("all").onchange = () => {
    const visible = entries().filter((e) => downloadable(chosen(e)));
    const every = visible.every((e) => state.selected.has(e.key));
    for (const e of visible) {
      if (every) state.selected.delete(e.key);
      else state.selected.add(e.key);
    }
    renderList();
  };
  $("copy").onclick = async () => {
    const picked = selectedEntries();
    const items = picked.length ? picked : entries().map(chosen);
    const urls = items.map((i) => { const t = target(i); return t.variantUrl || t.url; });
    await navigator.clipboard.writeText(urls.join("\n"));
    say(i18n("copied", urls.length));
  };
  // On Android the app is already on this phone; "Download with Sağanak" sends to it.
  let targets = [];
  const showTargets = (devices) => {
    targets = android ? [] : sendTargets(devices, phoneTarget(settings));
    const [first] = targets;
    $("phone").hidden = !first;
    $("phoneText").textContent = !first || !first.id ? i18n("menuPhone") : targets.length > 1 ? i18n("menuDevice") : i18n("menuSendTo", first.name);
    $("phone").title = $("phoneText").textContent;
    $("phoneTo").hidden = targets.length < 2;
    $("phoneTo").replaceChildren(...targets.map((t) => new Option(t.name || "", t.id || "")));
  };
  showTargets((await browser.storage.local.get("devices")).devices);
  browser.storage.onChanged.addListener((changes, area) => {
    if (area === "local" && changes.texts) location.reload();
    if (area === "local" && changes.devices) showTargets(changes.devices.newValue);
  });
  $("phone").onclick = async () => {
    $("phone").disabled = true;
    const to = targets.length > 1 ? targets[$("phoneTo").selectedIndex] : targets[0];
    const res = await browser.runtime.sendMessage({ type: "send-phone", items: selectedEntries().map(target), folder: state.title, tabId: state.tabId, device: to.id });
    $("phone").disabled = false;
    if (to.id) say(res.ok ? i18n("deviceSent", res.sent, to.name) : i18n("deviceFailed", to.name, res.error));
    else say(res.ok ? i18n(res.pending ? "phoneWaiting" : "phoneSent", res.sent) : i18n("phoneFailed", res.error));
  };
  $("linkForm").onsubmit = async (e) => {
    e.preventDefault();
    const url = $("link").value.trim();
    $("sendLink").disabled = true;
    const res = await browser.runtime.sendMessage({ type: "send-link", url });
    $("sendLink").disabled = false;
    if (res.ok) {
      $("link").value = "";
      say(res.pending ? i18n("sentWaiting") : res.cookies ? i18n("sentWithCookies", res.cookies) : i18n("sentNoCookies"));
    } else {
      say(i18n("sendFailed", res.error));
    }
    $("install").hidden = res.ok || !res.unreachable;
  };
  $("download").onclick = async () => {
    $("download").disabled = true;
    await sendDownload(selectedEntries());
    renderSelection();
  };

  $("fDownload").onclick = downloadFeatured;
  await load();
  loadFeatured();
  // The list refreshes while open for what comes from the network and size queries; not while a menu or a list is open.
  setInterval(async () => {
    if (!$("menu").hidden || (document.activeElement && document.activeElement.tagName === "SELECT")) return;
    const res = await browser.runtime.sendMessage({ type: "list", tabId: state.tabId });
    const old = new Map(state.items.map((i) => [i.url, i]));
    const changed = res.items.length !== state.items.length || res.items.some((i) => {
      const o = old.get(i.url);
      return !o || o.size !== i.size || o.kind !== i.kind;
    });
    if (changed) load();
  }, 1500);
}

init();
