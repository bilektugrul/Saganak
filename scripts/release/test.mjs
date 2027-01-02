// Tests of the rules for a release, run with Node alone: node scripts/release/test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { MACOS, PACKAGES, compare, draftOf, isThere, isWhole, progress } from "./rules.mjs";

const where = { sha: "94ae9eb4b674b177421def06219d6b7a133cda39", repo: "bilektugrul/Saganak" };
const run = (changes) => ({
  id: 1,
  event: "workflow_dispatch",
  status: "completed",
  conclusion: "success",
  head_branch: "master",
  head_sha: where.sha,
  head_repository: { full_name: where.repo },
  run_started_at: "2026-12-29T07:40:00Z",
  ...changes,
});

// The files of a version
const names = Object.values(PACKAGES).flatMap((p) => p.files("0.9.0"));
assert.deepEqual(names.toSorted(), [
  "Saganak-0.9.0-aarch64.AppImage",
  "Saganak-0.9.0-arm64-v8a.apk",
  "Saganak-0.9.0-armeabi-v7a.apk",
  "Saganak-0.9.0-armv7.AppImage",
  "Saganak-0.9.0-i686.AppImage",
  "Saganak-0.9.0-linux-aarch64.tar.gz",
  "Saganak-0.9.0-linux-armv7.tar.gz",
  "Saganak-0.9.0-linux-i686.tar.gz",
  "Saganak-0.9.0-linux-x86_64.tar.gz",
  "Saganak-0.9.0-x86_64.AppImage",
  "Saganak-0.9.0-x86_64.apk",
  "Saganak-0.9.0.apk",
  "Saganak-Setup-0.9.0-arm64.exe",
  "Saganak-Setup-0.9.0-x86.exe",
  "Saganak-Setup-0.9.0-x86_64.exe",
].toSorted());
assert.deepEqual(MACOS.files("0.9.0"), ["Saganak-0.9.0.dmg"]);
for (const { workflow } of [...Object.values(PACKAGES), MACOS]) readFileSync(new URL(`../../.github/workflows/${workflow}`, import.meta.url));

assert.deepEqual(PACKAGES.Windows.files("0.10.0").filter((n) => n.endsWith(".msi")), ["Saganak-0.10.0-x86_64.msi", "Saganak-0.10.0-arm64.msi", "Saganak-0.10.0-x86.msi"]);
assert.equal(PACKAGES.Windows.files("0.10.1").some((n) => n.endsWith(".msi")), false);

const wanted = PACKAGES.Windows.files("0.9.0");
assert.equal(isWhole(wanted.toReversed(), wanted), true);
assert.equal(isWhole(wanted.slice(1), wanted), false);
assert.equal(isWhole([...wanted, wanted[0]], wanted), false, "a file twice");
assert.equal(isWhole([...wanted.slice(1), "Saganak-Setup-dev-94ae9eb.exe"], wanted), false, "a development build");
assert.deepEqual(compare([wanted[0], wanted[1], "x"], wanted), { missing: wanted.slice(2), extra: ["x"] });

// Runs
assert.deepEqual(progress([], where), { done: [], open: false });
assert.deepEqual(progress([run()], where), { done: [run()], open: false });
assert.equal(progress([run({ status: "in_progress", conclusion: null })], where).open, true);
assert.equal(progress([run({ status: "queued", conclusion: null })], where).open, true);
assert.deepEqual(progress([run({ conclusion: "failure" })], where), { done: [], open: false });
assert.equal(progress([run({ status: "in_progress", conclusion: null, event: "release" })], where).open, false, "another kind of run");
assert.equal(progress([run({ status: "in_progress", conclusion: null, head_sha: "0".repeat(40) })], where).open, false);

// Files on GitHub
const file = { name: "a.exe", size: 3, sha256: "ab" };
const asset = { name: "a.exe", size: 3, state: "uploaded", digest: "sha256:ab" };
assert.equal(isThere([asset], file), true);
for (const changes of [{ name: "b.exe" }, { size: 2 }, { state: "starter" }, { digest: "sha256:cd" }, { digest: null }]) {
  assert.equal(isThere([{ ...asset, ...changes }], file), false, JSON.stringify(changes));
}

// The draft
const draft = { id: 7, draft: true, tag_name: "v0.10.0", body: "Notes" };
const others = [{ ...draft, id: 1, draft: false }, { ...draft, id: 2, tag_name: "v0.9.0" }];
assert.equal(draftOf([...others, draft], "v0.10.0").id, 7);
assert.throws(() => draftOf(others, "v0.10.0"), /^Error: 0 drafts/);
assert.throws(() => draftOf([draft, { ...draft, id: 8 }], "v0.10.0"), /^Error: 2 drafts/);
assert.throws(() => draftOf([{ ...draft, body: " \n" }], "v0.10.0"), /no notes/);
assert.throws(() => draftOf([{ ...draft, body: null }], "v0.10.0"), /no notes/);

console.log("release tests passed");
