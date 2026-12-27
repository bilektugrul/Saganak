// A language is added by its file alone: made-up translations of a few languages go through the tool in a copy of the
// repository's texts, and everything the apps read must come out.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { readLanguages } from "./languages.mjs";
import { isMachine, parsePo, writePo } from "./po.mjs";

const repo = join(dirname(fileURLToPath(import.meta.url)), "../..");
const copy = mkdtempSync(join(tmpdir(), "saganak-i18n-"));
const COMPOSE = "android/ui/src/commonMain/composeResources";
const APP = "android/app/src/main/res";
const LOCALES = "browser/shared/_locales";

try {
  for (const path of ["i18n", "scripts", "crates/saganak-desktop/ui", "crates/saganak-i18n/ftl", COMPOSE, APP, LOCALES]) {
    cpSync(join(repo, path), join(copy, path), { recursive: true });
  }
  const read = (file) => readFileSync(join(copy, file), "utf8");
  const run = (...args) => execFileSync(process.execPath, [join(copy, "scripts/i18n.mjs"), ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  const languages = readLanguages(read("i18n/languages.tsv"));

  for (const code of ["ar", "ja", "pt-br", "ru", "sr-latn", "ca-es-valencia", "he"]) {
    const l = languages.get(code);
    run("start", code);
    const file = `i18n/${code}.po`;
    const texts = {};
    for (const e of parsePo(read(file)).entries) (texts[e.ctx] ??= {})[e.id] = e.plural === undefined ? e.id : Array(l.plural.forms).fill(e.plural);
    writeFileSync(join(copy, "texts.json"), JSON.stringify(texts));
    run("fill", code, join(copy, "texts.json"));

    const po = parsePo(read(file));
    assert.ok(po.entries.every(isMachine), `${code}: every text is marked`);
    const [first] = po.entries;
    Object.assign(first, { str: first.str.map(() => "By a person"), notes: [] });
    writeFileSync(join(copy, file), writePo(po));
    run("fill", code, join(copy, "texts.json"));
    assert.deepEqual(parsePo(read(file)).entries[0].str, first.str, `${code}: a person's text stays`);

    run("update");
    for (const folder of l.android) {
      assert.ok(existsSync(join(copy, `${COMPOSE}/values-${folder}/strings.xml`)), code);
      assert.ok(existsSync(join(copy, `${APP}/values-${folder}/strings.xml`)), code);
    }
    assert.equal(Object.keys(JSON.parse(read(`${LOCALES}/${l.chrome}/messages.json`))).length, Object.keys(JSON.parse(read(`${LOCALES}/en/messages.json`))).length);
    const listed = JSON.parse(read("browser/shared/languages.json")).find((x) => x.code === code);
    assert.deepEqual(listed, { code, name: l.native, folder: l.chrome, ...(l.dir === "rtl" && { rtl: true }) });
    const marks = [`${COMPOSE}/values-${l.android[0]}/strings.xml`, `${LOCALES}/${l.chrome}/messages.json`].filter((f) => existsSync(join(copy, f)));
    for (const f of marks) assert.equal(read(f).includes("\u2068"), l.dir === "rtl", f);
    assert.match(run("stats"), new RegExp(`\\(\`${code}\`\\) \\| 100% .* \\| in progress \\|`), `${code}: never complete with a machine's texts`);
  }
  assert.match(run("check"), /languages are fine/);
} finally {
  rmSync(copy, { recursive: true, force: true });
}
console.log("a language can be added by its file");
