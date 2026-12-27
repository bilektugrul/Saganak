// Keeps the translations in i18n/ in step with the app. Needs only Node, no packages.
//
//   node scripts/i18n.mjs update          brings i18n/*.po up to date and writes the Android and extension files
//   node scripts/i18n.mjs check           says what is wrong with the translations; changes nothing
//   node scripts/i18n.mjs stats           how much of each language is translated
//   node scripts/i18n.mjs start <code>    begins a new language
//   node scripts/i18n.mjs fill <code> <file.json>   puts machine translations where no person translated
import { existsSync, globSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { readAndroid, writeAndroid } from "./i18n/android.mjs";
import { overwritten, problemsOf, sourceProblems } from "./i18n/check.mjs";
import { readFtl } from "./i18n/ftl.mjs";
import { categoriesOf, readLanguages } from "./i18n/languages.mjs";
import { merge } from "./i18n/merge.mjs";
import { MACHINE, isMachine, isTranslated, keyOf, parsePo, writePo } from "./i18n/po.mjs";
import { readSlint } from "./i18n/slint.mjs";
import { isolate, readWebext, writeList, writeWebext } from "./i18n/webext.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const COMPOSE = "android/ui/src/commonMain/composeResources";
const APP = "android/app/src/main/res";
const LOCALES = "browser/shared/_locales";
const EXTENSION_LIST = "browser/shared/languages.json";
const TEMPLATE = "i18n/saganak.pot";

/** Below this share a language isn't offered, and Android and the extension get no files for it. */
const OFFERED = 0.2;
const COMPLETE = 0.95;

const read = (file) => readFileSync(join(root, file), "utf8").replace(/\r\n/g, "\n");
const languages = readLanguages(read("i18n/languages.tsv"));

/** The English texts of all four places, without doubles. */
function sources() {
  const slint = globSync("crates/saganak-desktop/ui/**/*.slint", { cwd: root }).map((f) => f.replaceAll("\\", "/")).sort();
  const all = [
    ...slint.flatMap((f) => readSlint(read(f), f)),
    ...readFtl(read("crates/saganak-i18n/ftl/en.ftl"), "crates/saganak-i18n/ftl/en.ftl"),
    ...readAndroid(read(`${COMPOSE}/values/strings.xml`), `${COMPOSE}/values/strings.xml`),
    ...readAndroid(read(`${APP}/values/strings.xml`), `${APP}/values/strings.xml`, "android:app/"),
    ...readWebext(read(`${LOCALES}/en/messages.json`), `${LOCALES}/en/messages.json`),
  ];
  const byKey = new Map();
  for (const e of all) {
    const known = byKey.get(keyOf(e));
    if (!known) byKey.set(keyOf(e), e);
    else {
      known.plural ??= e.plural;
      known.refs = [...new Set([...known.refs, ...e.refs])];
      known.extracted = [...new Set([...known.extracted, ...e.extracted])];
    }
  }
  return [...byKey.values()].map((e) => ({ ...e, line: 0 }));
}

const template = (texts) => writePo({ notes: ["Sağanak's English texts, written by scripts/i18n.mjs."], fields: { "Content-Type": "text/plain; charset=UTF-8" }, entries: texts });

const codes = () => readdirSync(join(root, "i18n")).filter((f) => f.endsWith(".po")).map((f) => f.slice(0, -3)).sort();
const load = (code) => parsePo(read(`i18n/${code}.po`), `i18n/${code}.po`);

function languageOf(code) {
  const l = languages.get(code);
  if (!l) throw new Error(`"${code}" isn't in i18n/languages.tsv`);
  return l;
}

const header = (l, fields = {}) => ({ ...fields, "Content-Type": "text/plain; charset=UTF-8", Language: l.code, "Plural-Forms": l.pluralForms });

function statsOf(po) {
  const live = po.entries.filter((e) => !e.obsolete);
  const done = live.filter(isTranslated);
  return { total: live.length, done: done.length, machine: done.filter(isMachine).length, share: live.length ? done.length / live.length : 0 };
}

/** The files made from one language's translations: path to content. */
function outputs(code, po) {
  const l = languageOf(code);
  const files = new Map();
  if (l.hidden || statsOf(po).share < OFFERED) return files;
  const texts = (prefix) => po.entries.filter((e) => isTranslated(e) && e.ctx.startsWith(prefix)).map((e) => ({ ...e, name: e.ctx.slice(prefix.length) }));
  const forAndroid = (prefix) => (l.dir === "rtl" ? texts(prefix).map((e) => ({ ...e, str: e.str.map((s) => isolate(s, /%\d*\$?[sd]/g)) })) : texts(prefix));
  const categories = categoriesOf(l);
  for (const folder of l.android) {
    files.set(`${COMPOSE}/values-${folder}/strings.xml`, writeAndroid(forAndroid("android:").filter((t) => !t.name.includes("/")), { code, categories }));
    files.set(`${APP}/values-${folder}/strings.xml`, writeAndroid(forAndroid("android:app/"), { code, categories, android: true }));
  }
  files.set(`${LOCALES}/${l.chrome}/messages.json`, writeWebext(texts("ext:"), l.dir === "rtl"));
  return files;
}

/** Files of languages that have none any more. */
function stale(files) {
  const made = [...globSync(`${COMPOSE}/values-*/strings.xml`, { cwd: root }), ...globSync(`${APP}/values-*/strings.xml`, { cwd: root }), ...globSync(`${LOCALES}/*/messages.json`, { cwd: root })];
  return made.map((f) => f.replaceAll("\\", "/")).filter((f) => f !== `${LOCALES}/en/messages.json` && !files.has(f));
}

/** Everything `update` writes, from what is in the repository now. */
function wanted() {
  const texts = sources();
  const files = new Map([[TEMPLATE, template(texts)]]);
  const listed = [languageOf("en")];
  for (const code of codes()) {
    const old = load(code);
    const po = { ...old, fields: header(languageOf(code), old.fields), entries: merge(texts, old.entries) };
    files.set(`i18n/${code}.po`, writePo(po));
    for (const [f, content] of outputs(code, po)) files.set(f, content);
    if (files.has(`${LOCALES}/${languageOf(code).chrome}/messages.json`)) listed.push(languageOf(code));
  }
  files.set(EXTENSION_LIST, writeList(listed));
  return files;
}

function save(file, content) {
  const path = join(root, file);
  if (existsSync(path) && read(file) === content) return;
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, content);
  console.log(`wrote ${file}`);
}

function update() {
  const files = wanted();
  for (const [f, content] of files) save(f, content);
  for (const f of stale(files)) {
    rmSync(join(root, f));
    console.log(`removed ${f}`);
  }
}

/** `base`: a git commit whose translations by people must still be there. */
function check({ outdated = "error", base } = {}) {
  const errors = [];
  const warnings = [];
  for (const e of sources()) for (const p of sourceProblems(e)) errors.push(`${e.refs[0]}: ${e.ctx} "${e.id}": ${p}`);
  for (const l of languages.values()) categoriesOf(l);
  for (const code of codes()) {
    const l = languageOf(code);
    const po = load(code);
    const at = (e) => `i18n/${code}.po:${e.line}: ${e.ctx} "${e.id}"`;
    if (po.fields["Plural-Forms"] !== l.pluralForms) errors.push(`i18n/${code}.po: Plural-Forms must be "${l.pluralForms}"`);
    const live = po.entries.filter((e) => !e.obsolete);
    for (const e of live) for (const p of problemsOf(e, l)) errors.push(`${at(e)}: ${p}`);
    if (code === "tr") for (const e of live) {
      if (!isTranslated(e)) errors.push(`${at(e)}: not translated`);
      else if (isMachine(e)) errors.push(`${at(e)}: marked as a machine translation`);
    }
    if (base) {
      const before = atCommit(base, `i18n/${code}.po`);
      if (before) for (const e of overwritten(parsePo(before).entries, po.entries)) errors.push(`${at(e)}: a person's translation was replaced or removed`);
    }
  }
  const files = wanted();
  const old = [...files].filter(([f, content]) => !existsSync(join(root, f)) || read(f) !== content).map(([f]) => f);
  for (const f of [...old, ...stale(files)]) (outdated === "error" ? errors : warnings).push(`${f} is out of date; run node scripts/i18n.mjs update`);
  for (const w of warnings) console.log(`warning: ${w}`);
  for (const e of errors) console.error(e);
  console.log(errors.length ? `${errors.length} problems` : `${codes().length} languages are fine`);
  return errors.length === 0;
}

function atCommit(commit, file) {
  try {
    return execFileSync("git", ["show", `${commit}:${file}`], { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], maxBuffer: 1 << 26 });
  } catch {
    return undefined;
  }
}

function stats() {
  const rows = codes().map((code) => [languageOf(code), statsOf(load(code))]).sort((a, b) => b[1].share - a[1].share);
  console.log("| Language | Translated | By machine | State |\n|---|---|---|---|");
  for (const [l, s] of rows) {
    const state = l.hidden || s.share < OFFERED ? "not offered yet" : s.share >= COMPLETE && !s.machine ? "complete" : "in progress";
    console.log(`| ${l.english} (\`${l.code}\`) | ${Math.floor(s.share * 100)}% (${s.done}/${s.total}) | ${s.machine || "–"} | ${state} |`);
  }
}

function start(code) {
  const l = languageOf(code);
  if (code === "en") throw new Error("English texts are in the app's own files");
  if (existsSync(join(root, `i18n/${code}.po`))) throw new Error(`i18n/${code}.po is already there`);
  save(`i18n/${code}.po`, writePo({ notes: [`${l.english} translation of Sağanak.`], fields: header(l), entries: merge(sources(), []) }));
}

/** `file`: { "<ctx>": { "<English>": "text" or ["form 0", …] } }. */
function fill(code, file) {
  const l = languageOf(code);
  if (code === "en" || code === "tr") throw new Error(`${l.english} is written by people only`);
  const given = JSON.parse(readFileSync(file, "utf8"));
  const po = load(code);
  let count = 0;
  for (const e of po.entries) {
    const text = given[e.ctx]?.[e.id];
    if (text === undefined || e.obsolete || (isTranslated(e) && !isMachine(e))) continue;
    if (e.flags.includes("fuzzy") && !isMachine(e)) continue;
    const filled = { ...e, str: [text].flat(), flags: e.flags.filter((f) => f !== "fuzzy"), previous: undefined, notes: [...e.notes.filter((n) => n !== MACHINE), MACHINE] };
    const wrong = problemsOf(filled, l);
    if (wrong.length) console.error(`${e.ctx} "${e.id}": ${wrong.join("; ")}`);
    else {
      Object.assign(e, filled);
      count++;
    }
  }
  save(`i18n/${code}.po`, writePo(po));
  console.log(`${count} texts`);
}

const [command, ...args] = process.argv.slice(2);
const option = (name) => args.find((a) => a.startsWith(`--${name}=`))?.slice(name.length + 3);
const commands = {
  update,
  check: () => { if (!check({ outdated: option("outdated"), base: option("base") })) process.exitCode = 1; },
  stats,
  start: () => start(args[0]),
  fill: () => fill(args[0], args[1]),
};
if (!commands[command]) {
  console.error("Usage: node scripts/i18n.mjs update | check | stats | start <code> | fill <code> <file.json>");
  process.exitCode = 1;
} else {
  try {
    commands[command]();
  } catch (e) {
    console.error(e.message);
    process.exitCode = 1;
  }
}
