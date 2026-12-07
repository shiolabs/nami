"""The repos the community packages' list is made from: public GitHub repos with the
topic nami-packages (or, for now, nami-recipes, its first name), each at its default branch's newest commit, its files unpacked
for `nami catalog community` to read, build and check (packaging/community-update.sh).

  repos.json  [{"repo": "owner/name", "commit": "<40 hex>", "committed": "2026-12-01",
                "stars": 12, "license": "MIT" | null, "description": "..." | null,
                "dir": "<its files>" | null}]

A repo at the same commit as in the list before (--previous) gets no "dir": it isn't
downloaded, and its entries stay as they were. Forks, archived and private repos, and
repos bigger than MAX_KB, are left out.

GitHub's API, gently: the search asks for a page every SEARCH_PAUSE seconds (its limit is
30 a minute with a token), and every request waits when GitHub says the hour's allowance
is used up. GITHUB_TOKEN (on GitHub's runners: the workflow's own token, which reads
public repos only) is used when it's set; nothing else is.

For tests, --fixture <dir> reads <dir>/search.json (GitHub's search answer, items only)
and each repo's files from <dir>/<owner>-<name>/, and asks GitHub nothing.

usage: python3 -I packaging/community-discover.py --out <dir> [--previous community.json]
                  [--fixture <dir>] [--max-repos N]
"""
import argparse
import io
import json
import os
import shutil
import sys
import tarfile
import time
import urllib.error
import urllib.request

API = "https://api.github.com"
# The topic, and its first name, still taken for now.
TOPICS = ["nami-packages", "nami-recipes"]
SEARCH_PAUSE = 2.5
MAX_KB = 50_000
MAX_REPOS = 1000


def request(url, accept="application/vnd.github+json"):
    headers = {"Accept": accept, "User-Agent": "nami-community-index", "X-GitHub-Api-Version": "2022-11-28"}
    token = os.environ.get("GITHUB_TOKEN")
    if token and url.startswith(API):
        headers["Authorization"] = "Bearer " + token
    for attempt in range(5):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=60) as r:
                left = r.headers.get("X-RateLimit-Remaining")
                if left is not None and int(left) < 5:
                    wait_until(r.headers.get("X-RateLimit-Reset"))
                return r.read()
        except urllib.error.HTTPError as e:
            if e.code in (403, 429) and (e.headers.get("X-RateLimit-Remaining") == "0" or e.headers.get("Retry-After")):
                if e.headers.get("Retry-After"):
                    time.sleep(min(int(e.headers["Retry-After"]), 300))
                else:
                    wait_until(e.headers.get("X-RateLimit-Reset"))
                continue
            if e.code >= 500 and attempt < 4:
                time.sleep(5 * (attempt + 1))
                continue
            raise
        except urllib.error.URLError:
            if attempt < 4:
                time.sleep(5 * (attempt + 1))
                continue
            raise
    raise RuntimeError("GitHub kept refusing " + url)


def wait_until(reset):
    if not reset:
        time.sleep(60)
        return
    wait = max(0, int(reset) - int(time.time())) + 2
    print(f"GitHub's allowance is used up: waiting {wait}s", file=sys.stderr)
    time.sleep(min(wait, 3700))


def search(max_repos):
    items, seen = [], set()
    for topic in TOPICS:
        for it in search_topic(topic, max_repos):
            if it["full_name"] not in seen:
                seen.add(it["full_name"])
                items.append(it)
        time.sleep(SEARCH_PAUSE)
    return items[:max_repos]


def search_topic(topic, max_repos):
    items, page = [], 1
    while len(items) < max_repos:
        q = f"topic:{topic} fork:true is:public"
        url = f"{API}/search/repositories?q={urllib.request.quote(q)}&sort=updated&per_page=100&page={page}"
        got = json.loads(request(url))
        items += got.get("items", [])
        if len(got.get("items", [])) < 100 or page * 100 >= min(got.get("total_count", 0), 1000):
            break
        page += 1
        time.sleep(SEARCH_PAUSE)
    return items[:max_repos]


def newest_commit(full, branch):
    sha = request(f"{API}/repos/{full}/commits/{urllib.request.quote(branch)}", accept="application/vnd.github.sha").decode().strip()
    meta = json.loads(request(f"{API}/repos/{full}/commits/{sha}"))
    return sha, meta.get("commit", {}).get("committer", {}).get("date", "")[:10]


def unpack(data, dest):
    """A codeload tarball, its top folder stripped; nothing outside dest, no links."""
    os.makedirs(dest, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as t:
        for m in t.getmembers():
            parts = m.name.split("/", 1)
            if len(parts) < 2 or not parts[1]:
                continue
            rel = os.path.normpath(parts[1])
            if rel.startswith("..") or os.path.isabs(rel) or not (m.isfile() or m.isdir()):
                continue
            # Only what the list reads: package folders.
            if not (rel == "packages" or rel.startswith("packages/") or rel.startswith("examples")):
                continue
            target = os.path.join(dest, rel)
            if m.isdir():
                os.makedirs(target, exist_ok=True)
                continue
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with t.extractfile(m) as src, open(target, "wb") as out:
                shutil.copyfileobj(src, out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--previous")
    ap.add_argument("--fixture")
    ap.add_argument("--max-repos", type=int, default=MAX_REPOS)
    a = ap.parse_args()
    before = {}
    if a.previous and os.path.exists(a.previous):
        for r in json.load(open(a.previous)).get("recipes", []):
            before[r["repo"]] = r["commit"]
    if a.fixture:
        items = json.load(open(os.path.join(a.fixture, "search.json")))
    else:
        items = search(a.max_repos)
    os.makedirs(a.out, exist_ok=True)
    found = []
    for it in items:
        full = it["full_name"]
        if it.get("private") or it.get("archived") or it.get("disabled") or it.get("size", 0) > MAX_KB:
            print(f"{full}: left out (private, archived or too big)", file=sys.stderr)
            continue
        try:
            if a.fixture:
                sha, committed = it["commit"], it.get("committed", "")
            else:
                sha, committed = newest_commit(full, it.get("default_branch") or "HEAD")
        except Exception as e:  # noqa: BLE001 - one repo's trouble leaves the rest
            print(f"{full}: left out ({e})", file=sys.stderr)
            continue
        entry = {
            "repo": full,
            "commit": sha,
            "committed": committed,
            "stars": it.get("stargazers_count", 0),
            "license": ((it.get("license") or {}).get("spdx_id") or None) if (it.get("license") or {}).get("spdx_id") != "NOASSERTION" else None,
            "description": it.get("description"),
            "dir": None,
        }
        if before.get(full) != sha:
            dest = os.path.join(a.out, full.replace("/", "-"))
            shutil.rmtree(dest, ignore_errors=True)
            if a.fixture:
                shutil.copytree(os.path.join(a.fixture, full.replace("/", "-")), dest)
            else:
                try:
                    unpack(request(f"https://codeload.github.com/{full}/tar.gz/{sha}"), dest)
                except Exception as e:  # noqa: BLE001
                    print(f"{full}: left out ({e})", file=sys.stderr)
                    continue
            entry["dir"] = os.path.abspath(dest)
        found.append(entry)
    with open(os.path.join(a.out, "repos.json"), "w") as f:
        json.dump(found, f, indent=1)
    print(f"{len(found)} repos ({sum(1 for e in found if e['dir'])} new or changed)")


if __name__ == "__main__":
    main()
