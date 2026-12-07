#!/bin/sh
# The community packages' list (menu/community.json): public GitHub repos with the topic
# nami-packages, each package read, built and checked, then the list signed with the catalog
# key and put next to the catalog's channels, where `nami search` finds it.
#
# How it runs: on GitHub's runners, daily (.github/workflows/community.yml), in two jobs.
#   STEP=test     no secrets: finds the repos (packaging/community-discover.py, with the
#                 workflow's own read-only token), builds and checks each new or changed
#                 one with nami in a scratch store (`nami catalog community --build`), and
#                 leaves WORK/community.json. Packages are people's code: they're built in
#                 nami's sandbox, and nothing of the publishing is in this job.
#   STEP=publish  in the `catalog` environment: signs WORK/community.json with the catalog
#                 key (KEY_FILE), checks it as a nami that trusts only its own keys would,
#                 and uploads it with its signature (deploy-r2.sh's COMMUNITY_ONLY), then
#                 the site's package search again (packaging/search-update.sh).
# By hand: STEP=test then STEP=publish, with KEY_FILE and ENV_FILE as catalog-update.sh's.
# Without a key, STEP=publish stops once the list is checked unsigned (DRY_RUN=1 too).
#
# The list before (BASE_URL/menu/community.json) is where a repo at the same commit
# keeps its entries: it isn't downloaded or built again.
# usage: STEP=test|publish [WORK=~/.cache/nami-community] [BASE_URL=https://namios.dev]
#        [KEY_FILE=...] [ENV_FILE=...] [DRY_RUN=1] [NAMI=target/release/nami] packaging/community-update.sh
set -eu
cd "$(dirname "$0")/.."
WORK=${WORK:-$HOME/.cache/nami-community}
BASE_URL=${BASE_URL:-https://namios.dev}
NAMI=${NAMI:-$PWD/target/release/nami}
mkdir -p "$WORK"
# nami with a store of its own: as root, or as root of a user namespace. STORE_ROOT=/ (a
# runner, thrown away after the job, with no secrets in it) puts it at /nix/store, as root
# (sudo): what it builds with finds its libraries where they were built to be.
scratch_nami() {
  r=$1; shift
  if [ "$(id -u)" = 0 ]; then NAMI_ROOT=$r "$NAMI" "$@"
  elif [ "$r" = / ]; then sudo env NAMI_ROOT=/ "$NAMI" "$@"
  else NAMI_ROOT=$r unshare -r "$NAMI" "$@"; fi
}
case ${STEP:-} in
  test)
    curl -fsS "$BASE_URL/menu/community.json" -o "$WORK/previous.json" 2>/dev/null || rm -f "$WORK/previous.json"
    prev=; [ -e "$WORK/previous.json" ] && prev="--previous $WORK/previous.json"
    rm -rf "$WORK/repos"
    # shellcheck disable=SC2086
    python3 -I packaging/community-discover.py --out "$WORK/repos" $prev ${FIXTURE:+--fixture "$FIXTURE"}
    # The token is for the search alone: nothing after this sees it.
    unset GITHUB_TOKEN GH_TOKEN
    # A store of its own, with the live catalog: what packages build with.
    root=${STORE_ROOT:-$WORK/root}
    [ -n "${NO_BUILD:-}" ] || [ -e "$root/nix/var/nami/index.json" ] || scratch_nami "$root" update --from "$BASE_URL/menu/nixos-unstable" >/dev/null
    # NO_BUILD=1: only read each (to try the rest quickly).
    build=--build; [ -z "${NO_BUILD:-}" ] || build=
    # shellcheck disable=SC2086
    scratch_nami "$root" catalog community --repos "$WORK/repos/repos.json" --out "$WORK/community.json" $prev $build
    ;;
  publish)
    [ -e "$WORK/community.json" ] || { echo "no $WORK/community.json: run STEP=test first"; exit 1; }
    python3 -I -c 'import json,sys; l=json.load(open(sys.argv[1])); assert l["format"] == 1 and isinstance(l["recipes"], list)' "$WORK/community.json"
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
