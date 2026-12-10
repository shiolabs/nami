#!/usr/bin/env python3
"""tests/aur-batch.sh's report, from its rows: report.json, report.csv and summary.md.

usage: aur-report.py <out dir> [<an earlier report.json>, to compare with]
"""
import collections
import csv
import json
import os
import sys

CLASSES = ["ok", "built-on-arch", "fails-on-arch", "timeout", "too-big", "aur-missing", "not-x86_64", "kernel", "vcs", "dep-not-found", "arch-fallback",
           "source-fetch", "network-in-build", "library-check", "build-error", "other"]


def load_rows(out):
    order = [l.strip() for l in open(os.path.join(out, "list.all")) if l.strip()]
    rows = []
    for name in order:
        p = os.path.join(out, "rows", name + ".json")
        if os.path.exists(p):
            try:
                rows.append(json.load(open(p)))
            except ValueError:
                pass
    return rows


def reclassify(out, rows):
    """Each failed row's class and reason again from its log, by aur-classify.py as it is now
    (a timeout stays one: its log can't say more)."""
    import importlib.util
    spec = importlib.util.spec_from_file_location("aur_classify", os.path.join(os.path.dirname(os.path.abspath(__file__)), "aur-classify.py"))
    c = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(c)
    for r in rows:
        log = os.path.join(out, "logs", r["name"] + ".log")
        if r["result"] == "ok" or r["class"] in ("timeout", "pending") or not os.path.exists(log):
            continue
        cls, reason = c.classify(1, open(log, errors="replace").read())
        r["class"], r["reason"] = cls, c.clip(reason or "")


def plain(reason):
    """A reason as people read it: store paths by their names, the test user's home as ~."""
    import re
    reason = re.sub(r"/nix/store/[0-9a-z]{32}-([^/\s]*)", r"\1", reason)
    reason = re.sub(r"/home/alice", "~", reason)
    reason = re.sub(r"/nami/cache/logs/\S*", "its build log", reason)
    return reason


def entry(r):
    if r["class"] == "ok":
        return {"ok": True}
    if r["class"] == "built-on-arch":
        return {"ok": True, "class": "built-on-arch", "reason": plain(r["reason"]), "arch": r.get("arch", {})}
    return {"ok": False, "class": r["class"], "reason": plain(r["reason"])}


def counts(rows):
    c = collections.Counter(r["class"] for r in rows)
    return {k: c.get(k, 0) for k in CLASSES if c.get(k, 0) or k == "ok"}


def main():
    out = sys.argv[1]
    rows = load_rows(out)
    reclassify(out, rows)
    json.dump({"packages": rows, "counts": counts(rows)}, open(os.path.join(out, "report.json"), "w"), indent=1)
    with open(os.path.join(out, "report.csv"), "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["name", "result", "class", "reason", "seconds", "version", "date"])
        for r in rows:
            w.writerow([r[k] for k in ["name", "result", "class", "reason", "seconds", "version", "date"]])
    # What `nami search` and `nami info` say of each (src/aur/tested.rs reads it): the newest
    # row's date and nami version for all, and each package's result and reason.
    tested = {
        "date": max((r["date"] for r in rows), default=""),
        "version": max((r["version"] for r in rows), default=""),
        "packages": {r["name"]: entry(r) for r in sorted(rows, key=lambda r: r["name"]) if r["class"] != "pending"},
        # The road to AUR support that isn't experimental: how many build with nixpkgs' libraries.
        "counts": {"nixpkgs": sum(r["class"] == "ok" for r in rows), "arch": sum(r["class"] == "built-on-arch" for r in rows), "failed": sum(r["result"] != "ok" for r in rows), "total": len(rows)},
    }
    with open(os.path.join(out, "tested.json"), "w") as f:
        json.dump(tested, f, indent=0, sort_keys=True)
        f.write("\n")
    before = None
    if len(sys.argv) > 2 and os.path.exists(sys.argv[2]):
        before = {r["name"]: r for r in json.load(open(sys.argv[2]))["packages"]}
    c = counts(rows)
    n = len(rows)
    nix, arch = c.get("ok", 0), c.get("built-on-arch", 0)
    lines = [f"# AUR batch: {nix + arch} of {n} build ({100 * (nix + arch) // max(n, 1)}%): {nix} with nixpkgs' libraries, {arch} on Arch Linux, with Arch's libraries", ""]
    if before:
        bc = collections.Counter(r["class"] for r in before.values() if r["name"] in {x["name"] for x in rows})
        lines += ["| class | before | now |", "|---|---:|---:|"]
        for k in CLASSES:
            if c.get(k, 0) or bc.get(k, 0):
                lines.append(f"| {k} | {bc.get(k, 0)} | {c.get(k, 0)} |")
    else:
        lines += ["| class | packages |", "|---|---:|"]
        for k, v in c.items():
            lines.append(f"| {k} | {v} |")
    lines += ["", "| package | result | class | reason |", "|---|---|---|---|"]
    for r in rows:
        reason = r["reason"].replace("|", "\\|")
        lines.append(f"| {r['name']} | {r['result']} | {r['class']} | {reason} |")
    open(os.path.join(out, "summary.md"), "w").write("\n".join(lines) + "\n")
    print("\n".join(lines[: 4 + len(CLASSES)]))


if __name__ == "__main__":
    main()
