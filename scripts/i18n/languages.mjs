// The language table, i18n/languages.tsv, and what follows from it.
const COLUMNS = ["code", "english", "native", "dir", "parent", "pluralForms", "decimal", "percent", "font", "android", "chrome", "aliases", "hidden"];

export function readLanguages(source) {
  const rows = source.split(/\r?\n/).filter((l) => l && !l.startsWith("#")).map((line) => {
    const cells = line.split("\t");
    if (cells.length !== COLUMNS.length) throw new Error(`languages.tsv: "${cells[0]}" has ${cells.length} columns instead of ${COLUMNS.length}`);
    const l = Object.fromEntries(COLUMNS.map((c, i) => [c, cells[i]]));
    return { ...l, android: l.android === "-" ? [] : l.android.split(","), hidden: l.hidden !== "", plural: readPlural(l.pluralForms) };
  });
  return new Map(rows.map((l) => [l.code, l]));
}

export function readPlural(header) {
  const m = /^nplurals=(\d+); plural=([-n0-9 ()?:|&=!<>%]+);$/.exec(header);
  if (!m) throw new Error(`can't read the plural rule "${header}"`);
  const form = new Function("n", `return Number(${m[2]});`);
  return { forms: Number(m[1]), form };
}

/** Languages the plural data of Node doesn't know, with the categories CLDR gives them. */
const CATEGORIES = { mi: ["one", "other"], quz: ["one", "other"], tt: ["other"] };

/** The CLDR category of each plural form, for Android; throws when the table's rule disagrees with CLDR. */
export function categoriesOf({ code, plural }) {
  const tag = code === "pt" ? "pt-PT" : code;
  if (!Intl.PluralRules.supportedLocalesOf([tag]).length) return CATEGORIES[code] ?? (plural.forms === 1 ? ["other"] : ["one", "other"]);
  const rules = new Intl.PluralRules(tag);
  const categories = [];
  for (let n = 0; n <= 1000; n++) {
    const form = plural.form(n);
    const category = rules.select(n);
    if ((categories[form] ??= category) !== category) throw new Error(`${code}: ${n} is form ${form} in the table but "${category}" in CLDR`);
  }
  if (categories.length !== plural.forms || new Set(categories).size !== plural.forms) throw new Error(`${code}: the table has ${plural.forms} plural forms, CLDR ${new Set(categories).size}`);
  return categories;
}
