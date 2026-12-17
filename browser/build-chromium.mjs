// Builds the Chrome / Edge / Brave extension from the Firefox one into dist/chromium (load it unpacked from
// there), and with --zip also packs dist/saganak-chromium-<version>.zip. Usage: node browser/build-chromium.mjs
import { cpSync, readFileSync, writeFileSync, rmSync, mkdirSync, readdirSync } from "node:fs";
import { execSync } from "node:child_process";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const source = join(here, "firefox");
const extra = join(here, "chromium");
const out = join(here, "dist", "chromium");
const skip = new Set(["manifest.json", "README.md", ".amo-upload-uuid", "test"]);

// The public half of the key fixes the extension id (lpefabigiejpgoddmmbkjodonbkplnnb) that the app allows.
const KEY =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAqMd3G/rAehDzW/JZHkhluMJWGDJ/2/5iyoWYRwg5Nhqdi+na2Fy3rymRCXv+nI3+0kvDe/iNxEgCm+f5Xgm30Z/lcLc92XIe9NPfkx7EuzhJu2RwQ0GgGBoc8gBGyn0qzcFIZN2a7lhUoKk3O7i2n3E/SsedPS/6v8dltmuy2lld418LvoAVggwBNxsQY1EbKTqirzsgDT1T+JijVY02x9lc45wt3Le6S+fKnm9LpgqW9MEQt9CRyVfchT+abaDBxhGKRuL3wJBqPBw+pR5ZA5DcYosEE9mzqcWQYMJe/8sz4RtEopIhsqKMh0H9uKKi49ZEo6m89HSYcGF+OwucuQIDAQAB";

rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
for (const name of readdirSync(source)) {
  if (!skip.has(name)) cpSync(join(source, name), join(out, name), { recursive: true });
}
for (const name of readdirSync(extra)) if (name !== "README.md") cpSync(join(extra, name), join(out, name), { recursive: true });

const firefox = JSON.parse(readFileSync(join(source, "manifest.json"), "utf8"));
const manifest = {
  ...firefox,
  key: KEY,
  minimum_chrome_version: "116",
  permissions: firefox.permissions.map((p) => (p === "menus" ? "contextMenus" : p)),
  background: { service_worker: "sw.js" },
};
delete manifest.browser_specific_settings;
manifest.content_scripts = firefox.content_scripts.map((c) => (c.world === "MAIN" ? c : { ...c, js: ["shim.js", ...c.js] }));
for (const page of ["popup.html", "options.html"]) {
  const file = join(out, page);
  writeFileSync(file, readFileSync(file, "utf8").replace('<script src="common.js"></script>', '<script src="shim.js"></script>\n  <script src="common.js"></script>'));
}
writeFileSync(join(out, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");

if (process.argv.includes("--zip")) {
  const zip = join(here, "dist", `saganak-chromium-${manifest.version}.zip`);
  rmSync(zip, { force: true });
  execSync(`powershell -NoProfile -Command "Compress-Archive -Path '${out}\\*' -DestinationPath '${zip}'"`, { stdio: "inherit" });
  console.log(zip);
}
console.log(`Built ${out} (version ${manifest.version})`);
