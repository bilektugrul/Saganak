// Publishes a version from the draft release that holds its notes: waits for the packages and the Checks of a commit,
// puts the files into the draft and opens it. Needs only Node, git and gh (GH_TOKEN, GH_REPO).
//
//   node scripts/release.mjs <commit, 40 digits>             only looks whether everything is there
//   node scripts/release.mjs <commit, 40 digits> --publish
//   node scripts/release.mjs <commit, 40 digits> --macos     adds the disk image to the published release
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { BRANCH, api, checkSigner, gh, git, inFolder, maybe, release, repo, runsOf, say, testsPassed } from "./github.mjs";
import { finishedChecks, versionIn } from "./latest-build/decide.mjs";
import { sha256 } from "./latest-build/publish.mjs";
import { MACOS, PACKAGES, compare, draftOf, isThere, isWhole, progress } from "./release/rules.mjs";

const [sha, mode = "--look", ...rest] = process.argv.slice(2);

/** Asks every minute until `look` gives something; an outage of GitHub of up to ten minutes is waited out. */
async function until(look) {
  for (let failed = 0; ; await sleep(60_000)) {
    try {
      const found = look();
      if (found) return found;
      failed = 0;
    } catch (e) {
      failed += 1;
      if (e.stderr === undefined || failed === 10) throw e;
    }
  }
}

/** The run whose artifacts are complete; undefined while one is still going on. */
function runWith({ workflow, artifacts }, where) {
  const { done, open } = progress(runsOf(workflow, sha), where);
  for (const { id } of done) {
    const there = api(`actions/runs/${id}/artifacts?per_page=100`).artifacts.filter((a) => !a.expired).map((a) => a.name);
    if (artifacts.every((name) => there.includes(name))) return id;
  }
  if (!open) throw new Error(`${workflow} has no run of this commit that passed and holds ${artifacts.join(", ")}`);
  return undefined;
}

function checked(where) {
  if (testsPassed(where)) return true;
  const runs = runsOf("checks.yml", sha);
  if (!progress(runs, where).open) throw new Error(`No full Checks run of this commit has passed (${finishedChecks(runs, where).length} finished)`);
  return false;
}

/** Downloads a package into the folder and returns its files as `{ name, path, size, sha256 }`. */
function download(id, { artifacts, files }, version, folder) {
  gh("run", "download", String(id), ...artifacts.flatMap((name) => ["-n", name]), "-D", folder);
  const found = readdirSync(folder, { recursive: true, withFileTypes: true }).filter((e) => e.isFile());
  const names = found.map((e) => e.name);
  const wanted = files(version);
  if (!isWhole(names, wanted)) {
    const { missing, extra } = compare(names, wanted);
    throw new Error(`Run ${id} has other files: missing [${missing.join(", ")}], extra [${extra.join(", ")}]`);
  }
  return found.map((e) => {
    const path = join(e.parentPath, e.name);
    return { name: e.name, path, size: statSync(path).size, sha256: sha256(readFileSync(path)) };
  });
}

const assetsOf = (id) => api(`releases/${id}/assets?per_page=100`);

function upload(id, tag, files) {
  for (const f of files) {
    if (isThere(assetsOf(id), f)) continue;
    gh("release", "upload", tag, f.path, "--clobber");
  }
  const assets = assetsOf(id);
  const wrong = files.filter((f) => !isThere(assets, f));
  if (wrong.length) throw new Error(`not whole on GitHub: ${wrong.map((f) => f.name).join(", ")}`);
}

function open(draft, tag, files) {
  const { extra } = compare(assetsOf(draft.id).map((a) => a.name), files.map((f) => f.name));
  if (extra.length) throw new Error(`The draft holds files that don't belong there: ${extra.join(", ")}`);
  upload(draft.id, tag, files);
  say(`The draft of ${tag} holds all ${files.length} files`);
  gh("api", "-X", "PATCH", `repos/${repo}/releases/${draft.id}`, "-f", `target_commitish=${sha}`, "-F", "draft=false", "-f", "make_latest=true");
}

/** The draft to publish, or an error while nothing has been waited for yet. */
function readyDraft(tag) {
  if (release(tag)) throw new Error(`${tag} is already published`);
  const at = maybe(`git/ref/tags/${tag}`)?.object.sha;
  if (at && at !== sha) throw new Error(`The tag ${tag} is already at ${at}`);
  return draftOf(api("releases?per_page=50"), tag);
}

async function packages(version, where) {
  const tag = `v${version}`;
  const publishing = mode === "--publish";
  if (publishing) readyDraft(tag);
  await until(() => checked(where));
  say("Checks passed");
  const ids = [];
  for (const [system, wanted] of Object.entries(PACKAGES)) {
    ids.push([wanted, await until(() => runWith(wanted, where))]);
    say(`${system}: run ${ids.at(-1)[1]}`);
  }
  inFolder((folder) => {
    const files = ids.flatMap(([wanted, id]) => download(id, wanted, version, join(folder, String(id))));
    checkSigner(files.filter((f) => f.name.endsWith(".apk")).map((f) => f.path), api("releases/latest"));
    say(files.map((f) => `- ${f.name}, ${f.size} bytes, ${f.sha256}`).join("\n"));
    if (publishing) open(readyDraft(tag), tag, files);
  });
  if (!publishing) return say(`${tag} could be published`);
  const { html_url: page } = await until(() => release(tag));
  const at = await until(() => maybe(`git/ref/tags/${tag}`)?.object.sha);
  if (at !== sha) throw new Error(`${tag} is published, but its tag is at ${at}`);
  return say(`Published ${page}`);
}

async function macos(version, where) {
  const tag = `v${version}`;
  const there = release(tag);
  if (!there || api(`git/ref/tags/${tag}`).object.sha !== sha) throw new Error(`${tag} isn't published from this commit`);
  const id = await until(() => runWith(MACOS, where));
  inFolder((folder) => upload(there.id, tag, download(id, MACOS, version, join(folder, String(id)))));
  say(`Added the disk image to ${tag}`);
}

async function main() {
  if (!/^[0-9a-f]{40}$/.test(sha ?? "") || !repo || rest.length || !["--look", "--publish", "--macos"].includes(mode)) {
    throw new Error("Usage: GH_REPO=<owner>/<name> node scripts/release.mjs <commit, 40 digits> [--publish | --macos]");
  }
  git("merge-base", "--is-ancestor", sha, `origin/${BRANCH}`);
  const version = versionIn(git("show", `${sha}:Cargo.toml`));
  const where = { sha, repo, branch: BRANCH };
  say(`The countries of IP addresses are of ${git("show", `${sha}:crates/saganak-net/data/countries.bin`).slice(0, 7)}`);
  await (mode === "--macos" ? macos(version, where) : packages(version, where));
}

main().catch((e) => {
  console.error(e.stderr || e.message);
  process.exitCode = 1;
});
