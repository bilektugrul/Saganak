"use strict";

/** The address the content script gives a video played from a worker (its srcObject is a MediaSourceHandle). */
const WORKER_MEDIA = "worker-media:";

const Kinds = ["video", "audio", "image", "stream", "document", "archive", "program", "other"];

const KIND_EXTENSIONS = {
  video: ["mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "flv", "mpg", "mpeg", "3gp", "ts", "m2ts", "ogv"],
  audio: ["mp3", "m4a", "aac", "flac", "wav", "ogg", "oga", "opus", "wma", "alac", "aiff"],
  image: ["jpg", "jpeg", "png", "gif", "webp", "avif", "bmp", "svg", "tif", "tiff", "heic", "heif", "ico", "jxl"],
  stream: ["m3u8", "mpd"],
  document: ["pdf", "epub", "mobi", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "txt", "csv", "srt", "vtt", "ass"],
  archive: ["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "img", "dmg"],
  program: ["exe", "msi", "apk", "xapk", "deb", "rpm", "appimage", "pkg", "jar"],
};

const EXTENSION_KIND = {};
for (const [kind, list] of Object.entries(KIND_EXTENSIONS)) for (const ext of list) EXTENSION_KIND[ext] = kind;

function extensionOf(url) {
  try {
    const path = new URL(url).pathname;
    const name = path.substring(path.lastIndexOf("/") + 1);
    const dot = name.lastIndexOf(".");
    return dot > 0 ? name.substring(dot + 1).toLowerCase() : "";
  } catch (e) {
    return "";
  }
}

function kindOfMime(mime) {
  if (!mime) return null;
  const m = mime.toLowerCase().split(";")[0].trim();
  if (m === "application/vnd.apple.mpegurl" || m === "application/x-mpegurl" || m === "audio/mpegurl" || m === "application/dash+xml") return "stream";
  if (m.startsWith("video/")) return "video";
  if (m.startsWith("audio/")) return "audio";
  if (m.startsWith("image/")) return "image";
  if (m === "application/pdf" || m.startsWith("text/csv") || m.includes("officedocument") || m === "application/epub+zip") return "document";
  if (m.includes("zip") || m.includes("rar") || m.includes("7z") || m.includes("tar") || m.includes("gzip")) return "archive";
  if (m === "application/vnd.android.package-archive" || m.includes("msdownload") || m === "application/x-msi") return "program";
  return null;
}

function kindOf(url, mime) {
  return kindOfMime(mime) || EXTENSION_KIND[extensionOf(url)] || null;
}

/** Makes an address comparable: absolute, without #. null for invalid or undownloadable addresses. */
function normalizeUrl(raw, base) {
  if (!raw) return null;
  const value = String(raw).trim();
  if (!value || value.startsWith("data:") || value.startsWith("javascript:") || value.startsWith("about:")) return null;
  try {
    const u = new URL(value, base);
    if (u.protocol !== "http:" && u.protocol !== "https:" && u.protocol !== "blob:") return null;
    u.hash = "";
    return u.href;
  } catch (e) {
    return null;
  }
}

function fileNameOf(url, disposition) {
  if (disposition) {
    const star = /filename\*\s*=\s*[^']*'[^']*'([^;]+)/i.exec(disposition);
    if (star) {
      try { return decodeURIComponent(star[1].trim()); } catch (e) { /* fall back to the plain name */ }
    }
    const plain = /filename\s*=\s*"?([^";]+)"?/i.exec(disposition);
    if (plain) return plain[1].trim();
  }
  try {
    const path = new URL(url).pathname;
    const name = decodeURIComponent(path.substring(path.lastIndexOf("/") + 1));
    return name || new URL(url).hostname;
  } catch (e) {
    return url;
  }
}

/** The quality to send for a stream: the chosen one, or the best (first) if none; other items send themselves. */
function variantTarget(item, chosenUrl) {
  if (item.kind !== "stream" || !item.variants || !item.variants.length) return item;
  const v = item.variants.find((x) => x.url === chosenUrl) || item.variants[0];
  // A single-file DASH representation can be downloaded directly; otherwise the manifest and the chosen quality go together.
  return Object.assign({}, item, { url: v.direct ? v.url : item.url, variantUrl: v.url, variantLabel: v.label, kind: v.direct ? "video" : "stream" });
}

function i18n(key, ...subs) {
  return browser.i18n.getMessage(key, subs.map(String)) || key;
}

function decimal(text) {
  return text.replace(".", i18n("decimalSeparator"));
}

function localize(root) {
  document.documentElement.lang = browser.i18n.getUILanguage();
  for (const el of root.querySelectorAll("[data-i18n]")) el.textContent = i18n(el.dataset.i18n);
  for (const el of root.querySelectorAll("[data-i18n-title]")) el.title = i18n(el.dataset.i18nTitle);
  for (const el of root.querySelectorAll("[data-i18n-placeholder]")) el.placeholder = i18n(el.dataset.i18nPlaceholder);
  for (const el of root.querySelectorAll("[data-i18n-aria]")) el.setAttribute("aria-label", i18n(el.dataset.i18nAria));
}

function formatBytes(n) {
  if (n == null || n < 0) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  let v = n;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  return decimal(i === 0 ? v.toFixed(0) : v.toFixed(v < 10 ? 2 : v < 100 ? 1 : 0)) + " " + units[i];
}
