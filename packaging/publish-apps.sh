#!/bin/sh
# Extra apps: apps that aren't in nixpkgs, built from packaging/apps/<name>/
# and added to a catalog before it's signed (packaging/publish.sh runs this).
#
# For each recipe: `nami build` in a scratch root (as root of a user
# namespace, like publish.sh's signing without Docker), `nami push` of what
# it built into <cache-dir> (a binary cache, signed with $APPS_KEY), then
# packaging/extra-apps.py adds its entry and icon to the catalog, naming
# $BASE_URL/cache and the key as where it comes from. An app that fails to
# build is left out, with its log; the rest of the catalog is unaffected.
#
# The scratch root ($APPS_ROOT) is kept between runs, so build inputs aren't
# downloaded again; the cache key is kept in $KEY_DIR next to the catalog
# key, made on first use.
# usage: [BASE_URL=https://namios.dev] [KEY_DIR=...] [APPS_KEY=tray-apps-1] [APPS_ROOT=...]
#        [APPS="myapp ..."] packaging/publish-apps.sh <index.json.xz> <icons-128.tar> <cache-dir> [nixpkgs-index (default out/index-x86_64-linux.json.xz)]
set -eu
cd "$(dirname "$0")/.."
BASE_URL=${BASE_URL:-https://namios.dev}
KEY_DIR=${KEY_DIR:-$HOME/.config/tray-publish}
APPS_KEY=${APPS_KEY:-tray-apps-1}
APPS_ROOT=${APPS_ROOT:-$HOME/.cache/tray-publish/apps-root}
index=$(realpath "$1") icons=$(realpath -m "$2") cache=$(realpath -m "$3")
nixpkgs=$(realpath "${4:-out/index-x86_64-linux.json.xz}")
drvs=$(dirname "$nixpkgs")/drvs
apps=${APPS:-$(for d in packaging/apps/*/; do if [ -e "$d/package.nami.yaml" ] || [ -e "$d/package.nami" ]; then basename "$d"; fi; done)}
[ -n "$apps" ] || { echo "no recipes in packaging/apps"; exit 0; }
if ! unshare -r true 2>/dev/null; then
  echo "can't build extra apps here (no user namespaces for unshare -r); left out: $apps"
  exit 0
fi

mkdir -p "$KEY_DIR" "$APPS_ROOT/nix/var/nami" "$cache" && chmod 700 "$KEY_DIR"
[ -L "$APPS_ROOT/nix/var/nami/keys" ] || ln -s "$KEY_DIR" "$APPS_ROOT/nix/var/nami/keys"
t() { NAMI_ROOT=$APPS_ROOT unshare -r "$PWD/target/release/nami" "$@"; }
# (NO_KEYGEN=1, as packaging/catalog-update.sh says: without the key, no extra apps,
# rather than a new key the catalogs before don't name.)
if [ ! -e "$KEY_DIR/$APPS_KEY.secret" ] && [ -n "${NO_KEYGEN:-}" ]; then
  echo "no key $APPS_KEY in $KEY_DIR (NO_KEYGEN: none is made), so no extra apps: $apps"
  exit 1
fi
[ -e "$KEY_DIR/$APPS_KEY.secret" ] || t keygen "$APPS_KEY" >/dev/null 2>&1
key=$(cat "$KEY_DIR/$APPS_KEY.public")
# Recipes build against the nixpkgs this catalog is made from.
if [ -d "$drvs" ]; then
  t update --from "$nixpkgs" --unsigned --drvs "$drvs" >/dev/null
else
  t update --from "$nixpkgs" --unsigned >/dev/null
fi

log=$(mktemp); trap 'rm -f "$log"' EXIT
added=0
for app in $apps; do
  recipe=packaging/apps/$app
  if ! out=$(t build "$recipe" 2>"$log"); then
    echo "$app: build failed, left out of the catalog:"; tail -n 15 "$log" | sed 's/^/  /'
    continue
  fi
  out=$(printf '%s\n' "$out" | tail -n 1)
  if ! t push "$cache" --key "$APPS_KEY" "$out" >"$log" 2>&1; then
    echo "$app: push failed, left out of the catalog:"; tail -n 15 "$log" | sed 's/^/  /'
    continue
  fi
  if python3 -I packaging/extra-apps.py "$index" "$icons" "$recipe" "$out" "$APPS_ROOT$out" "$BASE_URL/cache" "$key"; then
    added=$((added + 1))
  else
    echo "$app: left out of the catalog"
  fi
done
echo "$added extra apps, from $BASE_URL/cache (signed by ${key%%:*})"
