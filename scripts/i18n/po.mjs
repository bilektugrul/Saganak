// Reads and writes gettext PO files. An entry: { ctx, id, plural?, str: [...], notes, extracted, refs, flags,
// previous?: { ctx, id, plural }, obsolete, line }.

const ESCAPES = { n: "\n", t: "\t", r: "\r", '"': '"', "\\": "\\" };
const unquote = (s) => s.replace(/\\(.)/g, (_, c) => ESCAPES[c] ?? c);
const quote = (s) => `"${s.replace(/[\\"\n\t\r]/g, (c) => ({ "\n": "\\n", "\t": "\\t", "\r": "\\r" })[c] ?? `\\${c}`)}"`;

export const MACHINE = "machine";

export const keyOf = (e) => `${e.ctx}\u0004${e.id}`;
export const isMachine = (e) => e.notes.some((n) => n.trim() === MACHINE);
export const isTranslated = (e) => !e.obsolete && !e.flags.includes("fuzzy") && e.str.length > 0 && e.str.every((s) => s !== "");

export function entry(fields) {
  return { ctx: "", id: "", plural: undefined, str: [], notes: [], extracted: [], refs: [], flags: [], previous: undefined, obsolete: false, line: 0, ...fields };
}

export function parsePo(text, file = "po") {
  const entries = [];
  let e;
  let target;
  const fresh = (line) => {
    if (e && e.idSeen) finish();
    e ??= Object.assign(entry({ line }), { idSeen: false });
  };
  const finish = () => {
    delete e.idSeen;
    entries.push(e);
    e = undefined;
    target = undefined;
  };
  text.replace(/^\ufeff/, "").split(/\r?\n/).forEach((raw, i) => {
    const line = i + 1;
    const fail = (why) => { throw new Error(`${file}:${line}: ${why}`); };
    let s = raw.trim();
    if (!s) {
      if (e?.idSeen) finish();
      return;
    }
    let obsolete = false;
    let previous = false;
    if (s.startsWith("#~")) {
      obsolete = true;
      s = s.slice(2).trim();
    }
    if (s.startsWith("#|") || (obsolete && s.startsWith("|"))) {
      previous = true;
      s = s.slice(s.startsWith("#") ? 2 : 1).trim();
    }
    if (s.startsWith("#")) {
      fresh(line);
      const body = s.slice(2).trim();
      if (s[1] === ".") e.extracted.push(body);
      else if (s[1] === ":") e.refs.push(...body.split(/\s+/));
      else if (s[1] === ",") e.flags.push(...body.split(",").map((f) => f.trim()).filter(Boolean));
      else e.notes.push(s.slice(1).trim());
      return;
    }
    const m = /^(?:(msgctxt|msgid_plural|msgid|msgstr)(?:\[(\d+)\])?\s+)?"(.*)"$/.exec(s);
    if (!m) fail(`can't read "${s.slice(0, 40)}"`);
    const [, word, index, body] = m;
    const value = unquote(body);
    if (!word) {
      if (!target) fail("a text without a keyword");
      target(value);
      return;
    }
    if ((word === "msgctxt" || word === "msgid") && !previous) fresh(line);
    e ??= Object.assign(entry({ line }), { idSeen: false });
    if (previous) e.previous ??= { ctx: "", id: "", plural: undefined };
    const at = previous ? e.previous : e;
    const field = { msgctxt: "ctx", msgid: "id", msgid_plural: "plural" }[word];
    if (field) {
      if (field === "id" && !previous) {
        e.idSeen = true;
        e.line = line;
      }
      if (obsolete) e.obsolete = true;
      at[field] = value;
      target = (more) => { at[field] += more; };
    } else {
      const n = Number(index ?? 0);
      e.str[n] = value;
      const here = e;
      target = (more) => { here.str[n] += more; };
    }
  });
  if (e?.idSeen) finish();
  const header = entries[0]?.id === "" && !entries[0].ctx ? entries.shift() : entry({ str: [""] });
  const fields = Object.fromEntries(header.str[0].split("\n").filter(Boolean).map((l) => {
    const at = l.indexOf(":");
    return [l.slice(0, at), l.slice(at + 1).trim()];
  }));
  const seen = new Set();
  for (const x of entries) {
    if (seen.has(keyOf(x))) throw new Error(`${file}:${x.line}: "${x.ctx}" "${x.id}" is there twice`);
    seen.add(keyOf(x));
  }
  return { notes: header.notes, fields, entries };
}

function writeEntry(e) {
  const out = [];
  const mark = e.obsolete ? "#~ " : "";
  for (const n of e.notes) out.push(n ? `# ${n}` : "#");
  for (const x of e.extracted) out.push(`#. ${x}`);
  for (const r of e.refs) out.push(`#: ${r}`);
  if (e.flags.length) out.push(`#, ${e.flags.join(", ")}`);
  if (e.previous) {
    if (e.previous.ctx) out.push(`${mark}#| msgctxt ${quote(e.previous.ctx)}`);
    out.push(`${mark}#| msgid ${quote(e.previous.id)}`);
    if (e.previous.plural !== undefined) out.push(`${mark}#| msgid_plural ${quote(e.previous.plural)}`);
  }
  if (e.ctx) out.push(`${mark}msgctxt ${quote(e.ctx)}`);
  out.push(`${mark}msgid ${quote(e.id)}`);
  if (e.plural === undefined) out.push(`${mark}msgstr ${quote(e.str[0] ?? "")}`);
  else {
    out.push(`${mark}msgid_plural ${quote(e.plural)}`);
    (e.str.length ? e.str : [""]).forEach((s, i) => out.push(`${mark}msgstr[${i}] ${quote(s)}`));
  }
  return out.join("\n");
}

export function writePo({ notes, fields, entries }) {
  const head = notes.map((n) => (n ? `# ${n}` : "#"));
  head.push('msgid ""', 'msgstr ""', ...Object.entries(fields).map(([k, v]) => quote(`${k}: ${v}\n`)));
  return [head.join("\n"), ...entries.map(writeEntry)].join("\n\n") + "\n";
}
