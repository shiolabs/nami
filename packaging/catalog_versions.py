"""What the site says of a package's versions, from a published catalog: its
version (as nami's query::version_of) and the newest release line before it
(as the window has it). packaging/apps-data.py has them on the app pages,
packaging/packages-data.py in the package search's apps.json, which the app
pages load for the live catalog's.

A catalog is read from a published site's folder or from its address (get).
"""
import hashlib
import json
import urllib.request
from concurrent.futures import ThreadPoolExecutor


def get(where):
    """A file of the site: from its address, or from the folder."""
    if where.startswith(("https://", "http://")):
        req = urllib.request.Request(where, headers={"user-agent": "nami-site"})
        with urllib.request.urlopen(req, timeout=300) as r:
            return r.read()
    with open(where, "rb") as f:
        return f.read()


def bare(v):
    """26.8.0.3-wrapped -> 26.8.0.3."""
    for s in ("-wrapped", "-unwrapped"):
        v = v.removesuffix(s)
    return v


def version_of(name):
    """firefox-150.0.1 -> 150.0.1."""
    for i, c in enumerate(name):
        if c == "-" and name[i + 1:i + 2].isdigit():
            return bare(name[i + 1:])
    return ""


def line_of(v):
    """3.2.6 -> 3.2: the release line a version is of."""
    parts = v.replace("-", ".").split(".")
    return ".".join(parts[:2]) if len(parts) > 1 else v


def vkey(v):
    return [(int("".join(c for c in p if c.isdigit()) or 0), p) for p in v.replace("-", ".").split(".")]


def shard_of(attr):
    return hashlib.sha256(attr.encode()).hexdigest()[:3]


def histories(menu, attrs):
    """{attr: its earlier versions} from the catalog's versions/<shard>.json
    (menu: the catalog's folder or address), [] for an attr without; the
    shards are fetched side by side, as an address has them one at a time."""
    def shard(s):
        try:
            return s, json.loads(get(f"{menu}/versions/{s}.json"))
        except (OSError, ValueError):
            return s, {}
    with ThreadPoolExecutor(32) as pool:
        shards = dict(pool.map(shard, sorted({shard_of(a) for a in attrs})))
    return {a: [bare(v[0]) for v in shards[shard_of(a)].get(a, [])] for a in attrs}


def older(history, current):
    """The newest release line before the current one, and its newest
    version: ["3.0", "3.0.8"]; None if it has had no other."""
    now = line_of(current)
    lines = {}
    for v in history:
        l = line_of(v)
        if l != now and vkey(l) < vkey(now) and (l not in lines or vkey(v) > vkey(lines[l])):
            lines[l] = v
    if not lines:
        return None
    l = max(lines, key=vkey)
    return [l, lines[l]]
