// Writes the data that tells the country of an IP address and names it. Needs only Node, no packages.
//
//   node scripts/countries.mjs table [--force]   the countries of IP addresses, from DB-IP's file of the month
//   node scripts/countries.mjs names             the countries' names in every language, from Unicode CLDR
import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateRawSync, gunzipSync, inflateRawSync } from "node:zlib";
import { readLanguages } from "./i18n/languages.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const CODES = join(root, "crates/saganak-net/data/codes.txt");
const TABLE = join(root, "crates/saganak-net/data/countries.bin");
const NAMES = join(root, "i18n/countries.tsv");
const DBIP = "https://db-ip.com/db/download/ip-to-country-lite";
const CLDR = "https://raw.githubusercontent.com/unicode-org/cldr-json/49.1.0/cldr-json/";

/** Countries whose full name in CLDR is too long for a list. */
const SHORT = ["HK", "MO", "PS"];
/** Languages CLDR has under another name than `i18n/languages.tsv`. */
const LOCALES = { no: "nb", pt: "pt-PT", "pt-br": "pt", quz: "qu", "zh-cn": "zh-Hans", "zh-tw": "zh-Hant" };

const UNKNOWN = 255;
/** Above this the new table differs from the old one more than a few months explain. */
const MOST_CHANGED = 0.05;

const codes = readFileSync(CODES, "utf8").split(" ");

async function fetched(url) {
  const r = await fetch(url);
  if (r.status === 404) return undefined;
  if (!r.ok) throw new Error(`${url}: ${r.status}`);
  return r;
}

const v4 = (text) => text.split(".").reduce((sum, part) => sum * 256 + Number(part), 0);

/** The first 48 bits; more would hardly tell more countries apart. */
function v6(text) {
  const [head, tail] = text.split("::").map((half) => half.split(":").filter(Boolean));
  const groups = tail ? [...head, ...Array(8 - head.length - tail.length).fill("0"), ...tail] : head;
  return groups.slice(0, 3).reduce((sum, group) => sum * 65536 + parseInt(group, 16), 0);
}

/** The starts of the ranges with their country, neighbours of the same one joined: IPv4, then IPv6. */
function rangesOf(csv) {
  const sections = [[], []];
  for (const line of csv.trimEnd().split("\n")) {
    const [from, , code] = line.trim().split(",");
    const country = code === "ZZ" ? UNKNOWN : codes.indexOf(code);
    if (country < 0) throw new Error(`${code} is new: add it at the end of codes.txt and its flag to the sheet of flags`);
    const six = from.includes(":");
    const ranges = sections[six ? 1 : 0];
    const start = six ? v6(from) : v4(from);
    const last = ranges.at(-1);
    if (last ? start < last[0] : start !== 0) throw new Error(`the ranges aren't in order at ${from}`);
    if (last?.[0] === start) last[1] = country;
    else ranges.push([start, country]);
  }
  return sections.map((ranges) => ranges.filter(([, country], i) => country !== ranges[i - 1]?.[1]));
}

function packed(ranges) {
  const bytes = [];
  let before = 0;
  for (const [start] of ranges) {
    let gap = start - before;
    before = start;
    for (; gap > 127; gap = Math.floor(gap / 128)) bytes.push((gap % 128) | 128);
    bytes.push(gap);
  }
  const count = Buffer.alloc(4);
  count.writeUInt32LE(ranges.length);
  const section = deflateRawSync(Buffer.concat([count, Buffer.from(bytes), Buffer.from(ranges.map(([, country]) => country))]), { level: 9 });
  const length = Buffer.alloc(4);
  length.writeUInt32LE(section.length);
  return Buffer.concat([length, section]);
}

/** The IPv4 ranges of a table this script wrote. */
function unpacked(table) {
  const bytes = inflateRawSync(table.subarray(12, 12 + table.readUInt32LE(8)));
  const count = bytes.readUInt32LE(0);
  let at = 4;
  let start = 0;
  return Array.from({ length: count }, (_, i) => {
    for (let unit = 1; ; unit *= 128) {
      const byte = bytes[at++];
      start += (byte & 127) * unit;
      if (byte < 128) break;
    }
    return [start, bytes[bytes.length - count + i]];
  });
}

/** The share of the IPv4 addresses with a country in either table whose country isn't the same. */
function changed(old, now) {
  const end = 2 ** 32;
  let [i, j, at, known, other] = [0, 0, 0, 0, 0];
  while (at < end) {
    const next = Math.min(old[i + 1]?.[0] ?? end, now[j + 1]?.[0] ?? end);
    const [a, b] = [old[i][1], now[j][1]];
    if (a !== UNKNOWN || b !== UNKNOWN) known += next - at;
    if (a !== b) other += next - at;
    if (old[i + 1]?.[0] === next) i++;
    if (now[j + 1]?.[0] === next) j++;
    at = next;
  }
  return other / known;
}

async function csvOf(month) {
  const file = await fetched(`https://download.db-ip.com/free/dbip-country-lite-${month}.csv.gz`);
  return file && gunzipSync(Buffer.from(await file.arrayBuffer()));
}

async function table(force) {
  const today = new Date();
  const monthOf = (back) => new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() - back)).toISOString().slice(0, 7);
  let month = monthOf(0);
  let csv = await csvOf(month);
  if (!csv) csv = await csvOf((month = monthOf(1)));
  if (!csv) throw new Error(`DB-IP has no file of ${month} or later`);
  const page = await (await fetched(DBIP)).text();
  if (!page.includes(createHash("sha1").update(csv).digest("hex"))) throw new Error(`The file of ${month} isn't the one ${DBIP} tells the SHA-1 of`);

  const sections = rangesOf(csv.toString());
  if (existsSync(TABLE)) {
    const old = readFileSync(TABLE);
    const share = changed(unpacked(old), sections[0]);
    console.log(`${(share * 100).toFixed(2)}% of the IPv4 addresses changed since ${old.toString("latin1", 0, 7)}`);
    if (share > MOST_CHANGED && !force) throw new Error("That is too much; look at the file, then use --force");
  }
  const whole = Buffer.concat([Buffer.from(`${month} `), ...sections.map(packed)]);
  writeFileSync(TABLE, whole);
  console.log(`${month}: ${sections.map((s) => s.length).join(" and ")} ranges, ${whole.length} bytes`);
}

async function names() {
  const locales = (await (await fetched(`${CLDR}cldr-core/availableLocales.json`)).json()).availableLocales.full;
  const territories = async (locale) =>
    (await (await fetched(`${CLDR}cldr-localenames-full/main/${locale}/territories.json`)).json()).main[locale].localeDisplayNames.territories;
  const english = await territories("en");
  const lines = [];
  for (const { code } of readLanguages(readFileSync(join(root, "i18n/languages.tsv"), "utf8")).values()) {
    const locale = locales.find((l) => l.toLowerCase() === (LOCALES[code] ?? code).toLowerCase());
    if (!locale) throw new Error(`CLDR has no ${code}`);
    const known = await territories(locale);
    const missing = codes.filter((c) => !known[c]);
    if (missing.length) console.log(`${code}: ${missing.join(", ")} in English`);
    const all = codes.map((c) => ({ code: c, name: (SHORT.includes(c) && known[`${c}-alt-short`]) || known[c] || english[c] }));
    const { compare } = new Intl.Collator(locale);
    all.sort((a, b) => compare(a.name, b.name));
    lines.push([code, ...all.map((c) => `${c.code} ${c.name}`)].join("\t"));
  }
  writeFileSync(NAMES, `${lines.join("\n")}\n`);
  console.log(`${lines.length} languages`);
}

async function main() {
  const [what, option, ...rest] = process.argv.slice(2);
  if (what === "table" && (!option || option === "--force") && !rest.length) await table(option === "--force");
  else if (what === "names" && !option) await names();
  else throw new Error("Usage: node scripts/countries.mjs table [--force] | names");
}

main().catch((e) => {
  console.error(e.message);
  process.exitCode = 1;
});
