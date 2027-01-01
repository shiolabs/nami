"""The site's package search (/packages): every package in the live
catalogs, as files the page fetches (from the bucket: the site isn't built
again for a new catalog), a line per package in the same order, best first
(apps by how much they're used, then the rest), each file one JSON string
(so it's served compressed, as .txt isn't):

  search/<v>/names.json  name TAB version TAB program TAB flags
                         [TAB title TAB icon TAB app page]
      flags: the platforms it's on, if not all of them (below), then
      a (an app), u (unfree), b (not ready-built for Linux: it's built
      on the computer), n (nami's own package: one with a publisher,
      packaging/extra-apps.py, not nixpkgs'); title, icon and page for apps with a page (/apps)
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
  search/<v>/community-<hash>.json  the community packages (below), when
                         there are any
  search/<v>/homebrew-<hash>.json  Homebrew's casks (below), when there are any
  search/<v>/flathub-<hash>.json   Flathub's apps (below), when there are any
  search/<v>/aur-<hash>.json       the AUR's packages' names (below), when there are any
  search/<v>/same-<hash>.json      which of the sources' packages are the same program
                         (packaging/same_program.py), when there are any
  search/live            {"v": <v>, "platforms": "x86_64-linux ...", "count": N
                         [, "community": "community-<hash>.json"]
                         [, "homebrew": "homebrew-<hash>.json"]
                         [, "flathub": "flathub-<hash>.json"]
                         [, "aur": "aur-<hash>.json"]
                         [, "same": "same-<hash>.json"]
                         [, "counts": {"community": n, "homebrew": n, "flathub": n, "aur": n}]}:
                         what the page loads, written last; count is nixpkgs'
                         packages, counts the other sources' (those with any;
                         the community's without the copies the search hides)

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

The community packages are the listed ones in menu/community.json (the
index of packages people publish on GitHub, tested but not reviewed), in
the search with the catalog's: a JSON list, the most starred first, of
  {"name", "version", "description", "address", "repo", "path", "commit",
   "committed", "stars", "license", "builds", "tested", ["icon"], ["kinds"],
   ["catalog_version"], ["systems"], ["services"], ["sets_up"], ["downloads"],
   ["effects"], ["effect_tags"], ["forked_from"], ["under"], ["forks"], ["text"],
   ["tested_on"], ["plugin"], ["design"]}
(the bracketed ones only when there are some). "tested_on" is the day the index tested
the commit. "plugin" is the plugin for namiOS's desktop it installs: {"id", "name", "about",
["places"], ["hosts"], ["commands"], ["files"], ["runs"], ["picture"], ["size"]}, its picture's files being
menu/plugins/<picture>-light.png and -dark.png. "design" is the style it installs, as the index
read it: its name and values. "effects" is what the package
does besides installing its program (its services, files, shell lines,
groups, builds, downloads), as the index works it out, and "effect_tags"
its short tags (service, system files, shell init, builds). A package's
own files (its package file, package.nami, and checks.nami, or an older
package's *.nami.yaml, as the index tested them, and the ones too big to carry) are in a file of their
own beside it, "text": package-<hash>.json, {"files": {name: text},
"files_left_out": [...]}, so the search's file stays small and only a
package's page loads them. "icon" is the file in /apps/icons of the
catalog package the index names for it, when that has an app page. A copy
of a listed package has "under": that package's address, and the search
shows only the original (its page lists the copies); one whose original
isn't listed is shown on its own.
Its file is named by its contents, so a new index is a new file (and the
same catalogs' folder gets it). Without menu/community.json, or with none
listed, there's no such file and search/live has no "community".

Homebrew's casks (the apps nami installs on a Mac: cask:<token>) are
Homebrew's list of them (HOMEBREW_CASKS, else formulae.brew.sh/api/cask.json),
the most installed first (HOMEBREW_INSTALLS, else the last year's installs
from formulae.brew.sh; without them, by token), a JSON list of
  [token, name, description, version, homepage, icon, deprecated]
with the disabled ones left out: icon is the sha256 of the cask's icon a
Mac's catalog names (its nami:cask-icons entry, packaging/publish-cask-icons.py;
the page shows /menu/objects/<sha256>), else ""; deprecated 1 or 0.
Flathub's apps (flathub:<id>, on Linux) are Flathub's apps, not runtimes
(FLATHUB_API, else flathub.org/api/v2: its search, every page, and any app it
leaves out from /appstream and /appstream/<id>), the most installed first, a
JSON list of
  [id, name, summary, homepage, version, icon]
version is the newest stable release Flathub's appstream lists for it
(FLATHUB_APPSTREAM, else dl.flathub.org's appstream.xml.gz for x86_64), else ""
(a homepage the API gives none of is that appstream's too);
icon is the sha256 of its 128-pixel icon from Flathub (dl.flathub.org/media/...,
FLATHUB_MEDIA standing for that address in tests), mirrored as an object beside
the casks' (written to FLATHUB_ICONS/<sha256>, which search-update.sh sets to
the site's menu/objects; the page shows /menu/objects/<sha256>; r2-prune.sh
keeps the ones a search names), else "". Without FLATHUB_ICONS no icon is
fetched. Fetched icons are kept in ICON_CACHE (else ~/.cache/nami-site/flathub-icons)
by their address, which changes with the icon.
The AUR's packages (aur:<name>, experimental) are every package the AUR has
(AUR_META, else aur.archlinux.org's packages-meta-v1.json.gz, the AUR's own
list, gzipped or not), names alone: one JSON string, a line per package by
name, "name[TAB votes[TAB o]]" (votes left out when 0; o when it's marked
out of date). The page searches the names, and asks the site for the rest
of the ones it shows (version, description, homepage: /search/aur/info,
worker.js).
The same program from more than one source (nixpkgs' spotify, flathub:com.spotify.Client,
cask:spotify, aur:spotify), which the search shows once with each source's mark, is
packaging/same_program.py's: by names and homepages, the AUR's from its list too. When the
AUR's list can't be fetched, its packages are matched as the live search's file of them has them.
Every field is checked: a token or id as nami takes one, text without markup
or control characters and at most so long, a homepage only an http(s) address
(else ""). Each file is named by its contents. When one can't be fetched, the
live search's file of it is kept; when there's none, there's no such file and
search/live doesn't name one.

The names come first and are all the search needs; the rest follows.
The apps' pages, titles and icons are the site's (/packages/apps.json,
packaging/apps-data.py writes it with the app pages).

usage: python3 -I packaging/packages-data.py <published site dir or https://...> <out dir> [<apps.json path or URL>]
  (the site's address: the catalogs it serves now, and its apps.json, unless given)
"""
import unicodedata
import gzip
import hashlib
import html
import io
import json
import lzma
import os
import re
import struct
import sys
import urllib.request
import xml.etree.ElementTree as ET
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from catalog_versions import get, histories, older, version_of  # noqa: E402
import same_program  # noqa: E402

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
    """One line, without control characters or those that hide text or turn its direction."""
    s = " ".join(str(s or "").split())
    return "".join(c for c in s if unicodedata.category(c) not in ("Cc", "Cf", "Cs"))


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


texts = {}  # each community package's own files, by the file they're written to (community())


def picture_key(address, commit, look=1):
    """The name of a plugin's pictures in menu/plugins (packaging/plugin-pictures.py key, and its LOOK)."""
    return hashlib.sha256(f"{address}@{commit}@{look}".encode()).hexdigest()[:24]


def plugin(r):
    """What the search says of a package's plugin for namiOS's desktop."""
    p = r["plugin"]
    e = {k: plain(p.get(k), 200) for k in ("id", "name", "about")}
    for k in ("places", "hosts", "commands", "runs"):
        got = [plain(x, 300) for x in p.get(k) or [] if isinstance(x, str)]
        if got:
            e[k] = got
    if p.get("files") is True:
        e["files"] = True
    k = picture_key(r["address"], r.get("commit"))
    try:
        png = get(f"{source}/menu/plugins/{k}-light.png")
        e["picture"] = k
        # Its size in pixels (a PNG's first chunk): the widget's size on /plugins.
        if isinstance(png, bytes) and png[:8] == b"\x89PNG\r\n\x1a\n" and len(png) >= 24:
            e["size"] = [int.from_bytes(png[16:20], "big"), int.from_bytes(png[20:24], "big")]
    except OSError:
        pass
    return e


def values(d):
    """A style's values: words, numbers and its colors, {"light": {...}, "dark": {...}}."""
    return {plain(k, 40): values(v) if isinstance(v, dict) else plain(v, 80) if isinstance(v, str) else v
            for k, v in list(d.items())[:40] if isinstance(v, (dict, int, float, str))}


def community():
    """The listed community packages, as the search shows them (above)."""
    try:
        index = json.loads(get(f"{source}/menu/community.json"))
        packages = [r for r in index.get("packages") or index.get("recipes") or [] if isinstance(r, dict) and r.get("status") == "listed" and r.get("address") and r.get("name")]
    except (OSError, ValueError, AttributeError) as e:
        print(f"package search: no community packages ({e})")
        return []
    listed = {r["address"] for r in packages}
    out = []
    texts.clear()
    for r in packages:
        e = {k: clean(r.get(k)) for k in ("name", "version", "description", "address", "repo", "path", "commit", "committed")}
        e["stars"] = int(r.get("stars") or 0)
        e["license"] = clean(r.get("license")) or None
        e["builds"] = bool(r.get("builds"))
        e["tested"] = [clean(t) for t in r.get("tested") or []]
        icon = pages.get(r.get("icon") or "", {}).get("icon")
        if icon:
            e["icon"] = icon
        if re.fullmatch(r"\d{4}-\d\d-\d\d", str(r.get("tested_on") or "")):
            e["tested_on"] = r["tested_on"]
        if r.get("catalog_version"):
            e["catalog_version"] = clean(r["catalog_version"])
        if r.get("effects"):
            e["effects"] = [x for x in r["effects"] if isinstance(x, dict) and x.get("kind")]
        for k in ("kinds", "systems", "services", "sets_up", "downloads", "effect_tags"):
            if r.get(k):
                e[k] = [clean(x) for x in r[k]]
        if isinstance(r.get("plugin"), dict):
            e["plugin"] = plugin(r)
        if isinstance(r.get("design"), dict):
            e["design"] = values(r["design"])
        if r.get("forked_from"):
            e["forked_from"] = clean(r["forked_from"])
            if e["forked_from"] in listed:
                e["under"] = e["forked_from"]
        if r.get("forks"):
            e["forks"] = int(r["forks"])
        files = {str(k): str(v) for k, v in (r.get("files") or {}).items() if isinstance(v, str)}
        left = [clean(x) for x in r.get("files_left_out") or []]
        if files or left:
            text = json.dumps({"files": files, "files_left_out": left}, separators=(",", ":"), ensure_ascii=False)
            e["text"] = f"package-{hashlib.sha256(text.encode()).hexdigest()[:12]}.json"
            texts[e["text"]] = text
        out.append(e)
    return sorted(out, key=lambda e: (-e["stars"], e["name"].lower(), e["address"]))


# Homebrew's casks and Flathub's apps (above).
TOKEN = re.compile(r"^[a-z0-9][a-z0-9+._@-]{0,127}$")
FLATHUB_ID = re.compile(r"^[A-Za-z_-][A-Za-z0-9_-]*(\.[A-Za-z0-9_-]+){2,}$")
SHA = re.compile(r"^[0-9a-f]{64}$")
CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]")
found = {"homebrew": 0, "flathub": 0, "aur": 0}
aur_homepages = {}  # the AUR's packages' homepages, for same_program (aur())


def plain(v, most):
    """Text to show: a string without markup or control characters, on one line, at most `most` characters."""
    if not isinstance(v, str):
        return ""
    v = html.unescape(re.sub(r"<[^>]*>", " ", v))
    v = " ".join(CONTROL.sub(" ", v).split())
    return v if len(v) <= most else v[:most - 1].rstrip() + "…"


def web(v):
    """An http(s) address, else ""."""
    v = v.strip() if isinstance(v, str) else ""
    return v if len(v) <= 500 and re.match(r"^https?://[^\s<>\"'`]+$", v, re.I) else ""


def fetch(where, body=None):
    """JSON from an address (POSTed `body`, if any) or a file."""
    if where.startswith(("https://", "http://")):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(where, data=data, headers={"user-agent": "nami-site", **({"content-type": "application/json"} if data else {})})
        with urllib.request.urlopen(req, timeout=300) as r:
            return json.loads(r.read(256 << 20))
    with open(where, "rb") as f:
        return json.load(f)


def previous(kind, of=list):
    """The live search's file of `kind`, as it is: kept when a new one can't be made."""
    try:
        old = json.loads(get(f"{source}/search/live"))
        name = old.get(kind)
        if not (isinstance(name, str) and re.fullmatch(rf"{kind}-[0-9a-f]{{12}}\.json", name)):
            return []
        rows = json.loads(get(f"{source}/search/{old['v']}/{name}"))
        return rows if isinstance(rows, of) else of()
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return of()


def cask_icons():
    """{token: sha256} of the casks' icons a Mac's catalog names."""
    named = {}
    for system, _, _, index in catalogs:
        if not system.endswith("-darwin"):
            continue
        entry_ = index.get("nami:cask-icons")
        for k in ("cask_icons_later", "cask_icons"):
            got = entry_.get(k) if isinstance(entry_, dict) else None
            for t, sha in (got if isinstance(got, dict) else {}).items():
                if isinstance(t, str) and TOKEN.match(t) and isinstance(sha, str) and SHA.match(sha):
                    named[t] = sha
    return named


def casks():
    """Homebrew's casks, as the search has them (above)."""
    listed = fetch(os.environ.get("HOMEBREW_CASKS", "https://formulae.brew.sh/api/cask.json"))
    if not isinstance(listed, list):
        raise ValueError("Homebrew's casks aren't a list")
    try:
        counts = fetch(os.environ.get("HOMEBREW_INSTALLS", "https://formulae.brew.sh/api/analytics/cask-install/365d.json"))
        installs = {}
        for item in counts.get("items") or [] if isinstance(counts, dict) else []:
            if isinstance(item, dict) and isinstance(item.get("cask"), str):
                try:
                    installs[item["cask"]] = int(str(item.get("count", "0")).replace(",", ""))
                except ValueError:
                    pass
    except (OSError, ValueError) as e:
        print(f"package search: no Homebrew install counts ({e}); casks by name")
        installs = {}
    icons = cask_icons()
    rows = {}
    for c in listed:
        if not isinstance(c, dict) or c.get("disabled") is True:
            continue
        token = c.get("token")
        if not (isinstance(token, str) and TOKEN.match(token)) or token in rows:
            continue
        names = c.get("name")
        name = plain(names[0] if isinstance(names, list) and names else names, 100) or token
        rows[token] = [token, name, plain(c.get("desc"), 300), plain(c.get("version"), 64), web(c.get("homepage")), icons.get(token, ""), 1 if c.get("deprecated") is True else 0]
    return sorted(rows.values(), key=lambda r: (-installs.get(r[0], 0), r[0]))


def flathub():
    """Flathub's apps, as the search has them (above)."""
    api = os.environ.get("FLATHUB_API", "https://flathub.org/api/v2").rstrip("/")
    online = api.startswith(("https://", "http://"))
    apps, order_, icon_at = {}, {}, {}

    def take(h, app_id=None):
        if not isinstance(h, dict):
            return
        i = app_id or h.get("app_id") or h.get("id")
        kind = h.get("type")
        if not (isinstance(i, str) and len(i) <= 255 and FLATHUB_ID.match(i)) or i in apps:
            return
        if kind not in (None, "desktop-application", "desktop") or h.get("isEol") is True or h.get("is_eol") is True:
            return
        urls = h.get("urls") if isinstance(h.get("urls"), dict) else {}
        apps[i] = [i, plain(h.get("name"), 100) or i, plain(h.get("summary"), 300), web(urls.get("homepage") or h.get("homepage"))]
        if isinstance(h.get("icon"), str):
            icon_at[i] = h["icon"]
        n = h.get("installs_last_month")
        order_[i] = n if isinstance(n, int) and not isinstance(n, bool) else 0

    # Its search, every page (an empty query is every app).
    page, pages = 1, 1
    while page <= min(pages, 100):
        got = fetch(f"{api}/search", {"query": "", "hits_per_page": 250, "page": page}) if online else fetch(f"{api}/search-{page}.json")
        if not isinstance(got, dict) or not isinstance(got.get("hits"), list) or not got["hits"]:
            break
        for h in got["hits"]:
            take(h)
        total = got.get("totalPages")
        pages = total if isinstance(total, int) else page + 1
        page += 1
    # The apps the search left out (it stops at so many), one by one.
    try:
        ids = fetch(f"{api}/appstream?filter=apps" if online else f"{api}/appstream.json")
    except (OSError, ValueError) as e:
        print(f"package search: Flathub's list of apps can't be fetched ({e}); its search's alone")
        ids = []
    missing = [i for i in ids if isinstance(i, str) and len(i) <= 255 and FLATHUB_ID.match(i) and i not in apps][:5000] if isinstance(ids, list) else []

    def one(i):
        try:
            return i, fetch(f"{api}/appstream/{i}" if online else f"{api}/appstream/{i}.json")
        except (OSError, ValueError):
            return i, None
    with ThreadPoolExecutor(8) as pool:
        for i, h in pool.map(one, missing):
            take(h, i)
    # Each one's version and (where the API named none) its icon, from Flathub's appstream.
    try:
        listed = appstream(os.environ.get("FLATHUB_APPSTREAM", "https://dl.flathub.org/repo/appstream/x86_64/appstream.xml.gz"))
    except (OSError, ValueError, ET.ParseError, EOFError) as e:
        print(f"package search: Flathub's appstream can't be read ({e}); its apps without versions")
        listed = {}
    for i, row in apps.items():
        version, icon, homepage = listed.get(i, ("", "", ""))
        row[3] = row[3] or homepage
        row.append(version)
        icon_at.setdefault(i, icon)
    icons = flathub_icons(icon_at) if os.environ.get("FLATHUB_ICONS") else {}
    for i, row in apps.items():
        row.append(icons.get(i, ""))
    return sorted(apps.values(), key=lambda r: (-order_.get(r[0], 0), r[1].lower(), r[0]))


AUR_NAME = re.compile(r"^[a-z0-9@._+-]{1,128}$")


def aur():
    """The AUR's packages' names, as the search has them (above): the file's text."""
    data = get(os.environ.get("AUR_META", "https://aur.archlinux.org/packages-meta-v1.json.gz"))
    if data[:2] == b"\x1f\x8b":
        data = gzip.decompress(data)
    listed = json.loads(data)
    if not isinstance(listed, list):
        raise ValueError("the AUR's packages aren't a list")
    rows = {}
    for p in listed:
        name = p.get("Name") if isinstance(p, dict) else None
        if not (isinstance(name, str) and AUR_NAME.match(name)):
            continue
        votes = p.get("NumVotes")
        votes = votes if isinstance(votes, int) and not isinstance(votes, bool) and votes > 0 else 0
        rows[name] = name + (f"\t{votes or ''}\to" if p.get("OutOfDate") else f"\t{votes}" if votes else "")
        aur_homepages[name] = web(p.get("URL"))
    return "\n".join(rows[n] for n in sorted(rows))


def appstream(where):
    """{id: (version, icon address, homepage)} from Flathub's appstream (its XML, gzipped or
    not): the newest stable release's version, the 128-pixel remote icon, and its homepage
    (for the apps Flathub's API gives none)."""
    if where.startswith(("https://", "http://")):
        req = urllib.request.Request(where, headers={"user-agent": "nami-site"})
        with urllib.request.urlopen(req, timeout=300) as r:
            data = r.read(512 << 20)
    else:
        with open(where, "rb") as f:
            data = f.read()
    if data[:2] == b"\x1f\x8b":
        data = gzip.decompress(data)
    out = {}
    for _, el in ET.iterparse(io.BytesIO(data)):
        if el.tag != "component":
            continue
        i = (el.findtext("id") or "").strip()
        i = i[:-len(".desktop")] if i.endswith(".desktop") else i
        if FLATHUB_ID.match(i) and len(i) <= 255:
            newest, version = -1, ""
            for rel in el.iterfind("releases/release"):
                if rel.get("type", "stable") != "stable":
                    continue
                try:
                    when = int(rel.get("timestamp") or 0)
                except ValueError:
                    when = 0
                if when > newest and plain(rel.get("version"), 64):
                    newest, version = when, plain(rel.get("version"), 64)
            icon = ""
            for ic in el.iterfind("icon"):
                if ic.get("type") == "remote" and ic.get("width") == "128" and ic.text:
                    icon = ic.text.strip()
            homepage = next((web(u.text or "") for u in el.iterfind("url") if u.get("type") == "homepage"), "")
            out.setdefault(i, (version, icon, homepage))
        el.clear()
    return out


PNG = b"\x89PNG\r\n\x1a\n"
MEDIA = "https://dl.flathub.org/media/"


def png_size(data):
    """A PNG's width and height (its IHDR), or None if it isn't one."""
    if not data.startswith(PNG) or len(data) < 33 or data[12:16] != b"IHDR":
        return None
    return struct.unpack(">II", data[16:24])


def flathub_icons(icon_at):
    """{id: sha256} of the apps' icons, each written to FLATHUB_ICONS/<sha256>: a PNG of
    16 to 512 pixels under 1 MB, from Flathub's media alone (as the casks' are checked)."""
    objects = os.environ["FLATHUB_ICONS"]
    os.makedirs(objects, exist_ok=True)
    media = os.environ.get("FLATHUB_MEDIA", MEDIA)
    cache = os.environ.get("ICON_CACHE") or os.path.join(os.path.expanduser("~"), ".cache", "nami-site", "flathub-icons")
    os.makedirs(cache, exist_ok=True)

    def one(item):
        i, url = item
        if not (isinstance(url, str) and url.startswith(MEDIA) and re.match(r"^[A-Za-z0-9._/@+-]+\.png$", url[len(MEDIA):]) and ".." not in url):
            return i, ""
        kept = os.path.join(cache, hashlib.sha256(url.encode()).hexdigest())
        try:
            with open(kept, "rb") as f:
                data = f.read()
        except OSError:
            try:
                at = media + url[len(MEDIA):]
                if at.startswith(("https://", "http://")):
                    req = urllib.request.Request(at, headers={"user-agent": "nami-site"})
                    with urllib.request.urlopen(req, timeout=60) as r:
                        data = r.read((1 << 20) + 1)
                else:
                    with open(at, "rb") as f:
                        data = f.read((1 << 20) + 1)
            except OSError:
                return i, ""
            with open(kept + ".part", "wb") as f:
                f.write(data)
            os.replace(kept + ".part", kept)
        size = png_size(data)
        if len(data) > 1 << 20 or not size or not all(16 <= n <= 512 for n in size):
            return i, ""
        sha = hashlib.sha256(data).hexdigest()
        obj = os.path.join(objects, sha)
        if not os.path.exists(obj):
            with open(obj + ".part", "wb") as f:
                f.write(data)
            os.replace(obj + ".part", obj)
        return i, sha
    with ThreadPoolExecutor(16) as pool:
        return {i: sha for i, sha in pool.map(one, icon_at.items()) if sha}


def order(a):
    p = entry[a]
    app = bool(p.get("apps"))
    return (not (a in pages or app), -(p.get("popularity") or 0), a.count("."), a.lower())


attrs = sorted(entry, key=order)
names, about, versions = [], [], []
for i, a in enumerate(attrs):
    p, on = entry[a], where[a]
    version = version_of(p.get("name", ""))
    flags = (str(on) if on != every else "") + ("a" if p.get("apps") or a in pages else "") + ("u" if p.get("unfree") else "") + ("b" if p.get("uncached") else "") + ("n" if p.get("publisher") and not p.get("source") else "")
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
live = {"v": v, "platforms": " ".join(system for system, _, _, _ in catalogs), "count": len(names)}
shared = community()
if shared:
    text = json.dumps(shared, separators=(",", ":"), ensure_ascii=False)
    live["community"] = f"community-{hashlib.sha256(text.encode()).hexdigest()[:12]}.json"
    write(os.path.join(folder, live["community"]), text)
    for name, t in texts.items():
        write(os.path.join(folder, name), t)
listed_rows = {}
for kind, made in (("homebrew", casks), ("flathub", flathub)):
    try:
        rows = made()
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as e:
        print(f"package search: {kind} can't be fetched ({e}); keeping the live search's")
        rows = previous(kind)
    if rows:
        text = json.dumps(rows, separators=(",", ":"), ensure_ascii=False)
        live[kind] = f"{kind}-{hashlib.sha256(text.encode()).hexdigest()[:12]}.json"
        write(os.path.join(folder, live[kind]), text)
    found[kind] = len(rows)
    listed_rows[kind] = rows
try:
    listed = aur()
except (OSError, ValueError, KeyError, TypeError, AttributeError, EOFError) as e:
    print(f"package search: the AUR's packages can't be fetched ({e}); keeping the live search's")
    listed = previous("aur", str)
    aur_homepages.clear()
if listed:
    text = json.dumps(listed)
    live["aur"] = f"aur-{hashlib.sha256(text.encode()).hexdigest()[:12]}.json"
    write(os.path.join(folder, live["aur"]), text)
    found["aur"] = listed.count("\n") + 1
# The same program from more than one source (packaging/same_program.py).
same = same_program.groups(
    [same_program.nixpkgs(a, pages.get(a, {}).get("title", ""), clean(entry[a].get("homepage"))) for a in attrs],
    [same_program.flathub(r[0], r[1], r[3]) for r in listed_rows.get("flathub", []) if isinstance(r, list) and len(r) > 3],
    [same_program.cask(r[0], r[1], r[4]) for r in listed_rows.get("homebrew", []) if isinstance(r, list) and len(r) > 4],
    [same_program.aur(n, u) for n, u in aur_homepages.items()],
    None if aur_homepages else same_program.carry(previous("same", str)))
if same:
    text = json.dumps(same_program.text(same))
    live["same"] = f"same-{hashlib.sha256(text.encode()).hexdigest()[:12]}.json"
    write(os.path.join(folder, live["same"]), text)
# How many each other source has, for the page's counts (nixpkgs' is "count").
others_ = {k: n for k, n in (("community", sum(1 for e in shared if not e.get("under"))), ("homebrew", found["homebrew"]), ("flathub", found["flathub"]), ("aur", found["aur"])) if n}
if others_:
    live["counts"] = others_
write(os.path.join(out, "live"), json.dumps(live))
counts = ", ".join(f"{sum(1 for a in attrs if where[a] & bit):,} on {system}" for system, bit, _, _ in catalogs)
print(f"package search {v}: {len(names):,} packages ({counts}), {len(pages)} with an app page, {len(shared)} community packages, {found['homebrew']:,} casks, {found['flathub']:,} Flathub apps, {found['aur']:,} AUR packages, {len(same):,} programs from more than one source")
