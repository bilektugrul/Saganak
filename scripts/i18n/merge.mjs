// Brings a translation file up to date with the English texts.
import { entry, keyOf } from "./po.mjs";
import { signature } from "./check.mjs";

const plain = (s) => s.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "");
const wordsOf = (s) => new Set(s.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? []);

/** How much two texts share, from 0 to 1. */
function likeness(a, b) {
  const [x, y] = [wordsOf(a), wordsOf(b)];
  const shared = [...x].filter((w) => y.has(w)).length;
  return x.size + y.size ? (2 * shared) / (x.size + y.size) : 0;
}

const sameTexts = (a, b) => a.id === b.id && a.plural === b.plural;
const nearlySame = (a, b) => plain(a.id) === plain(b.id) && plain(a.plural ?? "") === plain(b.plural ?? "")
  && (a.plural === undefined) === (b.plural === undefined) && signature(a.id) === signature(b.id);

/** `sources` in order, with the translations of `old`; what is no longer in the app stays at the end as obsolete. */
export function merge(sources, old) {
  const byKey = new Map(old.map((e) => [keyOf(e), e]));
  const live = new Set(sources.map(keyOf));
  const leftByCtx = new Map();
  for (const e of old) if (!live.has(keyOf(e))) leftByCtx.set(e.ctx, [...(leftByCtx.get(e.ctx) ?? []), e]);
  const used = new Set();
  const merged = sources.map((s) => {
    const { ctx, id, plural, refs, extracted } = s;
    const base = { ctx, id, plural, refs, extracted };
    const same = byKey.get(keyOf(s));
    let from = same;
    if (!from) {
      const left = (leftByCtx.get(ctx) ?? []).filter((e) => !used.has(e));
      const keyed = !ctx.startsWith("desktop:");
      from = left.find((e) => nearlySame(e, s))
        ?? (keyed ? left.find((e) => !e.obsolete) : left.filter((e) => !e.obsolete).map((e) => [likeness(e.id, id), e]).filter(([l]) => l >= 0.6).sort((a, b) => b[0] - a[0])[0]?.[1]);
    }
    if (!from) return entry(base);
    used.add(from);
    const kept = { ...base, str: from.str, notes: from.notes, flags: from.flags, previous: from.previous };
    if (sameTexts(from, s) || nearlySame(from, s)) return entry(kept);
    if (!from.str.some(Boolean)) return entry(base);
    const flags = from.flags.includes("fuzzy") ? from.flags : [...from.flags, "fuzzy"];
    return entry({ ...kept, flags, previous: from.previous ?? { ctx: from.ctx === ctx ? "" : from.ctx, id: from.id, plural: from.plural } });
  });
  const gone = old.filter((e) => !live.has(keyOf(e)) && !used.has(e) && e.str.some(Boolean))
    .map((e) => ({ ...e, obsolete: true, refs: [], extracted: [] }));
  return [...merged, ...gone];
}
