// The core's English texts, in the few forms of Fluent that crates/saganak-i18n/src/source.rs reads.
import { entry } from "./po.mjs";

export function readFtl(source, file) {
  const found = [];
  const lines = source.split(/\r?\n/);
  let notes = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const note = /^#\s*TRANSLATORS:\s*(.*)$/.exec(line);
    if (note) notes = [note[1]];
    if (!line.trim() || line.startsWith("#")) continue;
    const at = line.indexOf(" = ");
    if (at < 0) throw new Error(`${file}:${i + 1}: can't read "${line}"`);
    const e = entry({ ctx: `core:${line.slice(0, at)}`, id: line.slice(at + 3), refs: [file], extracted: notes, line: i + 1 });
    const counted = /^\{ \$a(\d+) ->$/.exec(e.id);
    if (counted) {
      const forms = [];
      while (lines[++i].trim() !== "}") forms.push(lines[i].slice(lines[i].indexOf("] ") + 2));
      if (forms.length !== 2) throw new Error(`${file}:${e.line}: a counted text needs [one] and *[other]`);
      [e.id, e.plural] = forms;
      e.extracted = [...notes, `The number is { $a${counted[1]} }.`];
    }
    found.push(e);
    notes = [];
  }
  return found;
}
