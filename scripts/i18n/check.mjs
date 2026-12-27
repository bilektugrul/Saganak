// What a translation must keep from its English text, and the rules for the English texts themselves.
import { isMachine, isTranslated } from "./po.mjs";

const PLACEHOLDER = /\{ \$a\d+ \}|\{\w*\}|%\d+\$[sd]|\$\d/g;

const placeholders = (s) => (s.match(PLACEHOLDER) ?? []).sort();

/** The placeholders of a text, sorted. */
export const signature = (s) => placeholders(s).join(" ");

const edges = (s) => `${/^\s*/.exec(s)[0]}|${/\s*$/.exec(s)[0]}`;

/** What is wrong with a translated entry, as sentences. */
export function problemsOf(e, language) {
  const problems = [];
  if (!isTranslated(e)) {
    if (e.plural !== undefined && !e.flags.includes("fuzzy") && e.str.some(Boolean)) problems.push("some plural forms are empty");
    return problems;
  }
  const forms = e.plural === undefined ? 1 : language.plural.forms;
  if (e.str.length !== forms) problems.push(`${e.str.length} plural forms instead of ${forms}`);
  const wanted = placeholders(e.plural ?? e.id);
  const numbersOf = (i) => Array.from({ length: 1001 }, (_, n) => n).filter((n) => language.plural.form(n) === i);
  e.str.forEach((s, i) => {
    const has = placeholders(s);
    if (has.join() === wanted.join()) return;
    // A form that is only for one number may leave the number out.
    const missing = wanted.filter((p) => !has.includes(p));
    const extra = has.filter((p) => !wanted.includes(p));
    const single = e.plural !== undefined && numbersOf(i).length === 1 && missing.length === 1 && !extra.length;
    if (single) return;
    const name = e.plural === undefined ? "" : ` in form ${i}`;
    if (missing.length) problems.push(`${missing.join(", ")} missing${name}`);
    if (extra.length) problems.push(`${extra.join(", ")} isn't in the English text${name}`);
    if (!missing.length && !extra.length) problems.push(`placeholders repeated differently${name}`);
  });
  if (e.str.some((s) => edges(s) !== edges(e.id))) problems.push("spaces or line breaks at the start or end differ");
  return problems;
}

/** What is wrong with an English text. */
export function sourceProblems(e) {
  const problems = [];
  if ((e.id.match(/\{\}/g) ?? []).length > 1) problems.push("more than one {}; number them {0}, {1} so that translations can reorder them");
  return problems;
}

/** Entries a person translated in `before` that `after` lost, gave to the machine or replaced with its text. */
export function overwritten(before, after) {
  const now = new Map(after.map((e) => [`${e.ctx}\u0004${e.id}`, e]));
  return before.filter((e) => isTranslated(e) && !isMachine(e)).filter((e) => {
    const x = now.get(`${e.ctx}\u0004${e.id}`);
    return x && (isMachine(x) || !x.str.some(Boolean));
  });
}
