// Looks whether the packages of a commit can become the Latest Build, and publishes them with --publish. Needs only
// Node, git and gh (GH_TOKEN, GH_REPO); without --publish it only reads.
//
//   node scripts/latest-build.mjs <commit, 40 digits> [--publish]
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { NEEDS_CHECKS, SYSTEMS, certificates, checksPassed, decide, filesOf, finishedChecks, usableRuns, versionIn } from "./latest-build/decide.mjs";
import { publish, published, sha256 } from "./latest-build/publish.mjs";

const TAG = "latest-build";
const BRANCH = "master";
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const [sha, ...options] = process.argv.slice(2);
const publishing = options.includes("--publish");
const repo = process.env.GH_REPO;

const run = (program, args, encoding = "utf8") => execFileSync(program, args, { cwd: root, encoding, maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "pipe"] });
const git = (...args) => run("git", args).trim();
const gh = (...args) => run("gh", args);
const api = (path, ...args) => JSON.parse(gh("api", `repos/${repo}/${path}`, ...args));

function say(line) {
  console.log(line);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${line}\n\n`);
}

/** Undefined when GitHub says there is none; any other failure is one. */
function release(tag) {
  try {
    return api(`releases/tags/${tag}`);
  } catch (e) {
    if (String(e.stderr).includes("HTTP 404")) return undefined;
    throw e;
  }
}

function inFolder(work) {
  const folder = mkdtempSync(join(tmpdir(), "latest-build-"));
  try {
    return work(folder);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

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

function runsOf(workflow) {
  return api(`actions/workflows/${workflow}/runs?head_sha=${sha}&per_page=100`).workflow_runs;
}

function testsPassed(where) {
  const runs = finishedChecks(runsOf("checks.yml"), where);
  return checksPassed(runs.map((r) => ({ ...r, jobs: api(`actions/runs/${r.id}/jobs?filter=latest&per_page=100`).jobs })));
}

/** The newest package of the commit for a system: its files' names, what they run on and their contents. */
function packageOf(system, where) {
  for (const { id } of usableRuns(runsOf(SYSTEMS[system].workflow), where)) {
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

function certificatesOf(apk) {
  const tools = join(process.env.ANDROID_HOME, "build-tools");
  const newest = readdirSync(tools).sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1);
  return certificates(run(join(tools, newest, "apksigner"), ["verify", "--print-certs", apk]));
}

/** Android installs an update only over an app signed with the same key. */
function checkSigner(file, finished) {
  const known = finished.assets.find((a) => /-arm64(-v8a)?\.apk$/.test(a.name));
  if (!known) throw new Error(`${finished.tag_name} has no arm64 APK to compare the signer with`);
  inFolder((folder) => {
    gh("release", "download", finished.tag_name, "-p", known.name, "-D", folder);
    writeFileSync(join(folder, file.name), file.data);
    const [ours, theirs] = [file.name, known.name].map((name) => certificatesOf(join(folder, name)));
    if (!ours.length || ours.join() !== theirs.join()) throw new Error(`${file.name} isn't signed like ${known.name}`);
  });
}

function openRelease() {
  const there = release(TAG);
  if (there) return there.id;
  gh("release", "create", TAG, "--prerelease", "--latest=false", "--title", "Latest Build", "--notes-file", join(root, "scripts/latest-build/notes.md"));
  return api(`releases/tags/${TAG}`).id;
}

function handle(system, build, where, finished) {
  const store = storeOf(release(TAG)?.id);
  const now = published(store, system);
  if (decide(now, build, store.assets().map((a) => a.name)) === "skip") return say(`**${system}**: skipped, build ${now.number} is published`);
  const found = packageOf(system, where);
  if (!found) return say(`**${system}**: no package of this commit`);
  if (system === "android") found.files.forEach((f) => checkSigner(f, finished));
  const files = found.files.map(({ name, arch, data }) => ({ name, arch, size: data.length, sha256: sha256(data) }));
  const manifest = { format: 1, ...build, files };
  say(`**${system}**: from run ${found.id}\n\n\`\`\`json\n${JSON.stringify(manifest, null, 2)}\n\`\`\``);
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

  for (const system of Object.keys(SYSTEMS)) {
    try {
      handle(system, build, where, finished);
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
