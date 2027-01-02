// What makes a release whole, decided from what GitHub says; nothing here reads or writes anything.
import { isOurs, usableRuns } from "../latest-build/decide.mjs";

const each = (names, file) => (version) => names.map((n) => file(version, n));

/** The last version with an MSI too: 0.9.0 updates itself only with one. */
const LAST_MSI = "0.10.0";
const WINDOWS = ["x86_64", "arm64", "x86"];

/** The packages a release waits for: the workflow, its artifacts and the files in them together. */
export const PACKAGES = {
  Windows: {
    workflow: "windows.yml",
    artifacts: ["windows", "windows-arm64", "windows-x86"],
    files: (v) => [
      ...WINDOWS.map((arch) => `Saganak-Setup-${v}-${arch}.exe`),
      ...(v === LAST_MSI ? WINDOWS.map((arch) => `Saganak-${v}-${arch}.msi`) : []),
    ],
  },
  Linux: {
    workflow: "linux.yml",
    artifacts: ["linux", "linux-aarch64", "linux-i686", "linux-armv7"],
    files: each(["x86_64", "aarch64", "i686", "armv7"].flatMap((a) => [`${a}.AppImage`, `linux-${a}.tar.gz`]), (v, end) => `Saganak-${v}-${end}`),
  },
  Android: {
    workflow: "android.yml",
    artifacts: ["android"],
    files: each(["", "-arm64-v8a", "-armeabi-v7a", "-x86_64"], (v, abi) => `Saganak-${v}${abi}.apk`),
  },
};

/** Its machines can take hours to come, so it is added to the release later. */
export const MACOS = { workflow: "macos.yml", artifacts: ["macos"], files: each([""], (v) => `Saganak-${v}.dmg`) };

/** The runs that passed, the best first, and whether one that could still pass is going on. */
export const progress = (runs, where) => ({
  done: usableRuns(runs, where),
  open: runs.some((r) => isOurs(r, where) && r.status !== "completed"),
});

/** What is missing from the names and what doesn't belong there; both are empty for a whole package. */
export function compare(names, wanted) {
  return { missing: wanted.filter((n) => !names.includes(n)), extra: names.filter((n) => !wanted.includes(n)) };
}

export const isWhole = (names, wanted) => names.length === wanted.length && Object.values(compare(names, wanted)).every((l) => !l.length);

/** Whether GitHub holds the file whole; `file` is `{ name, size, sha256 }`. */
export const isThere = (assets, file) =>
  assets.some((a) => a.name === file.name && a.state === "uploaded" && a.size === file.size && a.digest === `sha256:${file.sha256}`);

/** The draft with the notes of a version. */
export function draftOf(releases, tag) {
  const drafts = releases.filter((r) => r.draft && r.tag_name === tag);
  if (drafts.length !== 1) throw new Error(`${drafts.length} drafts are tagged ${tag}; write the notes in exactly one`);
  if (!drafts[0].body?.trim()) throw new Error(`The draft of ${tag} has no notes`);
  return drafts[0];
}
