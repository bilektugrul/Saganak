"""Writes the open-source libraries the desktop app ships with, and their licenses, for its About screen.

Run from the repository root: python scripts/third_party.py
"""

import json
import subprocess

ROOT = "saganak-desktop"
OUT = "crates/saganak-desktop/assets/third-party.json"

meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"],
    check=True, capture_output=True, text=True, encoding="utf-8").stdout)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
workspace = set(meta["workspace_members"])

start = next(i for i in workspace if packages[i]["name"] == ROOT)
seen, todo = set(), [start]
while todo:
    node = nodes[todo.pop()]
    for dep in node["deps"]:
        if any(k["kind"] is None for k in dep["dep_kinds"]) and dep["pkg"] not in seen:
            seen.add(dep["pkg"])
            todo.append(dep["pkg"])

libraries = sorted(
    ({
        "name": p["name"],
        "version": p["version"],
        "license": p.get("license") or "see repository",
        "url": p.get("repository") or p.get("homepage") or f"https://crates.io/crates/{p['name']}",
    } for i, p in ((i, packages[i]) for i in seen) if i not in workspace),
    key=lambda l: (l["name"].lower(), l["version"]),
)
libraries.append({"name": "FFmpeg", "version": "", "license": "LGPL-2.1-or-later", "url": "https://ffmpeg.org"})
with open(OUT, "w", encoding="utf-8", newline="\n") as f:
    json.dump(libraries, f, ensure_ascii=False, indent=1)
    f.write("\n")
print(len(libraries), "libraries")
