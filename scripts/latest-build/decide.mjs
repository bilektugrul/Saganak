// What may be published as the Latest Build, decided from what GitHub says; nothing here reads or writes anything.

/** Whether a build also has to pass the whole Checks workflow. The settings call it "passed its tests". */
export const NEEDS_CHECKS = true;
const REQUIRED = ["lint", "test (windows-2025)", "test (ubuntu-22.04)", "android-check", "deny"];

/** For each system the workflow that builds it, the files of a development build with what they run on, and the
 * `former` ones that are only deleted. */
export const SYSTEMS = {
  windows: {
    workflow: "windows.yml",
    files: [[/^Saganak-Setup-dev-([0-9a-f]{7,40})\.exe$/, "x86_64"]],
    former: [/^Saganak-dev-[0-9a-f]{7,40}\.msi$/],
  },
  linux: {
    workflow: "linux.yml",
    files: [
      [/^Saganak-dev-([0-9a-f]{7,40})-x86_64\.AppImage$/, "x86_64"],
      [/^Saganak-dev-([0-9a-f]{7,40})-linux-x86_64\.tar\.gz$/, "x86_64"],
    ],
  },
  macos: { workflow: "macos.yml", files: [[/^Saganak-dev-([0-9a-f]{7,40})\.dmg$/, "universal"]] },
  android: { workflow: "android.yml", files: [[/^Saganak-dev-([0-9a-f]{7,40})-arm64-v8a\.apk$/, "arm64-v8a"]] },
};

/** Whether a person started the run here, for this commit. On which branch doesn't matter: the same commit is the same code. */
export const isOurs = (run, { sha, repo }) => run.event === "workflow_dispatch" && run.head_sha === sha && run.head_repository?.full_name === repo;

export const usableRun = (run, where) => isOurs(run, where) && run.conclusion === "success";

const newestFirst = (a, b) => b.run_started_at.localeCompare(a.run_started_at);

/** The runs to take a package from, the best first. */
export const usableRuns = (runs, where) => runs.filter((r) => usableRun(r, where)).sort(newestFirst);

/** The finished Checks runs whose jobs are worth asking for. */
export const finishedChecks = (runs, where) => runs.filter((r) => isOurs(r, where) && r.status === "completed" && r.conclusion !== "cancelled");

/** Whether the newest full run passed, from finished runs with their `jobs`. A run of only some tests skips lint. */
export function checksPassed(runs) {
  const [full] = runs.filter((r) => r.jobs.some((j) => j.name === "lint" && j.conclusion !== "skipped")).sort(newestFirst);
  return full?.conclusion === "success" && REQUIRED.every((name) => full.jobs.some((j) => j.name === name && j.conclusion === "success"));
}

/** The package's files as `{ name, arch }`, or null unless there is exactly one of each kind and all are of `sha`. */
export function filesOf(system, names, sha) {
  const { files } = SYSTEMS[system];
  if (names.length !== files.length) return null;
  const found = files.map(([pattern, arch]) => {
    const name = names.find((n) => pattern.test(n));
    return name && sha.startsWith(pattern.exec(name)[1]) ? { name, arch } : null;
  });
  return found.every(Boolean) ? found : null;
}

/** "publish" or "skip", from the published description, if any, and the names of the files in the release. */
export function decide(published, candidate, assetNames) {
  if (!published || candidate.number > published.number) return "publish";
  const same = candidate.number === published.number && candidate.commit === published.commit;
  return same && published.files.some((f) => !assetNames.includes(f.name)) ? "publish" : "skip";
}

/** The system's packages that neither the new description nor the one before it names. */
export function toDelete(system, assets, next, previous) {
  const kept = new Set([...next.files, ...(previous?.files ?? [])].map((f) => f.name));
  const { files, former = [] } = SYSTEMS[system];
  const ours = [...files.map(([pattern]) => pattern), ...former];
  return assets.filter((a) => !kept.has(a.name) && ours.some((pattern) => pattern.test(a.name)));
}

/** What an interrupted change of the description left to do: "finish" it, "drop" the new one, or nothing ("clean"). */
export function swapState(assets, system) {
  const fresh = assets.find((a) => a.name === `${system}.new.json`);
  if (!fresh) return "clean";
  return fresh.state === "uploaded" && !assets.some((a) => a.name === `${system}.json`) ? "finish" : "drop";
}

/** The SHA-256 digests of the certificates in what `apksigner verify --print-certs` prints. */
export const certificates = (text) => [...text.matchAll(/certificate SHA-256 digest: ([0-9a-f]{64})/g)].map((m) => m[1]).sort();

/** The version in Cargo.toml. */
export const versionIn = (toml) => /^version = "(.+)"/m.exec(toml)?.[1];
