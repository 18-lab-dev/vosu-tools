#!/usr/bin/env python3
"""Builds crates/osu-file/src/keys-prior.json, the aggregate statistics key
conversion scores target-native patterns with (tools/practice/PROVENANCE.md,
"Key conversion").

Usage: keys_prior.py OUT.json DIR_OR_FILE...

Every file under the given paths that starts with "osu file format" and is a
native osu!mania chart (`Mode: 3`) counts once (byte-identical copies are
skipped), so a stable Songs folder and a lazer `files` store can both be
passed. Only counts are written: chord shapes (column bitmasks), notes per
column and column steps between consecutive single notes at most half a beat
apart. Each chart contributes at most 2000 rows' weight so long charts and
large packs don't dominate.
"""
import bisect
import hashlib
import json
import math
import os
import sys
from collections import Counter, defaultdict

MAX_ROWS_WEIGHT = 2000


def key_count(cs):
    size = min(18.0, max(1.0, cs))
    target = max(1, round(size))  # Python rounds half to even, like lazer
    return target // 2 * 2 if target > 10 else target


def parse(text):
    section = ""
    general, reds, notes = {}, [], []
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("//"):
            continue
        if line.startswith("["):
            section = line
            continue
        if section in ("[General]", "[Difficulty]") and ":" in line:
            k, v = line.split(":", 1)
            general[k.strip()] = v.strip()
        elif section == "[TimingPoints]":
            p = line.split(",")
            beat = float(p[1])
            if beat > 0 and (len(p) < 7 or p[6].strip() == "1"):
                reds.append((float(p[0]), beat))
        elif section == "[HitObjects]":
            p = line.split(",")
            notes.append((float(p[2]), float(p[0])))
    return general, sorted(reds), sorted(notes)


def charts(paths):
    for root in paths:
        if os.path.isfile(root):
            yield root
            continue
        for folder, _, files in os.walk(root):
            for name in files:
                yield os.path.join(folder, name)


def main():
    out, *roots = sys.argv[1:]
    seen = set()
    shapes = defaultdict(Counter)
    columns = defaultdict(Counter)
    steps = defaultdict(Counter)
    rows_total = Counter()
    chart_total = Counter()
    for path in charts(roots):
        try:
            with open(path, "rb") as f:
                if not f.read(15).lstrip(b"\xef\xbb\xbf").startswith(b"osu file format"):
                    continue
                f.seek(0)
                data = f.read()
        except OSError:
            continue
        digest = hashlib.sha256(data).digest()
        if digest in seen:
            continue
        seen.add(digest)
        try:
            general, reds, notes = parse(data.decode("utf-8-sig", errors="replace"))
            if general.get("Mode") != "3" or not reds or not notes:
                continue
            keys = key_count(float(general.get("CircleSize", "5")))
        except (ValueError, IndexError):
            continue
        rows = []
        for t, x in notes:
            column = min(keys - 1, max(0, math.floor(x * keys / 512)))
            if rows and t - rows[-1][0] <= 1:
                rows[-1][1] |= 1 << column
            else:
                rows.append([t, 1 << column])
        duration = (rows[-1][0] - rows[0][0]) / 1000
        if len(rows) < 50 or duration < 30 or len(notes) / duration > 60:
            continue  # placeholders, tutorials and meme charts
        weight = min(1.0, MAX_ROWS_WEIGHT / len(rows))
        chart_total[keys] += 1
        rows_total[keys] += len(rows)
        red_times = [r[0] for r in reds]
        previous = None
        for t, mask in rows:
            shapes[keys][mask] += weight
            for c in range(keys):
                if mask >> c & 1:
                    columns[keys][c] += weight
            if previous and bin(mask).count("1") == 1 and bin(previous[1]).count("1") == 1:
                beat = reds[max(0, bisect.bisect_right(red_times, t) - 1)][1]
                if t - previous[0] <= beat / 2 + 2:
                    step = mask.bit_length() - previous[1].bit_length()
                    steps[keys][step] += weight
            previous = (t, mask)
    result = {"keys": {}}
    for keys in sorted(chart_total):
        result["keys"][str(keys)] = {
            "charts": chart_total[keys],
            "rows": rows_total[keys],
            "shapes": sorted([m, round(n)] for m, n in shapes[keys].items() if round(n) > 0),
            "columns": [round(columns[keys][c]) for c in range(keys)],
            "steps": sorted([s, round(n)] for s, n in steps[keys].items() if round(n) > 0),
        }
    with open(out, "w") as f:
        json.dump(result, f, separators=(",", ":"))
        f.write("\n")
    for keys in sorted(chart_total):
        print(f"{keys}K: {chart_total[keys]} charts, {rows_total[keys]} rows", file=sys.stderr)


if __name__ == "__main__":
    main()
