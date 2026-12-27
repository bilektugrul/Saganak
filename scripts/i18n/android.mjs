// The Android app's strings.xml files: reads the English one, writes the others from the translations.
import { entry } from "./po.mjs";

const ENTITIES = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
const ESCAPES = { n: "\n", t: "\t" };

// Compose reads \n, \t, \uXXXX and \\ itself; Android's own resources also escape quotes.
const read = (s) => s.trim()
  .replace(/&(\w+);/g, (m, name) => ENTITIES[name] ?? m)
  .replace(/\\(?:u([0-9a-fA-F]{4})|(.))/g, (_, hex, c) => (hex ? String.fromCharCode(parseInt(hex, 16)) : ESCAPES[c] ?? c));
const xml = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const write = (s, android) => {
  const escaped = xml(s).replace(/\\/g, "\\\\").replace(/\n/g, "\\n").replace(/\t/g, "\\t");
  return android ? escaped.replace(/(['"])/g, "\\$1").replace(/^([@?])/, "\\$1") : escaped;
};

const ITEM = /<!--([\s\S]*?)-->|<string name="([^"]+)"([^>]*)>([\s\S]*?)<\/string>|<plurals name="([^"]+)"[^>]*>([\s\S]*?)<\/plurals>/g;

export function readAndroid(source, file, prefix = "android:") {
  const found = [];
  let notes = [];
  for (const m of source.matchAll(ITEM)) {
    const line = source.slice(0, m.index).split("\n").length;
    if (m[1] !== undefined) {
      const note = /^\s*TRANSLATORS:\s*([\s\S]*?)\s*$/.exec(m[1]);
      notes = note ? [note[1]] : [];
      continue;
    }
    if (m[5]) {
      const forms = Object.fromEntries([...m[6].matchAll(/<item quantity="(\w+)">([\s\S]*?)<\/item>/g)].map((x) => [x[1], read(x[2])]));
      found.push(entry({ ctx: prefix + m[5], id: forms.one ?? forms.other, plural: forms.other, refs: [file], extracted: notes, line }));
    } else if (!m[3].includes('translatable="false"')) {
      found.push(entry({ ctx: prefix + m[2], id: read(m[4]), refs: [file], extracted: notes, line }));
    }
    notes = [];
  }
  return found;
}

/** `texts`: [{ name, str, plural }], `categories`: the CLDR category of each plural form. */
export function writeAndroid(texts, { code, categories, android = false }) {
  const lines = ['<?xml version="1.0" encoding="utf-8"?>', `<!-- Written by scripts/i18n.mjs from i18n/${code}.po; change that file instead. -->`, "<resources>"];
  for (const { name, str, plural } of texts) {
    if (plural === undefined) {
      lines.push(`    <string name="${name}">${write(str[0], android)}</string>`);
      continue;
    }
    lines.push(`    <plurals name="${name}">`);
    str.forEach((s, i) => lines.push(`        <item quantity="${categories[i]}">${write(s, android)}</item>`));
    lines.push("    </plurals>");
  }
  return lines.join("\n") + "\n</resources>\n";
}
