// Builds the extension for one browser from shared/ and that browser's folder into dist/<browser>, and with --zip
// also packs dist/saganak-<browser>-<version>.zip.
// Usage: node browser/build.mjs <firefox|chromium|all> [--zip]
import { cpSync, readFileSync, writeFileSync, rmSync, mkdirSync, readdirSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const shared = join(here, "shared");
const SKIP = new Set(["manifest.json", "README.md", ".amo-upload-uuid", "test"]);

const read = (file) => JSON.parse(readFileSync(file, "utf8"));
// Windows' own bsdtar writes zip files with / in entry names; a GNU tar earlier on PATH (Git Bash) can't make zips.
const tar = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "bsdtar";

const chromium = {
  manifest(m) {
    m.permissions = m.permissions.map((p) => (p === "menus" ? "contextMenus" : p));
    m.content_scripts = m.content_scripts.map((c) => (c.world === "MAIN" ? c : { ...c, js: ["shim.js", ...c.js] }));
    return m;
  },
  pages(out) {
    for (const page of ["popup.html", "options.html"]) {
      const file = join(out, page);
      const html = readFileSync(file, "utf8");
      writeFileSync(file, html.replace('<script src="common.js"></script>', '<script src="shim.js"></script>\n  <script src="common.js"></script>'));
    }
  },
};

const BROWSERS = { firefox: {}, chromium };

export function build(name, { zip = false } = {}) {
  const browser = BROWSERS[name];
  const own = join(here, name);
  const out = join(here, "dist", name);
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  for (const dir of [shared, own]) {
    for (const entry of readdirSync(dir)) {
      if (!SKIP.has(entry)) cpSync(join(dir, entry), join(out, entry), { recursive: true });
    }
  }
  let manifest = { ...read(join(shared, "manifest.json")), ...read(join(own, "manifest.json")) };
  if (browser.manifest) manifest = browser.manifest(manifest);
  writeFileSync(join(out, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
  browser.pages?.(out);

  if (zip) {
    const file = join(here, "dist", `saganak-${name}-${manifest.version}.zip`);
    rmSync(file, { force: true });
    execFileSync(tar, ["-a", "-cf", file, ...readdirSync(out)], { cwd: out, stdio: "inherit" });
    console.log(file);
  }
  console.log(`Built ${out} (version ${manifest.version})`);
  return out;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const target = process.argv[2];
  const names = target === "all" ? Object.keys(BROWSERS) : [target];
  if (!names.every((n) => n in BROWSERS)) {
    console.error("Usage: node browser/build.mjs <firefox|chromium|all> [--zip]");
    process.exit(1);
  }
  for (const n of names) build(n, { zip: process.argv.includes("--zip") });
}
