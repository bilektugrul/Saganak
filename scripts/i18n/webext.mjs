// The browser extension's messages.json files.
import { entry } from "./po.mjs";

export function readWebext(source, file) {
  return Object.entries(JSON.parse(source)).map(([key, m]) => entry({
    ctx: `ext:${key}`, id: m.message, refs: [file], extracted: m.description ? [m.description] : [],
  }));
}

export function writeWebext(texts) {
  return JSON.stringify(Object.fromEntries(texts.map(({ name, str }) => [name, { message: str[0] }])), null, 2) + "\n";
}
