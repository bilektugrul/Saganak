#!/usr/bin/env python3
"""Sums the results of run.sh up as a table: sum.py <folder>..."""
import json
import re
import statistics
import sys
from collections import defaultdict
from pathlib import Path

# The unit, and how many digits after the point.
FIGURES = {
    "first_piece_s": ("s", 1), "to_90_s": ("s", 1), "done_s": ("s", 1), "mean_mbit": ("Mbit/s", 1), "starved_s": ("s", 1),
    "stalled_s": ("s", 1),
    "connected": ("", 0), "connecting": ("", 0), "encrypted": ("", 0), "utp": ("", 0),
    "cpu_ms_per_mib": ("ms", 2), "cpu_ms": ("ms", 0), "rss_mib": ("MiB", 0),
}


def rates(rows, seconds):
    """The mean speed of the last seconds at every row, from what was written and checked."""
    out, first = [], 0
    for at, row in enumerate(rows):
        while first + 1 < at and row["ms"] - rows[first + 1]["ms"] >= seconds * 1000:
            first += 1
        span = row["ms"] - rows[first]["ms"]
        out.append((row["have"] - rows[first]["have"]) * 1000 / span if span >= seconds * 1000 else 0)
    return out


def starved(rows, folder, born):
    """How long less than half of what the open peers could give came (peers are open for the first half of a minute)."""
    kbit = {}
    for line in (folder / "net.tsv").read_text().splitlines():
        address, rate, *_ = line.split("\t")
        kbit[address] = int(rate) if rate.isdigit() else 0
    peers = []
    for line in (folder / "peers.txt").read_text().splitlines():
        words = line.split()
        peers.append((kbit[words[0].rsplit(":", 1)[0]] * 125, int(words[4])))
    total, speeds = 0, rates(rows, 2)
    for before, row, speed in zip(rows, rows[1:], speeds[1:]):
        if row["ms"] - rows[0]["ms"] < 2000:
            continue
        could = sum(rate for rate, shift in peers if (row["at"] - born + shift) % 60000 < 30000)
        if speed < could / 2:
            total += row["ms"] - before["ms"]
    return total / 1000


def figures(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    last, size = rows[-1], max(r["have"] for r in rows)
    found = {"done_s": last["ms"] / 1000, "cpu_ms": last["cpu_ms"], "rss_mib": max(r["rss"] for r in rows) / (1 << 20)}
    for name in ("connected", "connecting", "encrypted", "utp"):
        if name in last:
            found[name] = max(r[name] for r in rows)
    came = size - rows[0]["have"]
    if came > 0:
        found["first_piece_s"] = next(r["ms"] for r in rows if r["have"] > rows[0]["have"]) / 1000
        found["mean_mbit"] = came * 8 / 1000 / last["ms"]
        found["cpu_ms_per_mib"] = last["cpu_ms"] / (came / (1 << 20))
        speeds = rates(rows, 5)
        if max(speeds) > 0:
            found["to_90_s"] = next(r["ms"] for r, s in zip(rows, speeds) if s >= max(speeds) * 0.9) / 1000
    if path.parent.name[0] in "DUV":
        longest = since = 0
        for before, row in zip(rows, rows[1:]):
            since = row["ms"] if row["have"] > before["have"] else since
            longest = max(longest, row["ms"] - since)
        found["stalled_s"] = longest / 1000
    if path.parent.name == "C":
        found["starved_s"] = starved(rows, path.parent, int(path.with_suffix(".born").read_text()))
    return found


def table(folder):
    runs = defaultdict(lambda: defaultdict(list))
    for path in sorted(folder.glob("*.jsonl")):
        engine, turn = re.fullmatch(r"(.+)-(\d+)", path.stem).groups()
        try:
            found = figures(path)
        except (ValueError, StopIteration, IndexError, KeyError) as error:
            print(f"{path}: {error!r}")
            continue
        for name, value in found.items():
            runs[engine][name].append((int(turn), value))
    print(f"\n### {folder.name}\n\n| Engine | Runs | " + " | ".join(FIGURES) + " |\n" + "| --- " * (len(FIGURES) + 2) + "|")
    for engine, by_name in runs.items():
        cells = []
        for name, (unit, digits) in FIGURES.items():
            values = [v for _, v in by_name.get(name, [])]
            cells.append(f"{statistics.median(values):.{digits}f} {unit} ({min(values):.{digits}f}-{max(values):.{digits}f})"
                         if values else "")
        print(f"| {engine} | {len(by_name['done_s'])} | " + " | ".join(cells) + " |")
    again = runs.get("rqbit", {})
    if len(again.get("done_s", [])) == 10:
        noise = []
        for name, (unit, digits) in FIGURES.items():
            halves = [[v for turn, v in again.get(name, []) if turn % 2 == odd] for odd in (0, 1)]
            if all(halves):
                noise.append(f"{name} {abs(statistics.median(halves[0]) - statistics.median(halves[1])):.{digits}f} {unit}".strip())
        print("\nNoise, from two sets of the same engine; a smaller difference is none: " + ", ".join(noise))


if __name__ == "__main__":
    for place in map(Path, sys.argv[1:]):
        for folder in sorted({p.parent for p in place.rglob("*.jsonl")}):
            table(folder)
