"""Elims per old recording in two test imports, side by side.

python devtest/compare_old.py <test dir A> <test dir B>
"""
import glob
import json
import os
import sys


def load(root):
    files = [p for p in glob.glob(os.path.join(root, "imported", "**", "*.json"), recursive=True) if "reads" not in p]
    reports, videos = {}, []
    for p in files:
        with open(p, encoding="utf-8") as f:
            d = json.load(f)
        if "videos" in d:
            videos = d["videos"]
        elif "matches" in d:
            reports[d["id"]] = d
    out = {}
    for v in videos:
        events = [e for r in v["reports"] if r in reports for m in reports[r]["matches"] for e in m["events"]]
        elims = [e for e in events if e["kind"] == "elim" and e["status"] in ("confirmed", "unverified")]
        out[v["path"]] = (v["length_ms"], len(elims), sum(1 for e in elims if e.get("weapon")), sum(e["status"] == "unverified" for e in elims))
    return out


a, b = load(sys.argv[1]), load(sys.argv[2])
for name, keep in (("clips", lambda ms: ms <= 180_000), ("matches", lambda ms: ms > 180_000)):
    both = [k for k in a if k in b and keep(a[k][0])]
    differ = [(b[k][1] - a[k][1], a[k][1], b[k][1], os.path.basename(k)) for k in both if a[k][1] != b[k][1]]
    print(name, len(both), "elims", [sum(x[k][1] for k in both) for x in (a, b)], "with a weapon", [sum(x[k][2] for k in both) for x in (a, b)], "unsure", [sum(x[k][3] for k in both) for x in (a, b)], "differ in", len(differ))
    for d in sorted(differ):
        print("   %+d  %d -> %d  %s" % d)
