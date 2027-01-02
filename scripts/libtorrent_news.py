#!/usr/bin/env python3
"""Looks for a libtorrent newer than the pinned one, in its own line of versions.

Writes for the workflow: "news", what to tell; "key", a word of its own for each news; "pins", a libtorrent.json with that version in
one line, or nothing when there is only a warning and no version yet.
"""
import json
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

PINS = json.loads((Path(__file__).resolve().parent.parent / "native/libtorrent/libtorrent.json").read_text("utf-8"))
REPOSITORY = "https://api.github.com/repos/arvidn/libtorrent"
# libtorrent has published no advisory so far, so what a release says about itself counts too.
SECURITY = re.compile(r"\bCVE-\d{4}-\d+|\bGHSA-|\bvulnerabilit|\bsecurity (fix|issue|bug|hole|flaw|problem|release|update)", re.I)


def ask(what):
    plain = {"Accept": "application/vnd.github+json"}
    token = os.environ.get("GH_TOKEN")
    # A workflow's token may be refused what anybody can read in another repository.
    for headers in [{**plain, "Authorization": f"Bearer {token}"}, plain] if token else [plain]:
        try:
            with urllib.request.urlopen(urllib.request.Request(f"{REPOSITORY}/{what}", headers=headers), timeout=60) as answer:
                return json.load(answer)
        except urllib.error.HTTPError as error:
            if headers is plain or error.code not in (401, 403):
                raise


def numbers(version):
    return tuple(int(n) for n in version.split("."))


def newer(releases, pinned):
    """The releases after the pinned one in its line, the newest first."""
    found = []
    for release in releases:
        version = release["tag_name"].removeprefix("v")
        if (not release["draft"] and not release["prerelease"] and re.fullmatch(r"\d+\.\d+\.\d+", version)
                and numbers(version)[:2] == numbers(pinned)[:2] and numbers(version) > numbers(pinned)):
            found.append((numbers(version), version, release))
    return [(version, release) for _, version, release in sorted(found, key=lambda f: f[0], reverse=True)]


def pins(version, release):
    name = f"libtorrent-rasterbar-{version}.tar.gz"
    asset = next((a for a in release["assets"] if a["name"] == name), None)
    if not asset or not (asset.get("digest") or "").startswith("sha256:"):
        sys.exit(f"libtorrent {version} is out, but without {name} or its hash")
    source = {"version": version, "url": asset["browser_download_url"], "sha256": asset["digest"].removeprefix("sha256:")}
    return json.dumps({**PINS, "release": f"libtorrent-{version}-try", "libtorrent": source, "libraries": {}})


def look():
    pinned = PINS["libtorrent"]["version"]
    releases = ask("releases?per_page=100")
    found = newer(releases, pinned)
    since = next((r["published_at"] for r in releases if r["tag_name"] == f"v{pinned}"), None)
    if since is None:
        sys.exit(f"The pinned libtorrent {pinned} isn't among the releases")
    warnings = [a for a in ask("security-advisories?per_page=100") if (a["published_at"] or "") > since]
    urgent = warnings or any(SECURITY.search(f"{r['name']}\n{r['body']}") for _, r in found)
    if found:
        version, release = found[0]
        if urgent:
            key = f"{version}-{warnings[0]['ghsa_id'] if warnings else 'urgent'}"
            return f"libtorrent {version} is out and may fix a vulnerability", key, pins(version, release)
        return f"libtorrent {version} is out", version, pins(version, release)
    if warnings:
        name = warnings[0]["ghsa_id"]
        return f"libtorrent published a warning, {name}; see whether our version has it", name, ""
    return "", "", ""


if __name__ == "__main__":
    news, key, new = look()
    print(news or "nothing new")
    if out := os.environ.get("GITHUB_OUTPUT"):
        with open(out, "a", encoding="utf-8") as file:
            file.write(f"news={news}\nkey={key}\npins={new}\n")
