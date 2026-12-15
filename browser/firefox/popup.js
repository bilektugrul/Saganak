"use strict";

const KIND_LABELS = {
  all: "Tümü", video: "Video", audio: "Ses", image: "Resim", stream: "Akış",
  document: "Belge", archive: "Arşiv", program: "Program", other: "Diğer",
};

const state = {
  tabId: null,
  page: "",
  title: "",
  items: [],
  kind: "all",
  selected: new Set(),
  variant: new Map(),
  // Akış adresi → seçilen ses izlerinin adları / gömülecek altyazıların adresleri.
  audio: new Map(),
  subs: new Map(),
};

const $ = (id) => document.getElementById(id);

function host(url) {
  try { return new URL(url).hostname; } catch (e) { return ""; }
}

function filtered(ignoreKind = false) {
  const q = $("search").value.trim().toLowerCase();
  const minSize = Number($("minSize").value);
  const minDim = Number($("minDim").value);
  return state.items.filter((i) => {
    if (i.resolved) return false;
    if (!ignoreKind && state.kind !== "all" && i.kind !== state.kind) return false;
    if (minSize && i.size != null && i.size >= 0 && i.size < minSize) return false;
    if (minDim && i.kind === "image" && i.width && i.height && Math.max(i.width, i.height) < minDim) return false;
    if (q && !`${i.name} ${i.url} ${i.title || ""}`.toLowerCase().includes(q)) return false;
    return true;
  });
}

function renderKinds() {
  const counts = { all: 0 };
  for (const i of filtered(true)) {
    counts.all++;
    counts[i.kind] = (counts[i.kind] || 0) + 1;
  }
  const nav = $("kinds");
  nav.replaceChildren();
  for (const kind of ["all", ...Kinds]) {
    if (kind !== "all" && !counts[kind]) continue;
    const b = document.createElement("button");
    b.textContent = `${KIND_LABELS[kind]} ${counts[kind] || 0}`;
    b.className = state.kind === kind ? "active" : "";
    b.onclick = () => { state.kind = kind; render(); };
    nav.append(b);
  }
}

function duration(sec) {
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  const s = String(sec % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

function describe(i) {
  const parts = [];
  if (i.kind === "stream") {
    parts.push(i.streamType || "Akış");
    if (i.playing) parts.push(i.playingLabel ? `oynatılan: ${i.playingLabel}` : "sayfada oynatılıyor");
    if (i.duration) parts.push(duration(i.duration));
    if (i.size > 0) parts.push("~" + formatBytes(i.size));
    if (i.segments) parts.push(`${i.segments} parça`);
    if (i.drm) parts.push("DRM korumalı");
    else if (i.encrypted) parts.push("AES şifreli");
    parts.push(host(i.url));
    return parts.join(" · ");
  }
  if (i.size > 0) parts.push(formatBytes(i.size));
  if (i.width && i.height) parts.push(`${i.width}×${i.height}`);
  if (i.duration) parts.push(duration(i.duration));
  if (i.via === "mse") parts.push("oynatıcıdan bulundu");
  if (i.via === "deep") parts.push("bağlantılı sayfadan");
  if (i.url.startsWith("blob:")) parts.push("akış (doğrudan indirilemez)");
  parts.push(host(i.url));
  if (i.source === "network") parts.push("ağdan");
  return parts.join(" · ");
}

function renderList() {
  const list = $("list");
  const items = filtered();
  list.replaceChildren();
  for (const i of items) {
    const li = document.createElement("li");
    li.className = state.selected.has(i.url) ? "checked" : "";
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = state.selected.has(i.url);
    const thumb = document.createElement("div");
    thumb.className = "thumb";
    const preview = i.kind === "image" ? i.url : i.thumb;
    if (preview && !preview.startsWith("blob:")) thumb.style.backgroundImage = `url("${preview.replace(/"/g, "%22")}")`;
    else thumb.textContent = extensionOf(i.url) || i.kind.slice(0, 3);
    const meta = document.createElement("div");
    meta.className = "meta";
    const name = document.createElement("div");
    name.className = "name";
    name.textContent = i.name || i.url;
    name.title = i.url;
    const sub = document.createElement("div");
    sub.className = "sub";
    sub.textContent = describe(i);
    meta.append(name, sub);
    if (i.kind === "stream" && i.variants && i.variants.length > 1) meta.append(variantPicker(i));
    if (i.kind === "stream" && i.tracks) meta.append(...trackPickers(i));
    li.append(box, thumb, meta);
    li.onclick = (e) => {
      if (state.selected.has(i.url)) state.selected.delete(i.url);
      else state.selected.add(i.url);
      if (e.target !== box) box.checked = state.selected.has(i.url);
      renderSelection();
      li.className = state.selected.has(i.url) ? "checked" : "";
    };
    list.append(li);
  }
  $("empty").hidden = items.length > 0;
  renderSelection();
}

function variantPicker(item) {
  const select = document.createElement("select");
  select.className = "variant";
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

function chip(text, on, onClick) {
  const el = document.createElement("button");
  el.type = "button";
  el.className = on ? "chip on" : "chip";
  el.textContent = text;
  el.onclick = (e) => {
    e.stopPropagation();
    if (onClick()) el.classList.toggle("on");
  };
  return el;
}

/** Ses izleri (hepsi seçili gelir, en az biri kalır) ve videoya gömülecek altyazılar (oynatıcının varsayılanı seçili gelir). */
function trackPickers(item) {
  const rows = [];
  const { audio, subtitles } = item.tracks;
  if (audio.length > 1) {
    if (!state.audio.has(item.url)) state.audio.set(item.url, new Set(audio));
    const picked = state.audio.get(item.url);
    const row = document.createElement("div");
    row.className = "tracks";
    row.append(Object.assign(document.createElement("span"), { textContent: "Ses:" }));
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
    row.title = "Seçilen altyazılar videonun içine gömülür";
    row.append(Object.assign(document.createElement("span"), { textContent: "Altyazı:" }));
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

/** Gönderilecek adres: akışta seçilen kalite (seçilmediyse en iyisi), diğerlerinde kendisi; akışta seçilen izlerle. */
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

function renderSelection() {
  const visible = filtered();
  const chosen = visible.filter((i) => state.selected.has(i.url));
  const total = chosen.reduce((s, i) => s + (i.size > 0 ? i.size : 0), 0);
  $("all").checked = visible.length > 0 && chosen.length === visible.length;
  $("all").indeterminate = chosen.length > 0 && chosen.length < visible.length;
  $("summary").textContent = chosen.length
    ? `${chosen.length} / ${visible.length} seçili${total ? " · " + formatBytes(total) : ""}`
    : `${visible.length} öğe`;
  $("download").disabled = chosen.length === 0;
  $("copy").disabled = visible.length === 0;
  $("download").textContent = chosen.length ? `${chosen.length} öğeyi indir` : "Seçilenleri indir";
}

function render() {
  renderKinds();
  renderList();
}

async function load() {
  const res = await browser.runtime.sendMessage({ type: "list", tabId: state.tabId });
  state.page = res.page;
  state.title = res.title;
  state.items = res.items.sort((a, b) => Kinds.indexOf(a.kind) - Kinds.indexOf(b.kind) || (b.size || 0) - (a.size || 0));
  $("page").textContent = state.title || host(state.page);
  render();
}

function showDeep(s) {
  const el = $("deepStatus");
  if (!s) { el.hidden = true; $("deep").title = "Bağlantılı sayfaları da tara"; return; }
  el.hidden = false;
  const found = s.found ? ` · ${s.found} yeni öğe` : "";
  el.textContent = s.running ? `Bağlantılı sayfalar taranıyor: ${s.done}/${s.total}${found} (durdurmak için ⇶)`
    : `${s.cancelled ? "Derin tarama durduruldu" : "Derin tarama bitti"}: ${s.done} sayfa${found}`;
  $("deep").title = s.running ? "Derin taramayı durdur" : "Bağlantılı sayfaları da tara";
  state.deepRunning = s.running;
}

async function init() {
  const fromTab = Number(new URLSearchParams(location.search).get("tab"));
  if (fromTab) {
    state.tabId = fromTab;
    document.body.classList.add("full");
    $("expand").hidden = true;
  } else {
    const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
    state.tabId = tab.id;
  }
  const settings = await loadSettings();
  $("minSize").value = String(settings.popupMinSize);
  $("minDim").value = String(settings.popupMinDim);
  $("options").onclick = () => browser.runtime.openOptionsPage();
  $("overlay").checked = await browser.runtime.sendMessage({ type: "overlay-get", tabId: state.tabId });
  $("overlay").onchange = () => browser.runtime.sendMessage({ type: "overlay-set", tabId: state.tabId, on: $("overlay").checked });
  $("expand").onclick = async () => {
    await browser.tabs.create({ url: browser.runtime.getURL(`popup.html?tab=${state.tabId}`) });
    window.close();
  };
  $("deep").onclick = () => browser.tabs.sendMessage(state.tabId, state.deepRunning ? { type: "deep-cancel" }
    : { type: "deep-start", depth: settings.deepDepth, maxPages: settings.deepMaxPages }, { frameId: 0 }).catch(() => {});
  browser.runtime.onMessage.addListener((msg, sender) => {
    if (msg.type === "deep-progress" && sender.tab && sender.tab.id === state.tabId) {
      showDeep(msg);
      if (!msg.running) load();
    }
  });
  browser.tabs.sendMessage(state.tabId, { type: "deep-state" }, { frameId: 0 }).then(showDeep, () => {});
  for (const id of ["search", "minSize", "minDim"]) $(id).addEventListener("input", render);
  $("all").onchange = () => {
    const visible = filtered();
    const allChosen = visible.every((i) => state.selected.has(i.url));
    for (const i of visible) {
      if (allChosen) state.selected.delete(i.url);
      else state.selected.add(i.url);
    }
    renderList();
  };
  $("rescan").onclick = async () => {
    await browser.runtime.sendMessage({ type: "rescan", tabId: state.tabId });
    setTimeout(load, 600);
  };
  $("scroll").onclick = async () => {
    $("scroll").disabled = true;
    await browser.runtime.sendMessage({ type: "autoscroll", tabId: state.tabId });
    $("scroll").disabled = false;
    load();
  };
  $("copy").onclick = async () => {
    const chosen = filtered().filter((i) => state.selected.has(i.url));
    const urls = (chosen.length ? chosen : filtered()).map((i) => { const t = target(i); return t.variantUrl || t.url; });
    await navigator.clipboard.writeText(urls.join("\n"));
    $("copy").textContent = `${urls.length} bağlantı kopyalandı`;
  };
  // Android'de uygulama zaten bu telefonda; "Sağanak ile indir" ona gönderir.
  $("phone").hidden = !phoneTarget(settings) || await onAndroid;
  $("phone").onclick = async () => {
    const chosen = filtered().filter((i) => state.selected.has(i.url));
    $("phone").disabled = true;
    const res = await browser.runtime.sendMessage({ type: "send-phone", items: chosen.map(target), folder: state.title, tabId: state.tabId });
    $("phone").disabled = false;
    $("phone").textContent = res.ok ? `${res.sent} öğe telefona gönderildi` : `Telefona gönderilemedi: ${res.error}`;
  };
  $("linkForm").onsubmit = async (e) => {
    e.preventDefault();
    const url = $("link").value.trim();
    $("sendLink").disabled = true;
    const res = await browser.runtime.sendMessage({ type: "send-link", url });
    $("sendLink").disabled = false;
    const status = $("linkStatus");
    status.hidden = false;
    if (res.ok) {
      $("link").value = "";
      status.textContent = res.cookies ? `Sağanak'a gönderildi · ${res.cookies} çerezle` : "Sağanak'a gönderildi · bu alan adı için çerez yok";
    } else {
      status.textContent = `Gönderilemedi: ${res.error}`;
    }
    $("install").hidden = res.ok || !res.unreachable;
  };

  $("download").onclick = async () => {
    const chosen = filtered().filter((i) => state.selected.has(i.url));
    $("download").disabled = true;
    const res = await browser.runtime.sendMessage({ type: "download", items: chosen.map(target), folder: state.title, tabId: state.tabId });
    $("download").disabled = false;
    const head = res.via === "saganak" ? `${res.started} öğe Sağanak'a gönderildi`
      : res.via === "firefox" ? `Sağanak'a ulaşılamadı (${res.error}) · ${res.started} indirme Firefox ile başladı`
      : "İndirilecek dosya yok";
    $("install").hidden = res.via !== "firefox";
    $("download").textContent = res.skipped ? `${head} · ${res.skipped} akış indirilemiyor (DRM, canlı yayın ya da Firefox ile)` : head;
  };
  await load();
  // Ağdan ve boyut sorgularından gelenler için liste açıkken tazelenir.
  setInterval(async () => {
    const before = state.items.length;
    const res = await browser.runtime.sendMessage({ type: "list", tabId: state.tabId });
    const sizesChanged = res.items.some((i) => {
      const old = state.items.find((o) => o.url === i.url);
      return !old || old.size !== i.size || old.kind !== i.kind;
    });
    if (res.items.length !== before || sizesChanged) load();
  }, 1500);
}

init();
