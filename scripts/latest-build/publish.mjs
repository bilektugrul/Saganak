// Puts a system's packages into the Latest Build release, in an order that leaves a whole build there wherever it stops.
import { createHash } from "node:crypto";
import { decide, swapState, toDelete } from "./decide.mjs";

export const sha256 = (data) => createHash("sha256").update(data).digest("hex");

const isThere = (asset, file) => asset.name === file.name && asset.state === "uploaded" && asset.size === file.size && asset.digest === `sha256:${file.sha256}`;

/** The published description of a system, or undefined; one that can't be read is replaced like a missing one. */
export function published(store, system) {
  const asset = store.assets().find((a) => a.name === `${system}.json` && a.state === "uploaded");
  if (!asset) return undefined;
  try {
    const manifest = JSON.parse(store.read(asset));
    return Number.isInteger(manifest.number) && Array.isArray(manifest.files) ? manifest : undefined;
  } catch (e) {
    if (e instanceof SyntaxError) return undefined;
    throw e;
  }
}

function check(store, files) {
  const assets = store.assets();
  const wrong = files.filter((f) => !assets.some((a) => isThere(a, f)));
  if (wrong.length) throw new Error(`not whole on GitHub: ${wrong.map((f) => f.name).join(", ")}`);
}

/**
 * `store` is the release: `assets()`, `read(asset)`, `upload(name, data)`, which replaces a file of that name, `remove(asset)`
 * and `rename(asset, name)`. `data` maps the names in `manifest` to their contents. Returns "publish" or "skip".
 */
export function publish(store, system, manifest, data) {
  const [name, fresh] = [`${system}.json`, `${system}.new.json`];
  const asset = (wanted) => store.assets().find((a) => a.name === wanted);

  const state = swapState(store.assets(), system);
  if (state === "finish") store.rename(asset(fresh), name);
  if (state === "drop") store.remove(asset(fresh));

  const previous = published(store, system);
  if (decide(previous, manifest, store.assets().map((a) => a.name)) === "skip") return "skip";

  const before = store.assets();
  for (const f of manifest.files) if (!before.some((a) => isThere(a, f))) store.upload(f.name, data.get(f.name));
  check(store, manifest.files);

  const text = Buffer.from(`${JSON.stringify(manifest)}\n`);
  store.upload(fresh, text);
  check(store, [{ name: fresh, size: text.length, sha256: sha256(text) }]);
  const old = asset(name);
  if (old) store.remove(old);
  store.rename(asset(fresh), name);

  for (const a of toDelete(system, store.assets(), manifest, previous)) store.remove(a);
  return "publish";
}
