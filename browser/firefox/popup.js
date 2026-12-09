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

function describe(i) {
  const parts = [];
  if (i.size > 0) parts.push(formatBytes(i.size));
  if (i.width && i.height) parts.push(`${i.width}×${i.height}`);
  if (i.duration) parts.push(`${Math.floor(i.duration / 60)}:${String(i.duration % 60).padStart(2, "0")}`);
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

async function init() {
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  state.tabId = tab.id;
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
    const urls = (chosen.length ? chosen : filtered()).map((i) => i.url);
    await navigator.clipboard.writeText(urls.join("\n"));
    $("copy").textContent = `${urls.length} bağlantı kopyalandı`;
  };
  $("download").onclick = async () => {
    const chosen = filtered().filter((i) => state.selected.has(i.url));
    const res = await browser.runtime.sendMessage({ type: "download", items: chosen, folder: state.title });
    $("download").textContent = `${res.started} indirme başladı`;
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
