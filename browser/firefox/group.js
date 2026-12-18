"use strict";

const QUALITY_TOKEN = /[._\- ]+(?:\d{3,4}p\d{0,3}|\d{3,4}x\d{3,4}|[248]k|uhd|fhd|hd|sd|high|low|medium|mobile|source|vp0?9|av0?1|h26[45]|x26[45]|avc1?|hevc|mpeg4|aac|opus)(?=[._\- ]|$)/gi;

function fileStem(item) {
  let name = (item.name || "").toLowerCase().replace(/[?#].*$/, "");
  const dot = name.lastIndexOf(".");
  if (dot > 0) name = name.slice(0, dot);
  let prev;
  do {
    prev = name;
    name = name.replace(QUALITY_TOKEN, "").replace(/\.(?:mp4|m4v|webm|mkv|mov|ogv|mp3|m4a|ogg|opus|flac|wav)$/, "");
  } while (name !== prev);
  return name.replace(/[._\- ]+$/, "");
}

function hostOf(url) {
  try { return new URL(url).hostname; } catch (e) { return ""; }
}

/** The label that tells a file apart from the others of its group: its quality words, else its type and size. */
function variantLabel(item) {
  const name = (item.name || "").toLowerCase().replace(/[?#].*$/, "");
  const words = [];
  for (const m of name.matchAll(/(?:^|[._\- ])(\d{3,4}p\d{0,3}|\d{3,4}x\d{3,4}|[248]k|uhd|fhd|hd|sd)(?=[._\- ]|$)/gi)) words.push(m[1]);
  if (!words.length && item.width && item.height) words.push(`${item.width}×${item.height}`);
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1) : "";
  if (ext) words.push(ext.toUpperCase());
  return words.join(" · ");
}

/**
 * Plain video and audio files that are the same thing in several qualities (`clip.1080p.webm`,
 * `clip.480p.webm`) become one entry; everything else, streams included, stays an entry of its own.
 * Each entry: { key, members } with the best (largest) member first.
 */
function groupItems(items) {
  const entries = [];
  const byKey = new Map();
  for (const item of items) {
    const groupable = (item.kind === "video" || item.kind === "audio") && !item.url.startsWith("blob:");
    const stem = groupable ? fileStem(item) : "";
    if (!stem) { entries.push({ key: item.url, members: [item] }); continue; }
    const key = `${item.kind}|${hostOf(item.url)}|${stem}`;
    let entry = byKey.get(key);
    if (!entry) {
      entry = { key, members: [] };
      byKey.set(key, entry);
      entries.push(entry);
    }
    entry.members.push(item);
  }
  const out = [];
  for (const e of entries) {
    const labels = new Set(e.members.map(variantLabel));
    if (e.members.length > 1 && labels.size === e.members.length) {
      e.members.sort((a, b) => (b.size || 0) - (a.size || 0));
      out.push(e);
    } else {
      for (const m of e.members) out.push({ key: m.url, members: [m] });
    }
  }
  return out;
}

if (typeof module !== "undefined") module.exports = { groupItems, fileStem, variantLabel };
