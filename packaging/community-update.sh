#!/bin/sh
# The community packages' list (menu/community.json): public GitHub repos with the topic
# nami-packages, each package read, built and checked, then the list signed with the catalog
# key and put next to the catalog's channels, where `nami search` finds it.
#
# How it runs: on GitHub's runners, daily (.github/workflows/community.yml), in three jobs.
#   STEP=discover no secrets, no one's code: finds the repos (packaging/community-discover.py,
#                 with the workflow's own read-only token) and leaves WORK/repos/repos.json and
#                 their files. Its repos.json goes to publish as it is (DISCOVERED).
#   STEP=test     no secrets: builds and checks each new or changed one with nami in a scratch
#                 store (`nami catalog community --build`), and leaves WORK/community.json.
#                 Packages are people's code: they're built in nami's sandbox and their
#                 checks run in it too, as nobody; nami itself runs as root of a user
#                 namespace, never as root, and nothing of the publishing is in this job.
#   STEP=publish  in the `catalog` environment: checks that every entry is a repo at a commit
#                 the discovery found (DISCOVERED) or one the live list has as it is, signs
#                 WORK/community.json with the catalog key (KEY_FILE), checks it as a nami
#                 that trusts only its own keys would, and uploads it with its signature
#                 (deploy-r2.sh's COMMUNITY_ONLY), then the site's package search again
#                 (packaging/search-update.sh).
# By hand: STEP=discover, STEP=test, then STEP=publish, with KEY_FILE and ENV_FILE as
# catalog-update.sh's. Without a key, STEP=publish stops once the list is checked unsigned
# (DRY_RUN=1 too).
#
# The list before (BASE_URL/menu/community.json) is where a repo at the same commit
# keeps its entries: it isn't downloaded or built again.
# usage: STEP=discover|test|publish [WORK=~/.cache/nami-community] [BASE_URL=https://namios.dev]
#        [STORE_ROOT=WORK/root] [MOUNT_STORE=1] [DISCOVERED=WORK/repos/repos.json]
#        [KEY_FILE=...] [ENV_FILE=...] [DRY_RUN=1] [NAMI=target/release/nami] packaging/community-update.sh
set -eu
cd "$(dirname "$0")/.."
WORK=${WORK:-$HOME/.cache/nami-community}
BASE_URL=${BASE_URL:-https://namios.dev}
NAMI=${NAMI:-$PWD/target/release/nami}
mkdir -p "$WORK"
# nami with a store of its own (STORE_ROOT, a folder), as root of a user namespace: never as
# root, never in the computer's own store. MOUNT_STORE=1 (a runner, whose /nix is an empty
# folder) mounts that store's nix/ at /nix in a mount namespace of nami's alone, so what
# packages build with finds its libraries where they were built to be; nami itself must then
# not come from /nix (built with rustup's cargo).
scratch_nami() {
  r=$1; shift
  case $r in /|"") echo "STORE_ROOT is a folder of its own: community packages are never built in the computer's store"; exit 1 ;; esac
  [ "$(id -u)" != 0 ] || { echo "community packages are never built as root: run this as a user"; exit 1; }
  mkdir -p "$r/nix"
  if [ -n "${MOUNT_STORE:-}" ]; then
    # shellcheck disable=SC2016
    unshare -rm sh -c 'mount --rbind "$1/nix" /nix && shift && NAMI_ROOT=/ exec "$@"' sh "$r" "$NAMI" "$@"
  else
    NAMI_ROOT=$r unshare -r "$NAMI" "$@"
  fi
}
discover() {
  curl -fsS "$BASE_URL/menu/community.json" -o "$WORK/previous.json" 2>/dev/null || rm -f "$WORK/previous.json"
  prev=; [ -e "$WORK/previous.json" ] && prev="--previous $WORK/previous.json"
  rm -rf "$WORK/repos"
  # shellcheck disable=SC2086
  python3 -I packaging/community-discover.py --out "$WORK/repos" $prev ${FIXTURE:+--fixture "$FIXTURE"}
}
case ${STEP:-} in
  discover) discover ;;
  test)
    [ -e "$WORK/repos/repos.json" ] || discover
    prev=; [ -e "$WORK/previous.json" ] && prev="--previous $WORK/previous.json"
    # The token is for the search alone: nothing after this sees it.
    unset GITHUB_TOKEN GH_TOKEN
    # A store of its own, with the live catalog: what packages build with.
    root=${STORE_ROOT:-$WORK/root}
    [ -n "${NO_BUILD:-}" ] || [ -e "$root/nix/var/nami/state/catalog/index.json" ] || [ -e "$root/nix/var/nami/index.json" ] || scratch_nami "$root" update --from "$BASE_URL/menu/nixos-unstable" >/dev/null
    # NO_BUILD=1: only read each (to try the rest quickly).
    build=--build; [ -z "${NO_BUILD:-}" ] || build=
    # shellcheck disable=SC2086
    scratch_nami "$root" catalog community --repos "$WORK/repos/repos.json" --out "$WORK/community.json" $prev $build
    ;;
  publish)
    [ -e "$WORK/community.json" ] || { echo "no $WORK/community.json: run STEP=test first"; exit 1; }
    python3 -I -c 'import json,sys; l=json.load(open(sys.argv[1])); assert l["format"] == 1 and isinstance(l["recipes"], list)' "$WORK/community.json"
    # Each entry is a repo at the commit the discovery found (its repos.json, which no one's
    # code touched), or one the live, signed list has as it is: a list the test job's packages
    # could have changed is never signed.
    discovered=${DISCOVERED:-$WORK/repos/repos.json}
    [ -e "$discovered" ] || { echo "no $discovered: the discovery's repos.json is what the list is checked against"; exit 1; }
    live=$(mktemp) && curl -fsS "$BASE_URL/menu/community.json" -o "$live" 2>/dev/null || printf '{"recipes": []}' > "$live"
    python3 -I -c '
import json, re, sys
made, found, live = (json.load(open(p)) for p in sys.argv[1:4])
found = {(d["repo"], d["commit"]): d for d in found}
kept = {(r.get("repo"), r.get("commit"), r.get("address")): r for r in live.get("recipes", [])}
same = lambda r: {k: v for k, v in r.items() if k not in ("stars", "forks")}
bad = []
for r in made["recipes"]:
    repo, commit, path, address = r.get("repo"), r.get("commit"), r.get("path") or "", r.get("address")
    d = found.get((repo, commit))
    if d is None:
        bad.append(f"{repo}@{commit}: not a repo at a commit the discovery found")
    elif not re.fullmatch(r"(examples/)?packages/[A-Za-z0-9._+-]+", path) or address != f"github:{repo}/{path}":
        bad.append(f"{repo}: {address}: not its folder {path}")
    elif d.get("dir") is None:
        k = kept.get((repo, commit, address))
        if k is None or same(k) != same(r):
            bad.append(f"{address}: unchanged since the live list, but not as the live list has it")
if bad:
    print("the list is not signed:", *bad[:20], sep="\n  ")
    sys.exit(1)
print(len(made["recipes"]), "entries, each a repo at a commit the discovery found")
' "$WORK/community.json" "$discovered" "$live"
    rm -f "$live"
    if [ -z "${KEY_FILE:-}" ]; then
      echo "no KEY_FILE: the list is made and read, and not signed or uploaded"
      exit 0
    fi
    site=$WORK/site && rm -rf "$site" && mkdir -p "$site/menu"
    cp "$WORK/community.json" "$site/menu/community.json"
    # Signed as the catalog is (publish.sh's sign: a scratch root whose keys folder has the key).
    keys=$(mktemp -d) && trap 'rm -rf "$keys"' EXIT
    name=$(cut -d: -f1 "$KEY_FILE")
    cp "$KEY_FILE" "$keys/$name.secret"
    troot=$(mktemp -d) && mkdir -p "$troot/nix/var/nami" && ln -s "$keys" "$troot/nix/var/nami/keys"
    if [ "$(id -u)" = 0 ]; then NAMI_ROOT=$troot "$NAMI" catalog sign "$site/menu/community.json" --key "$name" >/dev/null
    else NAMI_ROOT=$troot unshare -r "$NAMI" catalog sign "$site/menu/community.json" --key "$name" >/dev/null; fi
    rm -rf "$troot"
    NAMI_ROOT=$(mktemp -d) "$NAMI" catalog verify "$site/menu/community.json"
    [ -z "${DRY_RUN:-}" ] || { echo "dry run: signed and checked, not uploaded"; exit 0; }
    if [ -n "${ENV_FILE:-}" ] && [ -e "$ENV_FILE" ]; then set -a; . "$ENV_FILE"; set +a; fi
    COMMUNITY_ONLY=1 sh packaging/deploy-r2.sh "$site"
    sh packaging/search-update.sh
    ;;
  *) echo "STEP=test or STEP=publish"; exit 1 ;;
esac
