// What the scripts that publish on GitHub share. Needs git and gh (GH_TOKEN, GH_REPO).
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { certificates, checksPassed, finishedChecks } from "./latest-build/decide.mjs";

export const BRANCH = "master";
export const root = join(dirname(fileURLToPath(import.meta.url)), "..");
export const repo = process.env.GH_REPO;

const run = (program, args) => execFileSync(program, args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "pipe"] });
export const git = (...args) => run("git", args).trim();
export const gh = (...args) => run("gh", args);
export const api = (path, ...args) => JSON.parse(gh("api", `repos/${repo}/${path}`, ...args));

export function say(line) {
  console.log(line);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${line}\n\n`);
}

/** Undefined when GitHub says there is none; any other failure is one. */
export function maybe(path) {
  try {
    return api(path);
  } catch (e) {
    if (String(e.stderr).includes("HTTP 404")) return undefined;
    throw e;
  }
}

/** The published release of a tag. */
export const release = (tag) => maybe(`releases/tags/${tag}`);

export function inFolder(work) {
  const folder = mkdtempSync(join(tmpdir(), "saganak-"));
  try {
    return work(folder);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

export const runsOf = (workflow, sha) => api(`actions/workflows/${workflow}/runs?head_sha=${sha}&per_page=100`).workflow_runs;

export function testsPassed(where) {
  const runs = finishedChecks(runsOf("checks.yml", where.sha), where);
  return checksPassed(runs.map((r) => ({ ...r, jobs: api(`actions/runs/${r.id}/jobs?filter=latest&per_page=100`).jobs })));
}

function certificatesOf(apk) {
  const tools = join(process.env.ANDROID_HOME, "build-tools");
  const newest = readdirSync(tools).sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1);
  return certificates(run(join(tools, newest, "apksigner"), ["verify", "--print-certs", apk]));
}

/** Android installs an update only over an app signed with the same key. `apks` are paths. */
export function checkSigner(apks, finished) {
  const known = finished.assets.find((a) => /-arm64(-v8a)?\.apk$/.test(a.name));
  if (!known) throw new Error(`${finished.tag_name} has no arm64 APK to compare the signer with`);
  inFolder((folder) => {
    gh("release", "download", finished.tag_name, "-p", known.name, "-D", folder);
    const theirs = certificatesOf(join(folder, known.name));
    for (const apk of apks) {
      const ours = certificatesOf(apk);
      if (!ours.length || ours.join() !== theirs.join()) throw new Error(`${apk} isn't signed like ${known.name} of ${finished.tag_name}`);
    }
  });
}
