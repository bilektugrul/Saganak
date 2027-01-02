// Which commits the description of a Latest Build lists as its changes. Nothing here reads or writes anything.
const LIMIT = 200;

/** For `git log --topo-order --name-only --no-renames`; `readLog` reads what it prints. */
export const FORMAT = "%x1e%H%x1f%P%x1f%s";
export const readLog = (text) =>
  text.split("\x1e").slice(1).map((part) => {
    const [head, ...files] = part.split("\n");
    const [sha, parents, title] = head.split("\x1f");
    return { sha, parents: parents.split(" ").filter(Boolean), title, files: files.filter(Boolean) };
  });

/** Gives every commit the number of the first build of the branch that has it, so `number > n` is what build `n` lacks. */
export function numbered(commits) {
  const bySha = new Map(commits.map((c) => [c.sha, c]));
  const line = [];
  for (let c = commits[0]; c; c = bySha.get(c.parents[0])) line.push(c);
  const numbers = new Map();
  for (const tip of line.reverse()) {
    const fresh = [];
    const open = [tip.sha];
    while (open.length) {
      const sha = open.pop();
      if (numbers.has(sha)) continue;
      numbers.set(sha, 0);
      fresh.push(sha);
      open.push(...bySha.get(sha).parents);
    }
    const number = numbers.size;
    for (const sha of fresh) numbers.set(sha, number);
  }
  return commits.map((c) => ({ ...c, number: numbers.get(c.sha) })).sort((a, b) => b.number - a.number);
}

const NOWHERE = [
  /^(\.github|\.config|\.cargo|scripts|browser|docs)\//, /\.md$/, /^LICENSE$/, /(^|\/)\.git[^/]*$/,
  /^(deny|clippy|rustfmt|rust-toolchain)\.toml$/, /(^|\/)(tests|benches|examples)\//, /(^|\/)tests\.rs$/, /_test\.rs$/,
  /^crates\/saganak-desktop\/src\/snapshot\//, /^crates\/saganak-(testkit|tempdir)\//,
];
const PHONE = [/^android\//, /^crates\/saganak-ffi\//];
const ELSEWHERE = {
  windows: [...PHONE, /^crates\/saganak-desktop\/src\/unix\//],
  linux: [...PHONE, /^crates\/saganak-desktop\/src\/win\//],
  macos: [...PHONE, /^crates\/saganak-desktop\/src\/win\//],
  android: [/^crates\/saganak-(desktop|nmhost)\//],
};
/** Changed along with other work; they count only in a commit that has nothing else. */
const BESIDE = [/^i18n\//, /(^|\/)Cargo\.toml$/, /^Cargo\.lock$/, /(^|\/)third-party(-licenses)?\.json$/, /\/values[^/]*\/strings\.xml$/];
const any = (rules, file) => rules.some((r) => r.test(file));

export function isListed({ title, files }, system) {
  if (/^(chore: )?bump version to /i.test(title)) return false;
  const here = files.filter((f) => !any(NOWHERE, f) && !any(ELSEWHERE[system], f));
  return here.some((f) => !any(BESIDE, f)) || (here.length > 0 && files.every((f) => any(BESIDE, f)));
}

/** The description's `changes`: complete for every commit with a number above `since`. */
export function changesOf(commits, system, released, limit = LIMIT) {
  const listed = commits.filter((c) => isListed(c, system));
  return { since: listed[limit]?.number ?? 0, released, list: listed.slice(0, limit).map(({ number, title }) => ({ number, title })) };
}
