// Tests of the rules for the Latest Build, run with Node alone: node scripts/latest-build/test.mjs
import assert from "node:assert/strict";
import { SYSTEMS, certificates, checksPassed, decide, filesOf, finishedChecks, swapState, toDelete, usableRun, usableRuns, versionIn } from "./decide.mjs";
import { publish, published, sha256 } from "./publish.mjs";

const sha = "d55df5d0123456789abcdef0123456789abcdef0";
const where = { sha, repo: "bilektugrul/Saganak", branch: "master" };
const run = (changes) => ({
  id: 1,
  event: "workflow_dispatch",
  status: "completed",
  conclusion: "success",
  head_branch: "master",
  head_sha: sha,
  head_repository: { full_name: where.repo },
  run_started_at: "2026-12-28T13:10:48Z",
  ...changes,
});

// Checks: a run of some tests looks green too, but skips the other jobs.
const jobs = (changes = {}) =>
  Object.entries({ lint: "success", "test (windows-2025)": "success", "test (ubuntu-22.04)": "success", "android-check": "success", deny: "success", size: "skipped", ...changes })
    .filter(([, conclusion]) => conclusion)
    .map(([name, conclusion]) => ({ name, conclusion }));
const partial = run({ run_started_at: "2026-12-28T13:26:42Z", jobs: jobs({ lint: "skipped", "android-check": "skipped", deny: "skipped" }) });
const full = run({ jobs: jobs() });
const redLint = run({ run_started_at: "2026-12-28T15:00:00Z", conclusion: "failure", jobs: jobs({ lint: "failure" }) });
assert.equal(checksPassed([partial, full]), true, "a partial run after the full one");
assert.equal(checksPassed([partial]), false, "only a partial run");
assert.equal(checksPassed([]), false);
assert.equal(checksPassed([full, redLint]), false, "a newer full run failed at lint");
assert.equal(checksPassed([run({ jobs: jobs({ "android-check": undefined }) })]), false, "a job is missing");
const checks = [run({ id: 1 }), run({ id: 2, conclusion: "cancelled" }), run({ id: 3, status: "in_progress", conclusion: null }), run({ id: 4, conclusion: "failure" }), run({ id: 5, event: "pull_request" })];
assert.deepEqual(finishedChecks(checks, where).map((r) => r.id), [1, 4]);

// Runs with a package
assert.equal(usableRun(run(), where), true);
for (const changes of [
  { event: "release" },
  { head_branch: "other" },
  { head_repository: { full_name: "someone/Saganak" } },
  { head_repository: null },
  { head_sha: "0".repeat(40) },
  { conclusion: "failure" },
]) assert.equal(usableRun(run(changes), where), false, JSON.stringify(changes));
assert.deepEqual(usableRuns([run({ id: 1 }), run({ id: 2, run_started_at: "2026-12-29T00:00:00Z" })], where).map((r) => r.id), [2, 1]);

// Files
const linux = ["Saganak-dev-d55df5d-linux-x86_64.tar.gz", "Saganak-dev-d55df5d-x86_64.AppImage"];
assert.deepEqual(filesOf("windows", ["Saganak-dev-d55df5d0.msi"], sha), [{ name: "Saganak-dev-d55df5d0.msi", arch: "x86_64" }]);
assert.deepEqual(filesOf("linux", linux, sha).map((f) => f.name), linux.toReversed());
assert.deepEqual(filesOf("macos", ["Saganak-dev-d55df5d.dmg"], sha), [{ name: "Saganak-dev-d55df5d.dmg", arch: "universal" }]);
assert.deepEqual(filesOf("android", ["Saganak-dev-d55df5d-arm64-v8a.apk"], sha), [{ name: "Saganak-dev-d55df5d-arm64-v8a.apk", arch: "arm64-v8a" }]);
for (const [system, names] of [
  ["windows", []],
  ["windows", ["Saganak-0.9.0.msi"]],
  ["windows", ["Saganak-dev-d55df5d-dirty.msi"]],
  ["windows", ["Saganak-dev-1234567.msi"]],
  ["windows", ["../Saganak-dev-d55df5d.msi"]],
  ["windows", ["Saganak-dev-d55df5d.msi", "Saganak-dev-d55df5d0.msi"]],
  ["linux", [linux[1]]],
  ["linux", [linux[1], linux[1]]],
  ["android", ["Saganak-dev-d55df5d-arm64.apk"]],
]) assert.equal(filesOf(system, names, sha), null, `${system}: ${names}`);

// Which build is newer
const build = (number, commit = sha) => ({ format: 1, version: "0.8.0", number, commit, files: [{ name: `Saganak-dev-${commit.slice(0, 7)}.msi` }] });
const other = "0123456789".repeat(4);
assert.equal(decide(undefined, build(5), []), "publish");
assert.equal(decide(build(5, other), build(6), []), "publish");
assert.equal(decide(build(6, other), build(5), []), "skip", "an old run that ended late");
assert.equal(decide(build(5, other), build(5), []), "skip", "the same number of another commit");
assert.equal(decide(build(5), build(5), ["Saganak-dev-d55df5d.msi"]), "skip");
assert.equal(decide(build(5), build(5), []), "publish", "its file is gone");

// What is deleted, and an interrupted change of the description
const assets = ["Saganak-dev-1111111.msi", "Saganak-dev-0123456.msi", "Saganak-dev-d55df5d.msi", "Saganak-dev-1111111.dmg", "Saganak-0.8.0.msi", "windows.json", "readme.txt"].map((name) => ({ name }));
assert.deepEqual(toDelete("windows", assets, build(6), build(5, other)).map((a) => a.name), ["Saganak-dev-1111111.msi"]);
assert.deepEqual(toDelete("windows", assets, build(6), undefined).map((a) => a.name), ["Saganak-dev-1111111.msi", "Saganak-dev-0123456.msi"]);
const [json, fresh] = ["windows.json", "windows.new.json"].map((name) => ({ name, state: "uploaded" }));
assert.equal(swapState([json], "windows"), "clean");
assert.equal(swapState([fresh], "windows"), "finish");
assert.equal(swapState([json, fresh], "windows"), "drop");
assert.equal(swapState([{ ...fresh, state: "starter" }], "windows"), "drop");
assert.equal(swapState([fresh], "linux"), "clean");

// Texts
const [a, b] = ["ab".repeat(32), "01".repeat(32)];
assert.deepEqual(certificates(`Signer #1 certificate DN: CN=x\nSigner #1 certificate SHA-256 digest: ${a}\nSigner #1 certificate SHA-1 digest: 00\nSigner #2 certificate SHA-256 digest: ${b}\n`), [b, a]);
assert.deepEqual(certificates("DOES NOT VERIFY"), []);
assert.equal(versionIn('[workspace.package]\r\nversion = "0.8.0"\r\nedition = "2024"\r\n[dependencies]\r\ntokio = { version = "1" }\r\n'), "0.8.0");

/** A release in memory; the change number `failAt` is refused, as when the run is stopped there. */
function memory() {
  let next = 1;
  let changes = 0;
  const kept = [];
  const store = {
    failAt: 0,
    changes: () => changes,
    names: () => kept.map((x) => x.name).sort(),
    assets: () => kept.map(({ data, ...x }) => x),
    read: (asset) => kept.find((x) => x.id === asset.id).data.toString(),
    upload: (name, data) => {
      change();
      const at = kept.findIndex((x) => x.name === name);
      if (at >= 0) kept.splice(at, 1);
      kept.push({ id: next++, name, state: "uploaded", size: data.length, digest: `sha256:${sha256(data)}`, data });
    },
    remove: (asset) => {
      change();
      kept.splice(kept.findIndex((x) => x.id === asset.id), 1);
    },
    rename: (asset, name) => {
      change();
      assert.ok(!kept.some((x) => x.name === name), `${name} is already there`);
      kept.find((x) => x.id === asset.id).name = name;
    },
    spoil: (name) => (kept.find((x) => x.name === name).state = "starter"),
  };
  const change = () => {
    changes += 1;
    if (changes === store.failAt) throw new Error("stopped");
  };
  return store;
}

const commits = ["1", "2", "3"].map((c) => c.repeat(40));
function packaged(i) {
  const data = new Map(SYSTEMS.linux.files.map((_, k) => [k ? `Saganak-dev-${commits[i].slice(0, 7)}-linux-x86_64.tar.gz` : `Saganak-dev-${commits[i].slice(0, 7)}-x86_64.AppImage`, Buffer.from(`${i}/${k}`)]));
  const files = [...data].map(([name, d]) => ({ name, arch: "x86_64", size: d.length, sha256: sha256(d) }));
  return [{ format: 1, version: "0.8.0", number: 10 + i, commit: commits[i], files }, data];
}
const put = (store, i) => publish(store, "linux", ...packaged(i));
const namesOf = (...builds) => ["linux.json", ...builds.flatMap((i) => packaged(i)[0].files.map((f) => f.name))].sort();

const store = memory();
assert.equal(put(store, 0), "publish");
assert.deepEqual(store.names(), namesOf(0));
assert.deepEqual(published(store, "linux"), packaged(0)[0]);
const before = store.changes();
assert.equal(put(store, 0), "skip");
assert.equal(store.changes(), before, "the same build again changes nothing");
store.upload("Saganak-dev-1111111.msi", Buffer.from("x"));
assert.equal(put(store, 1), "publish");
assert.equal(put(store, 2), "publish");
assert.equal(put(store, 1), "skip");
assert.deepEqual(store.names(), [...namesOf(1, 2), "Saganak-dev-1111111.msi"].sort(), "the build before stays, and other systems' files");

// Stopped at every change in turn: what is described is there, and the next try completes it.
const steps = (() => {
  const s = memory();
  put(s, 0);
  const from = s.changes();
  put(s, 1);
  put(s, 2);
  return [from, s.changes()];
})();
for (let at = steps[0] + 1; at <= steps[1]; at++) {
  const s = memory();
  put(s, 0);
  s.failAt = at;
  assert.throws(() => [put(s, 1), put(s, 2)], /stopped/, `change ${at}`);
  const now = published(s, "linux");
  if (now) for (const f of now.files) assert.ok(s.names().includes(f.name), `change ${at}: ${f.name} is described but gone`);
  else assert.equal(swapState(s.assets(), "linux"), "finish", `change ${at}: no description`);
  put(s, 2);
  assert.equal(published(s, "linux").number, 12, `change ${at}`);
  assert.ok(!s.names().includes("linux.new.json"), `change ${at}`);
}

// A file GitHub didn't take whole leaves the description alone.
const broken = memory();
put(broken, 0);
const upload = broken.upload;
broken.upload = (name, data) => {
  upload(name, data);
  broken.spoil(name);
};
assert.throws(() => put(broken, 1), /not whole on GitHub/);
assert.equal(published(broken, "linux").number, 10);

console.log("latest build tests passed");
