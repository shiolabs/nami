#!/usr/bin/env python3
"""One row of tests/aur-batch.sh's report: what `nami install --yes aur:<name>#approved=...` came to.

usage: aur-classify.py <name> <exit code> <seconds> <nami version> <log>
Prints a JSON object: name, result (ok/failed), class, reason (one line), seconds, version, date.
The classes, in the order they're looked for (the first that fits):
  (ok: built with nixpkgs' libraries; built-on-arch: with makepkg on Arch Linux, with Arch's
  libraries, after nixpkgs' didn't; fails-on-arch: neither built it)
  timeout, fails-on-arch, aur-missing, not-x86_64, kernel, vcs, dep-not-found, arch-fallback, source-fetch,
  network-in-build, library-check, build-error, other
"""
import datetime
import json
import re
import sys

NETWORK = [
    r"dial tcp", r"proxy\.golang\.org", r"Could not resolve host", r"Couldn't resolve host",
    r"Temporary failure in name resolution", r"getaddrinfo", r"ENOTFOUND", r"EAI_AGAIN",
    r"npm ERR! (code|network) E", r"npm error (code|network) E", r"failed to get .* as a dependency",
    r"failed to download from", r"spurious network error", r"NewConnectionError",
    r"Failed to establish a new connection", r"Network is unreachable", r"Name or service not known",
    r"no such host", r"unable to access 'https?://", r"could not resolve", r"Failed to connect to",
    r"YN0001:.*(fetch|request)", r"ERR_PNPM_META_FETCH_FAIL", r"gradle.*Could not (GET|resolve)",
    r"Could not download", r"FetchError", r"pip.*Could not find a version that satisfies",
    r"failed to load source for dependency", r"Unable to update registry", r"go: downloading",
    r"cargo.*Updating crates\.io index", r"Downloading crates \.\.\.", r"error sending request for url",
    r"bun install.*(ConnectionRefused|fetch)", r"ConnectionRefused",
]

LANG_HINTS = [
    ("go", [r"go: ", r"go\.mod", r"GOPATH", r"GOFLAGS"]),
    ("cargo", [r"cargo", r"crates\.io", r"Cargo\.lock"]),
    ("npm", [r"npm ", r"yarn", r"pnpm", r"node_modules", r"package-lock", r"bun "]),
    ("pip", [r"pip ", r"setuptools", r"pyproject", r"python -m build"]),
    ("gradle", [r"gradle"]),
]


def first(pattern, text, group=0):
    m = re.search(pattern, text, re.M)
    return m.group(group).strip() if m else None


def clip(s, n=240):
    """One line of at most n characters. A longer one ends at its last whole clause (before a
    `. `, `; `, `, ` or `: ` outside brackets and quotes, in the second half), else at its last whole word
    outside brackets, else at its last whole word, with "…"."""
    s = " ".join(s.split())
    s = s[len("error: "):] if s.startswith("error: ") else s
    if len(s) <= n:
        return s
    head, depth, clauses, words = s[: n - 1], 0, [], []
    for i, ch in enumerate(head):
        if ch == " " and depth <= 0:
            words.append(i)
            if head[i - 1] in ".;,:" and i - 1 >= n // 2:
                clauses.append(i - 1)
        depth = max(0, depth + (ch in "([{<‘") - (ch in ")]}>’"))
    if clauses:
        return head[:clauses[-1]]
    at = words[-1] if words and words[-1] >= n // 3 else head.rfind(" ")
    return (head[:at] if at >= n // 3 else head).rstrip(".;,: ") + "…"


def build_reason(text):
    """The build log's own words: the last error-looking line."""
    tail = text.split("----- ", 1)[-1] if "----- " in text else text
    lines = [l for l in tail.splitlines() if l.strip()]
    for pat in [r"\berror(\[E\d+\])?:", r"\bERROR\b", r"\bError\b", r"fatal", r"not found", r"No such file", r"failed"]:
        hits = [l for l in lines if re.search(pat, l)]
        if hits:
            return hits[-1]
    return lines[-1] if lines else "the build failed"


def classify(code, text):
    out = text.split("----- ", 1)[0]
    # What nami said went wrong: its error line and what follows it; else all it said.
    at = out.rfind("\nerror: ")
    said = out[at + 1:] if at >= 0 else out
    if code in (124, 137):
        return "timeout", "didn't finish within the time limit"
    if "doesn't fetch a git repo that big" in said:
        return "too-big", first(r"\S+ is over \d+ GB of git history", said) or "a git repo too big to fetch"
    m = re.search(r"nor with makepkg on Arch Linux \((.*)\); nothing was installed", said, re.S)
    if m:
        return "fails-on-arch", m.group(1)
    if re.search(r"the AUR has no package called", said):
        return "aur-missing", first(r"the AUR has no package called \S+", said)
    if re.search(r"is built for .*, not x86_64|32-bit \(multilib\) packages", said):
        return "not-x86_64", first(r"\S+ is built for .*, not x86_64", said) or "one of Arch's 32-bit (multilib) packages"
    if "follows a branch" in said:
        return "vcs", first(r"builds from \S+ \(([^)]*)\)", said, 1) or "a VCS source"
    if "is a Linux kernel" in said:
        return "kernel", "a Linux kernel: nami doesn't change how the computer starts"
    m = re.search(r"needs (\S+), which nami can't find", said)
    if m:
        return "dep-not-found", m.group(1)
    if re.search(r"asking archlinux\.org|(making|fetching|reading) Arch's|Arch's \S+ needs itself|Arch's .* isn't|archive\.archlinux\.org.*(isn't|failed|error)|signature", said) and not re.search(r"didn't build; nothing", said):
        return "arch-fallback", first(r"^error: .*$", said) or first(r"^.*Arch's.*$", said)
    if re.search(r"isn't the file .* names|changed since nami\.lock|fetching https?://|fetching ftp|isn't in its AUR repo|HTTP status|status code (4|5)\d\d", said) and "didn't build" not in said:
        return "source-fetch", first(r"^.*(isn't the file|changed since|fetching|isn't in its AUR repo|status).*$", said)
    if re.search(r"which neither nixpkgs nor Arch's packages have|can't run here: .* can't be found", said):
        return "library-check", first(r"needs .*, which neither nixpkgs nor Arch's packages have|can't run here: .* can't be found", said)
    if re.search(r"didn't build|build failed|making .* programs run here|failed to build", said):
        for pat in NETWORK:
            if re.search(pat, text):
                lang = "unknown"
                for name, pats in LANG_HINTS:
                    if any(re.search(p, text, re.I) for p in pats):
                        lang = name
                        break
                return "network-in-build", f"{lang}: {first('^.*(' + pat + ').*$', text)}"
        return "build-error", build_reason(text)
    lines = [l for l in said.splitlines() if l.strip()]
    for l in reversed(lines):
        if re.search(r"error|can't|isn't|failed|nothing was installed", l, re.I):
            return "other", l
    return "other", lines[-1] if lines else "no output"


def main():
    name, code, secs, version, log = sys.argv[1:6]
    code = int(code)
    try:
        text = open(log, errors="replace").read()
    except OSError:
        text = ""
    extra = {}
    if code == 0:
        cls, reason = "ok", "builds with nami"
        # Built on Arch Linux, with Arch's libraries, after nixpkgs' didn't: how, and why.
        m = re.search(r"built with makepkg on Arch Linux \(archive of ([0-9-]+)\), with (\d+) of Arch's packages as its libraries: (\d+) MB", text)
        if m:
            cls = "built-on-arch"
            reason = first(r"nixpkgs' libraries didn't build it: (.*)$", text, 1) or "nixpkgs' libraries didn't build it"
            extra = {"arch": {"date": m.group(1), "packages": int(m.group(2)), "mb": int(m.group(3))}}
    else:
        cls, reason = classify(code, text)
    print(json.dumps({**extra, **{
        "name": name,
        "result": "ok" if code == 0 else "failed",
        "class": cls,
        "reason": clip(reason or ""),
        "seconds": int(secs),
        "version": version,
        "date": datetime.date.today().isoformat(),
    }}))


if __name__ == "__main__":
    main()
