// Releases a new version of the extension: writes the version, builds both browsers, has Mozilla sign the Firefox
// build, names the .xpi file, packs the Chromium .zip and adds the .xpi to Firefox's automatic update list
// (updates.json). Usage: node browser/release.mjs 0.1.1
// If signing stays in review and the command times out: download the .xpi from AMO, put it at
// dist/saganak-<version>.xpi and run the script again with --no-sign.
import { execSync } from "node:child_process";
import { readFileSync, writeFileSync, readdirSync, statSync, renameSync, mkdirSync, existsSync, copyFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "./build.mjs";

const REPO = "bilektugrul/Saganak";
const here = dirname(fileURLToPath(import.meta.url));
const distDir = join(here, "dist");
const manifestPath = join(here, "shared", "manifest.json");
const uploadId = join(here, "firefox", ".amo-upload-uuid");
const updatesPath = join(here, "updates.json");

const version = process.argv[2];
const sign = !process.argv.includes("--no-sign");
if (!/^\d+(\.\d+){1,3}$/.test(version ?? "")) {
  console.error("Usage: node browser/release.mjs <version>   (e.g. 0.1.1)");
  process.exit(1);
}
if (sign && (!process.env.WEB_EXT_API_KEY || !process.env.WEB_EXT_API_SECRET)) {
  console.error("Set the WEB_EXT_API_KEY and WEB_EXT_API_SECRET environment variables (AMO API key).");
  process.exit(1);
}

const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const id = JSON.parse(readFileSync(join(here, "firefox", "manifest.json"), "utf8")).browser_specific_settings.gecko.id;
const updates = JSON.parse(readFileSync(updatesPath, "utf8"));
const list = updates.addons[id].updates;
if (list.some((u) => u.version === version)) {
  console.error(`Version ${version} is already released; give a higher version.`);
  process.exit(1);
}

manifest.version = version;
writeFileSync(manifestPath, JSON.stringify(manifest, null, 2) + "\n");

mkdirSync(distDir, { recursive: true });
const extDir = build("firefox");
build("chromium", { zip: true });
const zipName = `saganak-chromium-${version}.zip`;
const name = `saganak-${version}.xpi`;
if (sign) {
  if (existsSync(uploadId)) copyFileSync(uploadId, join(extDir, ".amo-upload-uuid"));
  const started = Date.now();
  try {
    execSync(`npx --yes web-ext sign --channel unlisted --artifacts-dir "${distDir}"`, { cwd: extDir, stdio: "inherit" });
  } finally {
    if (existsSync(join(extDir, ".amo-upload-uuid"))) copyFileSync(join(extDir, ".amo-upload-uuid"), uploadId);
  }
  const signed = readdirSync(distDir)
    .filter((f) => f.endsWith(".xpi"))
    .map((f) => ({ f, t: statSync(join(distDir, f)).mtimeMs }))
    .filter((x) => x.t >= started - 1000)
    .sort((a, b) => b.t - a.t)[0];
  if (!signed) {
    console.error("Signed .xpi not found. Download it from AMO, put it at dist/" + name + " and run again with --no-sign.");
    process.exit(1);
  }
  renameSync(join(distDir, signed.f), join(distDir, name));
} else if (!existsSync(join(distDir, name))) {
  console.error(`dist/${name} not found.`);
  process.exit(1);
}

const tag = `ext-v${version}`;
list.push({ version, update_link: `https://github.com/${REPO}/releases/download/${tag}/${name}` });
writeFileSync(updatesPath, JSON.stringify(updates, null, 2) + "\n");

console.log(`
${name} ready: ${join(distDir, name)}

To publish:
  1. Create a GitHub release tagged ${tag} and attach ${name} and ${zipName}:
     https://github.com/${REPO}/releases/new?tag=${tag}
     (with gh: gh release create ${tag} "${join(distDir, name)}" "${join(distDir, zipName)}" --title "Extension ${version}")
  2. Commit and push the shared/manifest.json and updates.json changes.
Firefox finds the update within a day; to try it right away use about:addons → gear → "Check for Updates".
`);
