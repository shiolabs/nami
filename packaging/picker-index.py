#!/usr/bin/env python3
# The site picker's package search (site/src/pages/build.astro): from the
# catalog, the packages someone would pick for a computer (apps, and
# programs with a command), as [name, description, flags], flags "u" for
# not free software (the file then says `unfree: true`). Not free software
# the catalog can't build is left out: picked, it couldn't be had.
# usage: picker-index.py <index.json.xz or index.json> > picker.json
import json, lzma, sys
index = json.load(lzma.open(sys.argv[1]) if sys.argv[1].endswith(".xz") else open(sys.argv[1]))
out = []
for name, p in sorted(index.items()):
    if not (p.get("apps") or p.get("mainProgram")):
        continue
    if p.get("unfree") and not p.get("closure"):
        continue
    desc = " ".join((p.get("description") or "").split())
    out.append([name, desc[:80], ("a" if p.get("apps") else "") + ("u" if p.get("unfree") else "")])
json.dump(out, sys.stdout, separators=(",", ":"), ensure_ascii=False)
