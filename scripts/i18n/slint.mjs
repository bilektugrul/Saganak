// Finds the texts of a .slint file: @tr("m", …), @tr("Ctx" => "m", …) and @tr("m" | "plural" % n, …). A text without a
// context has the name of the component or global it is in, as in Slint's own extractor.
import { entry } from "./po.mjs";

const TOKEN = /\/\/([^\n]*)|\/\*[\s\S]*?\*\/|"((?:[^"\\]|\\.)*)"|(@tr\s*\()|\b(?:component|global)\s+([A-Za-z_][\w-]*)|(=>|[{}|])|\S/g;
const NOTE = /^\s*TRANSLATORS:\s*(.*)$/;

const text = (s) => s.replace(/\\(?:u\{([0-9a-fA-F]+)\}|(.))/g, (_, hex, c) => (hex ? String.fromCodePoint(parseInt(hex, 16)) : c === "n" ? "\n" : c));

export function readSlint(source, file) {
  const tokens = [...source.matchAll(TOKEN)];
  const found = [];
  let depth = 0;
  let name = "";
  let notes = [];
  let noteLine = -9;
  const lineAt = (at) => source.slice(0, at).split("\n").length;
  for (let i = 0; i < tokens.length; i++) {
    const [, comment, , tr, component, sign] = tokens[i];
    if (comment !== undefined) {
      const note = NOTE.exec(comment);
      if (note) {
        notes = [note[1]];
        noteLine = lineAt(tokens[i].index);
      }
    } else if (component && depth === 0) name = component;
    else if (sign === "{") depth++;
    else if (sign === "}") depth--;
    else if (tr) {
      const line = lineAt(tokens[i].index);
      const next = () => tokens[++i];
      const string = () => {
        const t = next();
        if (t?.[2] === undefined) throw new Error(`${file}:${line}: @tr needs a text`);
        return text(t[2]);
      };
      let ctx = name;
      let id = string();
      if (tokens[i + 1]?.[0] === "=>") {
        i++;
        ctx = id;
        id = string();
      }
      let plural;
      if (tokens[i + 1]?.[0] === "|") {
        i++;
        plural = string();
      }
      found.push(entry({ ctx: `desktop:${ctx}`, id, plural, refs: [file], extracted: line - noteLine <= 2 ? notes : [], line }));
    }
  }
  return found;
}
