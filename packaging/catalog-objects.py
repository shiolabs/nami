"""A catalog's files, kept by their content: most of what's in a catalog
(its version histories, build definitions, closures in one piece and
icons) is the same as in the one before, so each is kept once for every
catalog, as menu/objects/<sha256>, and a new catalog uploads only the ones
that changed. menu/<rev>/files.json names each of its own: {"versions/abc.json":
"<sha256>", ...}, and site/worker.js answers those names from it, so every
nami asks for them as it always has. (The icons are there one by one too,
as icons/<attr>.png|svg: a nami with most of them fetches only the new ones,
by sha256.)

Here, in the site publish.sh built, the files stay where they are as well
(linked, not copied), so the site still works served as it is (tests/site.sh).
packaging/deploy-r2.sh uploads only the objects the bucket hasn't got, and
not the files they stand for; packaging/r2-prune.sh removes the objects no
kept catalog names.

usage:
  catalog-objects.py <menu dir> <rev>          link its files, write its files.json
  catalog-objects.py --rules <menu dir>        rclone filter rules: what isn't uploaded as itself
  catalog-objects.py --count <site> <new objects list>
                                               files and bytes deploy-r2.sh uploads
  catalog-objects.py --referenced < files.json ...
                                               every sha256 the files.json given (one per line) name;
                                               a package search's flathub-<hash>.json (a list of
                                               rows, packaging/packages-data.py) names its apps' icons
"""
import hashlib
import json
import os
import shutil
import sys
import tarfile

# What's kept by content: these folders and files of a catalog, all of them.
STORED_DIRS = ("versions", "defs", "drvs")
STORED_FILES = ("icons-128.tar",)


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def put(objects, sha, src=None, data=None):
    """objects/<sha>: linked to src where it can be, else written."""
    dest = os.path.join(objects, sha)
    if os.path.exists(dest):
        return
    tmp = f"{dest}.{os.getpid()}.tmp"
    if src is not None:
        try:
            os.link(src, tmp)
        except OSError:
            shutil.copyfile(src, tmp)
    else:
        with open(tmp, "wb") as f:
            f.write(data)
    os.replace(tmp, dest)


def link(menu, rev):
    cat = os.path.join(menu, rev)
    objects = os.path.join(menu, "objects")
    os.makedirs(objects, exist_ok=True)
    files = {}
    for d in STORED_DIRS:
        top = os.path.join(cat, d)
        for root, _, names in os.walk(top):
            for n in sorted(names):
                path = os.path.join(root, n)
                rel = os.path.relpath(path, cat)
                sha = sha256_file(path)
                put(objects, sha, src=path)
                files[rel] = sha
    for f in STORED_FILES:
        path = os.path.join(cat, f)
        if os.path.exists(path):
            sha = sha256_file(path)
            put(objects, sha, src=path)
            files[f] = sha
    # The icons one by one: their sha256 is the one the catalog lists.
    tar = os.path.join(cat, "icons-128.tar")
    if os.path.exists(tar):
        with tarfile.open(tar) as t:
            for m in t.getmembers():
                name = m.name
                if not m.isfile() or "/" in name or name.startswith(".") or not name.endswith((".png", ".svg")):
                    continue
                data = t.extractfile(m).read()
                sha = hashlib.sha256(data).hexdigest()
                put(objects, sha, data=data)
                files[f"icons/{name}"] = sha
    with open(os.path.join(cat, "files.json"), "w") as f:
        json.dump(files, f, separators=(",", ":"), sort_keys=True)
    total = sum(os.path.getsize(os.path.join(objects, s)) for s in set(files.values()))
    print(f"{len(files)} files kept by content ({len(set(files.values()))} objects, {total:,} bytes); menu/{rev}/files.json", file=sys.stderr)


def rules(menu):
    """What deploy-r2.sh leaves out of the upload: the objects (uploaded on
    their own, only the new ones), and what they stand for, in each catalog
    with a files.json."""
    print("/menu/objects/**")
    for rev in sorted(os.listdir(menu)):
        if rev != "objects" and os.path.exists(os.path.join(menu, rev, "files.json")):
            for d in STORED_DIRS:
                print(f"/menu/{rev}/{d}/**")
            for f in STORED_FILES:
                print(f"/menu/{rev}/{f}")


def count(site, new_list):
    """Files and bytes uploaded: the site less what rules() leaves out, and the new objects."""
    menu = os.path.join(site, "menu")
    left_out = set()
    if os.path.isdir(menu):
        for rev in os.listdir(menu):
            if rev != "objects" and os.path.exists(os.path.join(menu, rev, "files.json")):
                left_out.add(os.path.join(menu, rev))
    files = size = 0
    for root, dirs, names in os.walk(site):
        if root == os.path.join(menu, "objects"):
            dirs[:] = []
            continue
        for n in names:
            path = os.path.join(root, n)
            cat = os.path.dirname(os.path.relpath(path, menu)).split(os.sep)[0] if path.startswith(menu + os.sep) else None
            if cat and os.path.join(menu, cat) in left_out:
                rel = os.path.relpath(path, os.path.join(menu, cat))
                if rel.split(os.sep)[0] in STORED_DIRS or rel in STORED_FILES:
                    continue
            files += 1
            size += os.path.getsize(path)
    with open(new_list) as f:
        for sha in f.read().split():
            files += 1
            size += os.path.getsize(os.path.join(menu, "objects", sha))
    print(files, size)


def referenced():
    """Every sha256 the files.json named on stdin (one path per line) name, and the
    Flathub apps' icons a package search's flathub file (a list of rows) names."""
    seen = set()
    for path in sys.stdin.read().split():
        with open(path) as f:
            got = json.load(f)
        if isinstance(got, list):
            seen.update(r[5] for r in got if isinstance(r, list) and len(r) > 5 and isinstance(r[5], str) and len(r[5]) == 64)
        else:
            seen.update(v for v in got.values() if isinstance(v, str))
    for sha in sorted(seen):
        print(sha)


if __name__ == "__main__":
    a = sys.argv[1:]
    if len(a) == 2 and a[0] == "--rules":
        rules(a[1])
    elif len(a) == 3 and a[0] == "--count":
        count(a[1], a[2])
    elif a == ["--referenced"]:
        referenced()
    elif len(a) == 2 and not a[0].startswith("-"):
        link(a[0], a[1])
    else:
        sys.exit(__doc__)
