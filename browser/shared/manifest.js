"use strict";

/**
 * Parses HLS and DASH manifests.
 * Result: { type: "hls"|"dash", master: bool, variants: [...], audio: [...], subtitles: [...],
 *          duration, segments, encrypted, drm }
 * Each variant: { url, width, height, bandwidth, codecs, label, kind: "video"|"audio" }
 */

function resolveUrl(url, base) {
  try { return new URL(url, base).href; } catch (e) { return url; }
}

/** Parses HLS attributes: BANDWIDTH=1,RESOLUTION=1920x1080,CODECS="avc1,mp4a" */
function hlsAttributes(line) {
  const attrs = {};
  const re = /([A-Z0-9-]+)=("[^"]*"|[^,]*)/g;
  let m;
  while ((m = re.exec(line))) attrs[m[1]] = m[2].startsWith('"') ? m[2].slice(1, -1) : m[2];
  return attrs;
}

function qualityLabel(v) {
  const parts = [];
  if (v.height) parts.push(`${v.height}p`);
  else if (v.kind === "audio") parts.push(i18n("kindAudio"));
  if (v.bandwidth) parts.push(v.bandwidth >= 1e6 ? `${decimal((v.bandwidth / 1e6).toFixed(1))} Mb/s` : `${Math.round(v.bandwidth / 1e3)} kb/s`);
  if (v.name) parts.push(v.name);
  return parts.join(" · ") || i18n("defaultLabel");
}

/** Some sites list one file as several qualities: the one its address names (`…/720p.m3u8`) stays, else the best. */
function realVariants(variants) {
  const named = (v) => v.height > 0 && new RegExp(`(^|\\D)${v.height}p`).test(v.url);
  const kept = new Map();
  for (const v of variants) {
    const other = kept.get(v.url);
    if (!other || (named(v) && !named(other))) kept.set(v.url, v);
  }
  return variants.filter((v) => kept.get(v.url) === v);
}

function parseHls(text, base) {
  const lines = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
  const result = { type: "hls", master: false, variants: [], audio: [], subtitles: [], duration: 0, segments: 0, segmentUrls: [], encrypted: false, drm: false };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (line.startsWith("#EXT-X-STREAM-INF:")) {
      result.master = true;
      const a = hlsAttributes(line.slice(18));
      let j = i + 1;
      while (j < lines.length && lines[j].startsWith("#")) j++;
      if (j >= lines.length) break;
      const [w, h] = (a.RESOLUTION || "").split("x").map(Number);
      const v = {
        url: resolveUrl(lines[j], base), kind: "video", width: w || 0, height: h || 0,
        bandwidth: Number(a["AVERAGE-BANDWIDTH"] || a.BANDWIDTH) || 0, codecs: a.CODECS || "", name: a.NAME || "",
      };
      v.label = qualityLabel(v);
      result.variants.push(v);
      i = j;
    } else if (line.startsWith("#EXT-X-MEDIA:")) {
      const a = hlsAttributes(line.slice(13));
      if (!a.URI) continue;
      const entry = { url: resolveUrl(a.URI, base), name: a.NAME || "", language: a.LANGUAGE || "", kind: a.TYPE === "AUDIO" ? "audio" : "subtitle" };
      entry.label = [entry.name, entry.language].filter(Boolean).join(" · ") || entry.kind;
      if (a.TYPE === "AUDIO") result.audio.push(entry);
      else if (a.TYPE === "SUBTITLES") result.subtitles.push(entry);
    } else if (line.startsWith("#EXTINF:")) {
      result.duration += parseFloat(line.slice(8)) || 0;
      result.segments++;
      let j = i + 1;
      while (j < lines.length && lines[j].startsWith("#")) j++;
      if (j < lines.length && result.segmentUrls.length < 5000) result.segmentUrls.push(resolveUrl(lines[j], base));
    } else if (line.startsWith("#EXT-X-KEY:") || line.startsWith("#EXT-X-SESSION-KEY:")) {
      const a = hlsAttributes(line.slice(line.indexOf(":") + 1));
      if (a.METHOD && a.METHOD !== "NONE") {
        result.encrypted = true;
        // AES-128 can be decrypted; SAMPLE-AES and key systems (Widevine/FairPlay) are DRM.
        if (a.METHOD !== "AES-128" || (a.KEYFORMAT && a.KEYFORMAT !== "identity")) result.drm = true;
      }
    }
  }
  result.variants.sort((a, b) => (b.height - a.height) || (b.bandwidth - a.bandwidth));
  result.variants = realVariants(result.variants);
  result.duration = Math.round(result.duration);
  return result;
}

function isoDuration(value) {
  const m = /P(?:(\d+)D)?T?(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?/.exec(value || "");
  if (!m) return 0;
  return Math.round((+m[1] || 0) * 86400 + (+m[2] || 0) * 3600 + (+m[3] || 0) * 60 + (+m[4] || 0));
}

function parseDash(text, base) {
  const doc = new DOMParser().parseFromString(text, "application/xml");
  const mpd = doc.querySelector("MPD");
  const result = { type: "dash", master: true, variants: [], audio: [], subtitles: [], duration: 0, segments: 0, encrypted: false, drm: false };
  if (!mpd) return result;
  result.duration = isoDuration(mpd.getAttribute("mediaPresentationDuration"));
  const mpdBase = mpd.querySelector(":scope > BaseURL");
  const root = resolveUrl(mpdBase ? mpdBase.textContent.trim() : "", base);
  for (const set of mpd.querySelectorAll("AdaptationSet")) {
    const setType = (set.getAttribute("mimeType") || set.getAttribute("contentType") || "").toLowerCase();
    if (set.querySelector("ContentProtection")) result.drm = result.encrypted = true;
    for (const rep of set.querySelectorAll("Representation")) {
      const type = (rep.getAttribute("mimeType") || setType).toLowerCase();
      const kind = type.includes("audio") ? "audio" : type.includes("text") || type.includes("vtt") ? "subtitle" : "video";
      const repBase = rep.querySelector("BaseURL");
      const v = {
        // A single-file representation (BaseURL) can be downloaded directly; for a segmented one the address is the manifest.
        url: repBase ? resolveUrl(repBase.textContent.trim(), root) : base,
        direct: !!repBase,
        kind,
        id: rep.getAttribute("id") || "",
        width: +rep.getAttribute("width") || +set.getAttribute("width") || 0,
        height: +rep.getAttribute("height") || +set.getAttribute("height") || 0,
        bandwidth: +rep.getAttribute("bandwidth") || 0,
        codecs: rep.getAttribute("codecs") || set.getAttribute("codecs") || "",
        name: set.getAttribute("lang") || "",
      };
      if (rep.querySelector("ContentProtection")) result.drm = result.encrypted = true;
      v.label = qualityLabel(v);
      if (kind === "audio") result.audio.push(v);
      else if (kind === "subtitle") result.subtitles.push(v);
      else result.variants.push(v);
    }
  }
  result.variants.sort((a, b) => (b.height - a.height) || (b.bandwidth - a.bandwidth));
  result.audio.sort((a, b) => b.bandwidth - a.bandwidth);
  return result;
}

function parseManifest(text, url) {
  const head = (text || "").trimStart().slice(0, 256);
  if (head.startsWith("#EXTM3U")) return parseHls(text, url);
  if (/<MPD/i.test(head) || /<\?xml/i.test(head) && /<MPD/i.test(text.slice(0, 4096))) return parseDash(text, url);
  return null;
}

/** Approximate size from bitrate and duration. */
function estimateSize(bandwidth, duration) {
  return bandwidth && duration ? Math.round((bandwidth * duration) / 8) : null;
}

if (typeof module !== "undefined") module.exports = { parseManifest };
