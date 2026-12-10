// Eklentinin yeni sürümünü çıkarır: sürümü yazar, Mozilla'ya imzalatır, .xpi dosyasını adlandırır ve
// Firefox'un otomatik güncelleme listesine (updates.json) ekler. Kullanım: node browser/release.mjs 0.1.1
// İmza incelemeye kalıp komut zaman aşımına uğrarsa: .xpi dosyasını AMO'dan indirip dist/saganak-<sürüm>.xpi
// adıyla koyun ve betiği --no-sign ile yeniden çalıştırın.
import { execSync } from "node:child_process";
import { readFileSync, writeFileSync, readdirSync, statSync, renameSync, mkdirSync, existsSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const REPO = "bilektugrul/Saganak";
const here = dirname(fileURLToPath(import.meta.url));
const extDir = join(here, "firefox");
const distDir = join(here, "dist");
const manifestPath = join(extDir, "manifest.json");
const updatesPath = join(here, "updates.json");

const version = process.argv[2];
const sign = !process.argv.includes("--no-sign");
if (!/^\d+(\.\d+){1,3}$/.test(version ?? "")) {
  console.error("Kullanım: node browser/release.mjs <sürüm>   (ör. 0.1.1)");
  process.exit(1);
}
if (sign && (!process.env.WEB_EXT_API_KEY || !process.env.WEB_EXT_API_SECRET)) {
  console.error("WEB_EXT_API_KEY ve WEB_EXT_API_SECRET ortam değişkenlerini ayarlayın (AMO API anahtarı).");
  process.exit(1);
}

const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const id = manifest.browser_specific_settings.gecko.id;
const updates = JSON.parse(readFileSync(updatesPath, "utf8"));
const list = updates.addons[id].updates;
if (list.some((u) => u.version === version)) {
  console.error(`${version} sürümü zaten çıkarılmış; daha büyük bir sürüm verin.`);
  process.exit(1);
}

manifest.version = version;
writeFileSync(manifestPath, JSON.stringify(manifest, null, 2) + "\n");

mkdirSync(distDir, { recursive: true });
const name = `saganak-${version}.xpi`;
if (sign) {
  const started = Date.now();
  execSync(`npx --yes web-ext sign --channel unlisted --ignore-files "test/**" README.md --artifacts-dir "${distDir}"`, {
    cwd: extDir,
    stdio: "inherit",
  });
  const signed = readdirSync(distDir)
    .filter((f) => f.endsWith(".xpi"))
    .map((f) => ({ f, t: statSync(join(distDir, f)).mtimeMs }))
    .filter((x) => x.t >= started - 1000)
    .sort((a, b) => b.t - a.t)[0];
  if (!signed) {
    console.error("İmzalı .xpi bulunamadı. AMO'dan indirip dist/" + name + " adıyla koyun ve --no-sign ile yeniden çalıştırın.");
    process.exit(1);
  }
  renameSync(join(distDir, signed.f), join(distDir, name));
} else if (!existsSync(join(distDir, name))) {
  console.error(`dist/${name} bulunamadı.`);
  process.exit(1);
}

const tag = `ext-v${version}`;
list.push({ version, update_link: `https://github.com/${REPO}/releases/download/${tag}/${name}` });
writeFileSync(updatesPath, JSON.stringify(updates, null, 2) + "\n");

console.log(`
${name} hazır: ${join(distDir, name)}

Yayımlamak için:
  1. GitHub'da ${tag} etiketiyle bir sürüm oluşturup ${name} dosyasını ekleyin:
     https://github.com/${REPO}/releases/new?tag=${tag}
     (gh kuruluysa: gh release create ${tag} "${join(distDir, name)}" --title "Eklenti ${version}")
  2. manifest.json ve updates.json değişikliklerini commit'leyip push edin.
Firefox güncellemeyi bir gün içinde kendisi bulur; beklemeden denemek için about:addons → dişli → "Güncellemeleri denetle".
`);
