// The browser extension's messages.json files.
import { entry } from "./po.mjs";

export function readWebext(source, file) {
  return Object.entries(JSON.parse(source)).map(([key, m]) => entry({
    ctx: `ext:${key}`, id: m.message, refs: [file], extracted: m.description ? [m.description] : [],
  }));
}

/** The languages the extension can be shown in, by their own names. */
export function writeList(languages) {
  const rows = [...languages].sort((a, b) => a.native.localeCompare(b.native, "en"));
  return JSON.stringify(rows.map((l) => ({ code: l.code, name: l.native, folder: l.chrome, ...(l.dir === "rtl" && { rtl: true }) })), null, 2) + "\n";
}

export function writeWebext(texts) {
  return JSON.stringify(Object.fromEntries(texts.map(({ name, str }) => [name, { message: str[0] }])), null, 2) + "\n";
}
