import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { readAndroid, writeAndroid } from "./android.mjs";
import { overwritten, problemsOf, signature, sourceProblems } from "./check.mjs";
import { readFtl } from "./ftl.mjs";
import { categoriesOf, readLanguages } from "./languages.mjs";
import { merge } from "./merge.mjs";
import { entry, isTranslated, parsePo, writePo } from "./po.mjs";
import { readSlint } from "./slint.mjs";
import { readWebext, writeWebext } from "./webext.mjs";

const pick = (e, ...keys) => Object.fromEntries(keys.map((k) => [k, e[k]]));
const languages = readLanguages(readFileSync(new URL("../../i18n/languages.tsv", import.meta.url), "utf8"));

// PO: folded lines, a BOM, CRLF, obsolete and fuzzy entries.
const poedit = `\ufeffmsgid ""
msgstr ""
"Language: de\\n"

# a note
#. Shown on the button
#: a.slint b.slint
#, fuzzy, c-format
#| msgid "Old"
msgctxt "desktop:Add"
msgid ""
"one \\"two\\" "
"three\\n"
msgstr "eins"

msgctxt "core:n"
msgid "{ $a1 } file"
msgid_plural "{ $a1 } files"
msgstr[0] "{ $a1 } Datei"
msgstr[1] "{ $a1 } "
"Dateien"

#~ msgctxt "desktop:Add"
#~ msgid "Gone"
#~ msgstr "Weg"
`.replace(/\n/g, "\r\n");
const po = parsePo(poedit);
assert.equal(po.fields.Language, "de");
assert.deepEqual(pick(po.entries[0], "id", "notes", "extracted", "refs", "flags", "line"), {
  id: 'one "two" three\n', notes: ["a note"], extracted: ["Shown on the button"], refs: ["a.slint", "b.slint"], flags: ["fuzzy", "c-format"], line: 11,
});
assert.equal(po.entries[0].previous.id, "Old");
assert.equal(isTranslated(po.entries[0]), false);
assert.deepEqual(po.entries[1].str, ["{ $a1 } Datei", "{ $a1 } Dateien"]);
assert.equal(po.entries[2].obsolete, true);
const written = writePo(po);
assert.equal(writePo(parsePo(written)), written);
const strip = (es) => es.map((e) => ({ ...e, line: 0 }));
assert.deepEqual(strip(parsePo(written).entries), strip(po.entries));
assert.throws(() => parsePo('msgid ""\nmsgstr ""\n\nmsgid "a"\nmsgstr "x"\n\nmsgid "a"\nmsgstr "y"', "de.po"), /de\.po:7: .*twice/);
assert.throws(() => parsePo('msgid "a"\nmsgstr oops', "de.po"), /de\.po:2/);

// Slint
const slint = readSlint(`
// @tr("in a comment")
component Card inherits Text {
    // TRANSLATORS: A verb.
    text: @tr("Open");
    Rectangle { visible: true; x: @tr("Ctx" => "Size {}", f(1)) }
    y: @tr("{n} file" | "{n} files" % count);
}
export global State { out property <string> s: @tr("say \\"hi\\"\\n"); }
`, "a.slint");
assert.deepEqual(slint.map((e) => [e.ctx, e.id, e.plural]), [
  ["desktop:Card", "Open", undefined], ["desktop:Ctx", "Size {}", undefined], ["desktop:Card", "{n} file", "{n} files"], ["desktop:State", 'say "hi"\n', undefined],
]);
assert.deepEqual([slint[0].extracted, slint[2].extracted], [["A verb."], []]);

// The core
const ftl = readFtl("# Texts\nhi = Hi { $a1 } = you\n\nn = { $a2 ->\n    [one] one\n   *[other] { $a2 }\n}\n", "en.ftl");
assert.deepEqual(ftl.map((e) => [e.ctx, e.id, e.plural]), [["core:hi", "Hi { $a1 } = you", undefined], ["core:n", "one", "{ $a2 }"]]);

// Android
const xml = `<resources>
    <string name="app" translatable="false">App</string>
    <!-- TRANSLATORS: A noun. -->
    <string name="a">Speed &amp; "it's" \\n %1$d%</string>
    <plurals name="b"><item quantity="one">%1$d file</item><item quantity="other">%1$d files</item></plurals>
</resources>`;
const android = readAndroid(xml, "strings.xml");
assert.deepEqual(android.map((e) => [e.ctx, e.id, e.plural, e.extracted[0]]), [["android:a", 'Speed & "it\'s" \n %1$d%', undefined, "A noun."], ["android:b", "%1$d file", "%1$d files", undefined]]);
const texts = android.map((e) => ({ name: e.ctx.slice(8), str: e.plural ? [e.id, e.plural] : [e.id], plural: e.plural }));
for (const native of [false, true]) {
  const out = writeAndroid(texts, { code: "tr", categories: ["one", "other"], android: native });
  assert.deepEqual(readAndroid(out, "x").map((e) => [e.id, e.plural]), android.map((e) => [e.id, e.plural]));
  assert.equal(out.includes("\\'"), native);
}

// The extension
const ext = readWebext('{"a": {"message": "Scan $1", "description": "d"}}', "messages.json");
assert.deepEqual(pick(ext[0], "ctx", "id", "extracted"), { ctx: "ext:a", id: "Scan $1", extracted: ["d"] });
assert.equal(writeWebext([{ name: "a", str: ["x"] }]), '{\n  "a": {\n    "message": "x"\n  }\n}\n');

// Merging
const src = (ctx, id, plural) => entry({ ctx, id, plural });
const done = (ctx, id, ...str) => entry({ ctx, id, str });
const merged = merge(
  [src("desktop:A", "Kept"), src("desktop:A", "Pause all."), src("desktop:A", "Delete all the files now"), src("core:k", "Entirely new words"), src("desktop:A", "Brand new"), src("desktop:B", "Moved")],
  [done("desktop:A", "Kept", "Bleibt"), done("desktop:A", "Pause all", "Alle anhalten"), done("desktop:A", "Delete all files now", "Alle löschen"), done("core:k", "Old", "Alt"), done("desktop:A", "Unrelated thing", "Etwas"), done("desktop:C", "Empty", "")],
);
assert.deepEqual(merged.map((e) => [e.id, e.str[0], e.flags[0], e.previous?.id, e.obsolete]), [
  ["Kept", "Bleibt", undefined, undefined, false],
  ["Pause all.", "Alle anhalten", undefined, undefined, false],
  ["Delete all the files now", "Alle löschen", "fuzzy", "Delete all files now", false],
  ["Entirely new words", "Alt", "fuzzy", "Old", false],
  ["Brand new", undefined, undefined, undefined, false],
  ["Moved", undefined, undefined, undefined, false],
  ["Unrelated thing", "Etwas", undefined, undefined, true],
]);
const back = merge([src("desktop:A", "Unrelated thing")], merged);
assert.deepEqual([back[0].str[0], back[0].obsolete], ["Etwas", false]);
assert.deepEqual(merge([src("desktop:A", "Get {0}")], [done("desktop:A", "Get {}", "{} holen")])[0].flags, ["fuzzy"]);

// Checking
const [de, ru, fr] = ["de", "ru", "fr"].map((c) => languages.get(c));
assert.equal(signature("{ $a2 } of { $a1 }, {n} {} %1$d $3"), "$3 %1$d { $a1 } { $a2 } {n} {}");
const wrong = (l, id, plural, ...str) => problemsOf(entry({ id, plural, str }), l);
assert.deepEqual(wrong(de, "Pause {0}", undefined, "Anhalten"), ["{0} missing"]);
assert.deepEqual(wrong(de, "Pause", undefined, "{0} anhalten"), ["{0} isn't in the English text"]);
assert.deepEqual(wrong(de, "Pause ", undefined, "Anhalten"), ["spaces or line breaks at the start or end differ"]);
assert.deepEqual(wrong(de, "One file", "{n} files", "Eine Datei", "{n} Dateien"), []);
assert.deepEqual(wrong(de, "Accepted", "{ $a1 } accepted", "Angenommen", "{ $a1 } angenommen"), []);
assert.deepEqual(wrong(fr, "One file", "{n} files", "Un fichier", "{n} fichiers"), ["{n} missing in form 0"]);
assert.deepEqual(wrong(ru, "{n} file", "{n} files", "{n} файл", "{n} файла"), ["2 plural forms instead of 3"]);
assert.deepEqual(wrong(ru, "{n} file", "{n} files", "{n} файл", "", ""), ["some plural forms are empty"]);
assert.equal(sourceProblems(src("desktop:A", "{} of {}")).length, 1);
assert.equal(sourceProblems(src("desktop:A", "{0} of {1}")).length, 0);
const person = done("desktop:A", "Kept", "Bleibt");
assert.equal(overwritten([person], [{ ...person, str: ["Behalten"] }]).length, 0);
assert.equal(overwritten([person], [{ ...person, notes: ["machine"] }]).length, 1);
assert.equal(overwritten([person], [{ ...person, str: [""] }]).length, 1);

// The table
assert.equal(languages.size, 87);
for (const l of languages.values()) assert.equal(categoriesOf(l).length, l.plural.forms, l.code);
assert.deepEqual(categoriesOf(ru), ["one", "few", "many"]);

console.log("translation tool tests passed");
