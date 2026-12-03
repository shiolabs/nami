"""The site's package search (/packages): every package in the live
catalogs, as files the page fetches (from the bucket: the site isn't built
again for a new catalog), a line per package in the same order, best first
(apps by how much they're used, then the rest), each file one JSON string
(so it's served compressed, as .txt isn't):

  search/<v>/names.json  name TAB version TAB program TAB flags
                         [TAB title TAB icon TAB app page]
      flags: the platforms it's on, if not all of them (below), then
      a (an app), u (unfree), b (not ready-built for Linux: it's built
      on the computer); title, icon and page for apps with a page (/apps)
  search/<v>/about.json  description TAB homepage TAB licence
  search/<v>/platforms.json  line TAB version for each other
                         platform there is (in PLATFORMS' order,
                         after Linux), only for the lines whose
                         versions differ; empty where it's the
                         line's own, or the platform hasn't it
  search/<v>/apps.json   {attr: [version, older line, its newest]} for
                         the apps with a page (or [version], with no older
                         line): what an app page loads, to say the live
                         catalog's version rather than its build's
  search/live            {"v": <v>, "platforms": "x86_64-linux ...", "count": N}:
                         what the page loads, written last

<v> is the catalogs' revisions (and so a new catalog's search is a new
folder: one being uploaded is never half seen). packaging/search-update.sh
makes them after each catalog is published and uploads them
(packaging/deploy-r2.sh's SEARCH_ONLY), and the site's build reads search/live
for its counts.

The platforms: Linux (x86_64-linux, always), Macs with Apple silicon and
Intel Macs (aarch64-darwin, x86_64-darwin) and ARM Linux (aarch64-linux),
each when its catalog is published: menu/<channel>.<system> names its
release (else Linux's, menu/<channel>), menu/<release>/index-<system>.json.xz
is the catalog. A package is on a platform when that platform's catalog
has it ready-built (cache.nixos.org has it: not `uncached`); on Linux,
when the catalog has it at all, as nami builds the rest there (flag b).
Where it's on every platform there is, the flags say nothing; else they
start with the sum of its platforms' bits (PLATFORMS), as a number. With
Linux's catalog alone every package is on all there is, and names.json
and about.json are as they were before there were other platforms.

A package's version, program, description and the rest are Linux's, or
the first platform's that has it; the versions where the others differ
(a Mac's catalog is made from another nixpkgs) are in platforms.json.

The names come first and are all the search needs; the rest follows.
The apps' pages, titles and icons are the site's (/packages/apps.json,
packaging/apps-data.py writes it with the app pages).

usage: python3 -I packaging/packages-data.py <published site dir or https://...> <out dir> [<apps.json path or URL>]
  (the site's address: the catalogs it serves now, and its apps.json, unless given)
"""
import json
import lzma
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from catalog_versions import get, histories, older, version_of  # noqa: E402

if len(sys.argv) < 3:
    sys.exit(__doc__.split("usage: ")[1])
source, out = sys.argv[1].rstrip("/"), sys.argv[2]
online = source.startswith(("https://", "http://"))
apps_from = sys.argv[3] if len(sys.argv) > 3 else (source + "/packages/apps.json" if online else None)
channel = os.environ.get("CHANNEL", "nixos-unstable")

# Each platform's bit, in the order platforms.json has their versions;
# site/src/components/PackageSearch.astro has the same.
PLATFORMS = [("x86_64-linux", 1), ("aarch64-darwin", 2), ("x86_64-darwin", 4), ("aarch64-linux", 8)]


def read_catalog(rev, system):
    return json.loads(lzma.decompress(get(f"{source}/menu/{rev}/index-{system}.json.xz")))


def pointer(name):
    return get(f"{source}/menu/{name}").decode().strip()


try:
    linux_rev = pointer(channel)
    catalogs = [("x86_64-linux", 1, linux_rev, read_catalog(linux_rev, "x86_64-linux"))]
except (OSError, ValueError, lzma.LZMAError) as e:
    sys.exit(f"no package search: no catalog at {source} ({e})")

for system, bit in PLATFORMS[1:]:
    try:
        rev = pointer(f"{channel}.{system}")
    except OSError:
        rev = linux_rev
    try:
        catalogs.append((system, bit, rev, read_catalog(rev, system)))
    except (OSError, ValueError, lzma.LZMAError) as e:
        print(f"package search: leaving out {system}: menu/{rev}/index-{system}.json.xz can't be read ({e})")

# The app pages' {attr: [title, icon, page]}; without them, the apps are found as packages.
try:
    pages = {a: {"title": t, "icon": i, "path": p} for a, (t, i, p) in json.loads(get(apps_from)).items()} if apps_from else {}
except (OSError, ValueError) as e:
    print(f"package search: no app pages' titles ({e})")
    pages = {}


def clean(s):
    return " ".join(str(s or "").split())


# Where each package is (the sum of its platforms' bits), and its entry:
# Linux's, else the first platform's that has it ready-built. nixpkgs' own
# tests aren't anything to install.
where, entry = {}, {}
for system, bit, _, index in catalogs:
    for a, p in index.items():
        if a.startswith("tests.") or (bit != 1 and p.get("uncached")):
            continue
        where[a] = where.get(a, 0) | bit
        entry.setdefault(a, p)
every = sum(bit for _, bit, _, _ in catalogs)
others = [(bit, index) for _, bit, _, index in catalogs[1:]]


def order(a):
    p = entry[a]
    app = bool(p.get("apps"))
    return (not (a in pages or app), -(p.get("popularity") or 0), a.count("."), a.lower())


attrs = sorted(entry, key=order)
names, about, versions = [], [], []
for i, a in enumerate(attrs):
    p, on = entry[a], where[a]
    version = version_of(p.get("name", ""))
    flags = (str(on) if on != every else "") + ("a" if p.get("apps") or a in pages else "") + ("u" if p.get("unfree") else "") + ("b" if p.get("uncached") else "")
    line = [a, version, clean(p.get("mainProgram")), flags]
    page = pages.get(a)
    if page:
        line += [clean(page["title"]), page.get("icon") or "", page["path"]]
    names.append("\t".join(line))
    about.append("\t".join([clean(p.get("description")), clean(p.get("homepage")), clean(p.get("license"))]))
    own = [version_of(index[a].get("name", "")) if on & bit else "" for bit, index in others]
    own = [v if v != version else "" for v in own]
    if any(own):
        versions.append("\t".join([str(i)] + own).rstrip("\t"))

v = "-".join(dict.fromkeys(rev for _, _, rev, _ in catalogs))
folder = os.path.join(out, v)
os.makedirs(folder, exist_ok=True)


def write(f, text):
    with open(f, "w") as w:
        w.write(text)


write(os.path.join(folder, "names.json"), json.dumps("\n".join(names)))
write(os.path.join(folder, "about.json"), json.dumps("\n".join(about)))
write(os.path.join(folder, "platforms.json"), json.dumps("\n".join(versions)))
# The app pages' versions, Linux's (the pages are of Linux's apps).
linux = catalogs[0][3]
paged = [a for a in pages if a in linux]
earlier = histories(f"{source}/menu/{linux_rev}", paged)
app_versions = {}
for a in paged:
    version = version_of(linux[a].get("name", ""))
    app_versions[a] = [version] + (older(earlier[a], version) or [])
write(os.path.join(folder, "apps.json"), json.dumps(app_versions, separators=(",", ":")))
write(os.path.join(out, "live"), json.dumps({"v": v, "platforms": " ".join(system for system, _, _, _ in catalogs), "count": len(names)}))
counts = ", ".join(f"{sum(1 for a in attrs if where[a] & bit):,} on {system}" for system, bit, _, _ in catalogs)
print(f"package search {v}: {len(names):,} packages ({counts}), {len(pages)} with an app page")
