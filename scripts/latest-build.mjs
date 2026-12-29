// Looks whether the packages of a commit can become the Latest Build, and publishes them with --publish. Needs only
// Node, git and gh (GH_TOKEN, GH_REPO); without --publish it only reads.
//
//   node scripts/latest-build.mjs <commit, 40 digits> [--publish]
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { BRANCH, api, checkSigner, gh, git, inFolder, release, repo, root, runsOf, say, testsPassed } from "./github.mjs";
import { FORMAT, changesOf, numbered, readLog } from "./latest-build/changes.mjs";
import { NEEDS_CHECKS, SYSTEMS, decide, filesOf, usableRuns, versionIn } from "./latest-build/decide.mjs";
import { publish, published, sha256 } from "./latest-build/publish.mjs";

const TAG = "latest-build";
const [sha, ...options] = process.argv.slice(2);
const publishing = options.includes("--publish");

/** The release as `publish` works on it; one that isn't there yet is empty. */
function storeOf(id) {
  return {
    assets: () => (id ? api(`releases/${id}/assets?per_page=100`) : []),
    read: (asset) => gh("api", `repos/${repo}/releases/assets/${asset.id}`, "-H", "Accept: application/octet-stream"),
    upload: (name, data) =>
      inFolder((folder) => {
        writeFileSync(join(folder, name), data);
        gh("release", "upload", TAG, join(folder, name), "--clobber");
      }),
    remove: (asset) => gh("api", "-X", "DELETE", `repos/${repo}/releases/assets/${asset.id}`),
    rename: (asset, name) => gh("api", "-X", "PATCH", `repos/${repo}/releases/assets/${asset.id}`, "-f", `name=${name}`),
  };
}

/** The newest package of the commit for a system: its files' names, what they run on and their contents. */
function packageOf(system, where) {
  for (const { id } of usableRuns(runsOf(SYSTEMS[system].workflow, sha), where)) {
    const { artifacts } = api(`actions/runs/${id}/artifacts?per_page=100`);
    if (!artifacts.some((a) => a.name === system && !a.expired)) continue;
    const found = inFolder((folder) => {
      gh("run", "download", String(id), "-n", system, "-D", folder);
      const files = filesOf(system, readdirSync(folder), sha);
      return files?.map((f) => ({ ...f, data: readFileSync(join(folder, f.name)) }));
    });
    if (found) return { id, files: found };
  }
  return undefined;
}

function openRelease() {
  const there = release(TAG);
  if (there) return there.id;
  gh("release", "create", TAG, "--prerelease", "--latest=false", "--title", "Latest Build", "--notes-file", join(root, "scripts/latest-build/notes.md"));
  return api(`releases/tags/${TAG}`).id;
}

/** What each system's description lists; nothing when it can't be worked out, which holds no build back. */
function changesUntil(build) {
  try {
    const log = git("-c", "core.quotepath=false", "log", "--topo-order", "--name-only", "--no-renames", `--format=${FORMAT}`, build.commit);
    const commits = numbered(readLog(log));
    if (commits[0].number !== build.number) throw new Error(`the history ends at ${commits[0].number}, not at ${build.number}`);
    const released = Number(git("rev-list", "--count", `v${build.version}`));
    return Object.fromEntries(Object.keys(SYSTEMS).map((system) => [system, changesOf(commits, system, released)]));
  } catch (e) {
    say(`The changes can't be listed: ${e.stderr || e.message}`);
    return {};
  }
}

function handle(system, build, changes, where, finished) {
  const store = storeOf(release(TAG)?.id);
  const now = published(store, system);
  if (decide(now, build, store.assets().map((a) => a.name)) === "skip") return say(`**${system}**: skipped, build ${now.number} is published`);
  const found = packageOf(system, where);
  if (!found) return say(`**${system}**: no package of this commit`);
  if (system === "android") {
    inFolder((folder) => {
      const apks = found.files.map((f) => join(folder, f.name));
      found.files.forEach((f, i) => writeFileSync(apks[i], f.data));
      checkSigner(apks, finished);
    });
  }
  const files = found.files.map(({ name, arch, data }) => ({ name, arch, size: data.length, sha256: sha256(data) }));
  const manifest = { format: 1, ...build, ...(changes && { changes }), files };
  const shown = { ...manifest, changes: changes?.list.length };
  say(`**${system}**: from run ${found.id}\n\n\`\`\`json\n${JSON.stringify(shown, null, 2)}\n\`\`\``);
  if (!publishing) return say(`**${system}**: would be published`);
  const done = publish(storeOf(openRelease()), system, manifest, new Map(found.files.map((f) => [f.name, f.data])));
  return say(`**${system}**: ${done === "publish" ? "published" : "skipped, a newer one came first"}`);
}

function main() {
  if (!/^[0-9a-f]{40}$/.test(sha ?? "") || !repo || options.some((o) => o !== "--publish")) {
    throw new Error("Usage: GH_REPO=<owner>/<name> node scripts/latest-build.mjs <commit, 40 digits> [--publish]");
  }
  git("merge-base", "--is-ancestor", sha, `origin/${BRANCH}`);
  const version = versionIn(git("show", `${sha}:Cargo.toml`));
  const build = { version, number: Number(git("rev-list", "--count", sha)), commit: sha };
  say(`Build ${build.number}, ${sha}, after ${version}${publishing ? "" : " (nothing is published)"}`);

  // An app without the channel would install and then never be offered the next build.
  if (!git("show", `${sha}:crates/saganak-domain/src/settings.rs`).includes("enum UpdateChannel")) return say("This commit doesn't have the release channel yet.");
  const finished = release(`v${version}`);
  if (!finished || finished.draft || finished.prerelease) return say(`Version ${version} isn't released yet, so its builds can't be offered.`);
  const where = { sha, repo, branch: BRANCH };
  if (NEEDS_CHECKS && !testsPassed(where)) return say("No full Checks run of this commit has passed.");

  const changes = changesUntil(build);
  for (const system of Object.keys(SYSTEMS)) {
    try {
      handle(system, build, changes[system], where, finished);
    } catch (e) {
      say(`**${system}**: failed: ${e.stderr || e.message}`);
      process.exitCode = 1;
    }
  }
}

try {
  main();
} catch (e) {
  console.error(e.stderr || e.message);
  process.exitCode = 1;
}
