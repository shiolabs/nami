"""Which packages of the search's sources are the same program (packaging/packages-data.py's
search/<v>/same-<hash>.json): nixpkgs' spotify, flathub:com.spotify.Client, cask:spotify and
aur:spotify are one program, which the search shows once with each source's mark.

Careful: a wrong merge is worse than none, so two packages are the same program only when
  - their names agree (below) and their homepages are the same site (spotify.com and
    www.spotify.com/us; mozilla.com and mozilla.org; on a code host or a package registry
    the same project: github.com/<owner>/<repo>), or
  - their homepages are the very same address (scheme, www. and a trailing / aside) and
    their names or their titles agree (vscode, "Visual Studio Code" and
    cask:visual-studio-code, "Microsoft Visual Studio Code": a title of two words or more
    inside the other, word for word).
A package's names: nixpkgs' attribute (top-level ones alone: python313Packages.x is no
program of its own) and its app page's title as a name (Visual Studio Code:
visual-studio-code); a cask's token; a Flathub app's id's last part (org.mozilla.firefox:
firefox; not a word that says nothing, com.spotify.Client) and its title as a name; an AUR
package's name, and without -bin (the same program, ready-built). Never a channel or build of
its own: a cask with @ (firefox@nightly), an AUR -git package.
Each program has at most one package from each source: nixpkgs, Flathub, Homebrew, the AUR,
grouped in that order (each source's matched against every package of a group so far, so the
AUR's visual-studio-code-bin joins vscode through cask:visual-studio-code). A package that
fits more than one group goes with the one it fits best; when two fit as well, with neither;
the same when two of a source fit one group as well.

The file: one JSON string, a line per program, its packages' addresses TAB-separated in the
sources' order (nixpkgs' attribute, flathub:<id>, cask:<token>, aur:<name>).

usage (by hand, from the search's files and the AUR's list):
  python3 -I packaging/same_program.py <search/<v> dir> <packages-meta-v1.json[.gz]> > same.json
"""
import re
from urllib.parse import urlsplit

# Code hosts and package registries: a project is a path on them (github.com/<owner>/<repo>).
PROJECT_HOSTS = {
    "github.com", "gitlab.com", "codeberg.org", "bitbucket.org", "git.sr.ht", "sr.ht", "sourceforge.net",
    "gitlab.gnome.org", "invent.kde.org", "gitlab.freedesktop.org", "salsa.debian.org", "launchpad.net",
    "pypi.org", "pypi.python.org", "crates.io", "npmjs.com", "www.npmjs.com", "rubygems.org", "hackage.haskell.org",
    "cran.r-project.org", "melpa.org", "pkg.go.dev", "metacpan.org", "packagist.org", "hex.pm", "opam.ocaml.org",
    "flathub.org", "snapcraft.io", "aur.archlinux.org", "apps.gnome.org", "apps.kde.org", "f-droid.org",
    "addons.mozilla.org", "marketplace.visualstudio.com", "chromewebstore.google.com", "nixos.org",
}
# Hosts each person or project has a name under (<owner>.github.io/<repo>).
PERSONAL = (".github.io", ".gitlab.io", ".codeberg.page", ".netlify.app", ".vercel.app", ".pages.dev", ".blogspot.com")
SECOND_LEVEL = {"co", "com", "org", "net", "ac", "gov", "edu", "ne", "or", "go"}
# A Flathub id's last part that names no program.
VAGUE = {"client", "app", "application", "desktop", "gui", "main", "launcher", "browser", "editor", "player", "viewer", "studio"}


def homepage(url):
    """(its address, its site), or ("", "") for no http(s) address."""
    url = (url or "").strip().split()[0] if (url or "").strip() else ""
    if not re.match(r"^https?://", url, re.I):
        return "", ""
    try:
        parts = urlsplit(url)
        host = (parts.hostname or "").lower().rstrip(".")
    except ValueError:
        return "", ""
    if not host or "." not in host:
        return "", ""
    host = host[4:] if host.startswith("www.") else host
    path = re.sub(r"/(index\.(html?|php))?$", "", parts.path.lower().rstrip("/")).rstrip("/")
    segs = [s for s in path.split("/") if s]
    if host in PROJECT_HOSTS or host.replace("www.", "") in PROJECT_HOSTS:
        # The project, not the host: two path parts (sourceforge.net/projects/<name>, github.com/<o>/<r>).
        if len(segs) < 2 and not (host == "melpa.org" and parts.fragment):
            return host + path, ""  # the host's own page, or an owner's: no project
        site = host + "/" + "/".join(segs[:2])
        return host + path, site
    if host.endswith(PERSONAL):
        return host + path, host + ("/" + segs[0] if segs else "")
    labels = host.split(".")
    if len(labels) >= 3 and labels[-2] in SECOND_LEVEL and len(labels[-1]) == 2:
        site = labels[-3]
    else:
        site = labels[-2]
    return host + path, site


def slug(title):
    """A title as a name: Visual Studio Code -> visual-studio-code."""
    return "-".join(re.findall(r"[a-z0-9+]+", (title or "").lower()))


def title_words(title):
    return re.findall(r"[a-z0-9+]+", (title or "").lower())


def titles_agree(a, b):
    """The same title, or one of two words or more inside the other, word for word."""
    a, b = title_words(a), title_words(b)
    if not a or not b:
        return False
    if a == b:
        return True
    short, long_ = (a, b) if len(a) < len(b) else (b, a)
    if len(short) < 2:
        return False
    return any(long_[k:k + len(short)] == short for k in range(len(long_) - len(short) + 1))


SOURCES = ("nixpkgs", "flathub", "cask", "aur")


class Pkg:
    __slots__ = ("source", "address", "names", "own", "title", "home", "site")

    def __init__(self, source, address, names, own, title, url):
        self.source, self.address, self.names, self.own, self.title = source, address, names, own, title
        self.home, self.site = homepage(url)


def nixpkgs(attr, title, url):
    """A nixpkgs package, or None for one that's no program of its own (python313Packages.x)."""
    if "." in attr:
        return None
    own = attr.lower()
    names = {own} | ({slug(title)} if slug(title) else set())
    return Pkg("nixpkgs", attr, names, own, title, url)


def flathub(app_id, title, url):
    last = app_id.rsplit(".", 1)[-1].lower()
    names = {slug(title)} if slug(title) else set()
    if last not in VAGUE:
        names.add(last)
    return Pkg("flathub", f"flathub:{app_id}", names, last, title, url)


def cask(token, title, url):
    if "@" in token:
        return None
    return Pkg("cask", f"cask:{token}", {token}, token, title, url)


def aur(name, url):
    if name.endswith(("-git", "-hg", "-svn", "-bzr", "-nightly", "-beta", "-dev")):
        return None
    names = {name} | ({name[:-4]} if name.endswith("-bin") and len(name) > 4 else set())
    return Pkg("aur", f"aur:{name}", names, name, "", url)


def fit(a, b):
    """How well two packages fit as one program: 0 not at all."""
    name = bool(a.names & b.names)
    same_home = bool(a.home) and a.home == b.home
    same_site = bool(a.site) and a.site == b.site
    if not ((name and same_site) or (same_home and (name or titles_agree(a.title, b.title)))):
        return 0
    return 2 * name + 2 * same_home + same_site + (a.own == b.own) + titles_agree(a.title, b.title)


def groups(nix, flat, casks, aurs, carried=None):
    """The programs with packages from more than one source: lists of addresses, in SOURCES' order.
    Each argument a list of Pkg (or None, left out). `carried`: {address: an AUR package's address}
    from the last file (carry()), for when the AUR's list (with its homepages) couldn't be had."""
    out = [[p] for p in nix if p]
    by_name, by_home = {}, {}

    def index(g, p):
        for n in p.names:
            by_name.setdefault(n, []).append(g)
        if p.home:
            by_home.setdefault(p.home, []).append(g)
    for g, (p,) in enumerate(out):
        index(g, p)
    for pkgs in (flat, casks, aurs):
        pkgs = [p for p in pkgs if p]
        # Each package's best group, when one is best.
        best = {}
        for p in pkgs:
            near = {g for n in p.names for g in by_name.get(n, ())} | set(by_home.get(p.home, ()) if p.home else ())
            scores = sorted(((max(fit(p, m) for m in out[g]), g) for g in near), reverse=True)
            scores = [s for s in scores if s[0]]
            if scores and (len(scores) == 1 or scores[0][0] > scores[1][0]):
                best.setdefault(scores[0][1], []).append((scores[0][0], p))
        taken = set()
        for g, fits in best.items():
            fits.sort(key=lambda f: -f[0])
            if len(fits) == 1 or fits[0][0] > fits[1][0]:
                out[g].append(fits[0][1])
                taken.add(fits[0][1].address)
        # The rest: programs of their own, for the next sources' to join.
        for p in pkgs:
            if p.address not in taken:
                out.append([p])
                index(len(out) - 1, p)
        for g, fits in best.items():
            for _, p in fits:
                if p.address in taken:
                    index(g, p)
    found = [[p.address for p in g] for g in out]
    if carried:
        for g in found:
            more = {carried[a] for a in g if a in carried}
            if len(more) == 1 and not any(a.startswith("aur:") for a in g):
                g.append(more.pop())
    return [g for g in found if len(g) > 1]


def carry(text):
    """{address: its AUR package's address} from a file's text, as text() writes it."""
    out = {}
    for line in (text or "").split("\n"):
        g = line.split("\t")
        theirs = [a for a in g if a.startswith("aur:")]
        if len(theirs) == 1:
            for a in g:
                if a != theirs[0]:
                    out[a] = theirs[0]
    return out


def text(found):
    return "\n".join("\t".join(g) for g in found)


if __name__ == "__main__":
    import gzip
    import json
    import os
    import sys
    folder, meta = sys.argv[1], sys.argv[2]
    live = json.load(open(os.path.join(folder, "..", "live")))
    rows = [l.split("\t") for l in json.load(open(os.path.join(folder, "names.json"))).split("\n")]
    homes = [l.split("\t")[1] if "\t" in l else "" for l in json.load(open(os.path.join(folder, "about.json"))).split("\n")]
    nix = [nixpkgs(r[0], r[4] if len(r) > 4 else "", homes[i]) for i, r in enumerate(rows)]
    flat = [flathub(r[0], r[1], r[3]) for r in json.load(open(os.path.join(folder, live["flathub"])))]
    casks = [cask(r[0], r[1], r[4]) for r in json.load(open(os.path.join(folder, live["homebrew"])))]
    data = open(meta, "rb").read()
    listed = json.loads(gzip.decompress(data) if data[:2] == b"\x1f\x8b" else data)
    aurs = [aur(p["Name"], p.get("URL") or "") for p in listed if isinstance(p, dict) and isinstance(p.get("Name"), str)]
    print(json.dumps(text(groups(nix, flat, casks, aurs))))
