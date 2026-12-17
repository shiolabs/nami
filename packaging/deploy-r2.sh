#!/bin/sh
# Uploads the site packaging/publish.sh built (the installer, releases,
# catalogs, the binary cache) to a Cloudflare R2 bucket, which the site's
# Worker serves (site/worker.js; packaging/deploy-site.sh deploys it, with
# the pages).
#
# Needs CLOUDFLARE_API_TOKEN (Workers Scripts and R2 edit, an account token)
# and CLOUDFLARE_ACCOUNT_ID, curl, sha256sum and rclone (nix develop has them).
# R2's S3 API takes the token too: its id as the access key, the sha256 of
# its value as the secret.
# A catalog alone (CATALOG_ONLY=1, as GitHub's runners upload it:
# packaging/catalog-update.sh) needs less: an R2 token, "Object Read & Write"
# on the one bucket alone (Workers R2 Storage Bucket Item Read and Write), and
# for packaging/r2-budget.py (an upload of more than R2_SMALL files: a Linux
# catalog is) Account Analytics Read, in the same token or in
# CLOUDFLARE_ANALYTICS_TOKEN; without it, an upload of a catalog's size alone
# goes. Listing the buckets isn't allowed such a token, so the bucket is taken
# to be there.
# usage: [BUCKET=namios] [CATALOG_ONLY=1] [RELEASE_ONLY=1] [INSTALLER_ONLY=1] packaging/deploy-r2.sh [site-dir (default dist/site)]
set -eu
cd "$(dirname "$0")/.."
: "${CLOUDFLARE_API_TOKEN:?set CLOUDFLARE_API_TOKEN}" "${CLOUDFLARE_ACCOUNT_ID:?set CLOUDFLARE_ACCOUNT_ID}"
# A value pasted with a space or a line break around it is the same value.
CLOUDFLARE_API_TOKEN=$(printf %s "$CLOUDFLARE_API_TOKEN" | tr -d '[:space:]')
CLOUDFLARE_ACCOUNT_ID=$(printf %s "$CLOUDFLARE_ACCOUNT_ID" | tr -d '[:space:]')
BUCKET=${BUCKET:-namios}
site=${1:-dist/site}
# CATALOG_ONLY=1: a site with just a new catalog (publish.sh's CATALOG_ONLY),
# uploaded next to what's there; the release stays as it is. RELEASE_ONLY=1:
# the same for a new release (publish.sh's RELEASE_ONLY), next to the catalog.
# INSTALLER_ONLY=1: just the installer (publish.sh's INSTALLER_ONLY), one file.
# SEARCH_ONLY=1: just the package search (search/, packaging/search-update.sh), and the
# Flathub apps' icons it names (menu/objects).
# COMMUNITY_ONLY=1: just the community recipes' list (menu/community.json and its .sig,
# packaging/community-update.sh).
[ -e "$site/install" ] || [ -n "${CATALOG_ONLY:-}${RELEASE_ONLY:-}${SEARCH_ONLY:-}${COMMUNITY_ONLY:-}${NAMIOS_INSTALLER_ONLY:-}" ] || { echo "no site in $site; run packaging/publish.sh first"; exit 1; }
api=https://api.cloudflare.com/client/v4/accounts/$CLOUDFLARE_ACCOUNT_ID
# The API sometimes answers with an HTML error page; ask again a few times.
cf() {
  for _ in 1 2 3 4 5; do
    out=$(curl -sS -H "Authorization: Bearer $CLOUDFLARE_API_TOKEN" "$@") && case $out in "{"*) printf '%s' "$out"; return 0 ;; esac
    sleep 3
  done
  printf '%s' "$out"
}
ok() { grep -q '"success": *true' || { echo "Cloudflare API call failed: $1"; exit 1; }; }

echo "== bucket $BUCKET"
buckets=$(cf "$api/r2/buckets")
case $buckets in
  *"\"name\":\"$BUCKET\""*) ;;
  *'"success":true'*) cf -X POST -H 'content-type: application/json' "$api/r2/buckets" -d "{\"name\":\"$BUCKET\"}" | ok "create bucket" ;;
  # The management API is down at times while R2 itself works; the upload
  # below fails clearly if the bucket really is missing.
  *) echo "warning: couldn't list buckets (Cloudflare API); assuming $BUCKET exists" ;;
esac

echo "== upload $site"
verify=$(cf "$api/tokens/verify")
token_id=$(printf %s "$verify" | sed -n 's/.*"id": *"\([^"]*\)".*/\1/p')
[ -n "$token_id" ] || { user=$(cf https://api.cloudflare.com/client/v4/user/tokens/verify)
  token_id=$(printf %s "$user" | sed -n 's/.*"id": *"\([^"]*\)".*/\1/p'); }
if [ -z "$token_id" ]; then
  # Cloudflare's answer says which is wrong: 6111 a value that isn't a token at all
  # (an R2 token's Access Key ID, say), 1000 a token it doesn't know (its Secret Access
  # Key, say: the token value is the one to set), 7003 or 9109 an account ID it doesn't
  # take with this token.
  errors() { printf %s "$1" | grep -o '"code": *[0-9]*, *"message": *"[^"]*"' | head -3 | tr '\n' ' '; }
  echo "can't verify CLOUDFLARE_API_TOKEN: as an account's token: $(errors "$verify")as a user's: $(errors "$user")"
  exit 1
fi
export BUCKET RCLONE_CONFIG=/dev/null RCLONE_CONFIG_R2_TYPE=s3 RCLONE_CONFIG_R2_PROVIDER=Cloudflare RCLONE_CONFIG_R2_NO_CHECK_BUCKET=true \
  RCLONE_CONFIG_R2_ENDPOINT="https://$CLOUDFLARE_ACCOUNT_ID.r2.cloudflarestorage.com" \
  RCLONE_CONFIG_R2_ACCESS_KEY_ID="$token_id" \
  RCLONE_CONFIG_R2_SECRET_ACCESS_KEY="$(printf %s "$CLOUDFLARE_API_TOKEN" | sha256sum | cut -d' ' -f1)"
# The catalogs' objects (packaging/catalog-objects.py) are named by their
# content: one the bucket has is this very file. Only the ones it hasn't got
# go up, and none is ever written again; the files they stand for
# (menu/<rev>/versions/... in a catalog with a files.json) don't go up at all.
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
: > "$work/new-objects"
python3 -I packaging/catalog-objects.py --rules "$site/menu" > "$work/rules" 2>/dev/null || : > "$work/rules"
if [ -d "$site/menu/objects" ] && [ -z "${INSTALLER_ONLY:-}${RELEASE_ONLY:-}${NAMIOS_INSTALLER_ONLY:-}" ]; then
  rclone lsf "r2:$BUCKET/menu/objects" --files-only --fast-list | sort > "$work/have"
  ls "$site/menu/objects" | grep -E '^[0-9a-f]{64}$' | sort | comm -23 - "$work/have" > "$work/new-objects" || true
fi
# A large upload only if it stays in R2's free allowance (packaging/r2-budget.py).
set -- $(python3 -I packaging/catalog-objects.py --count "$site" "$work/new-objects")
files=$1 bytes=$2
[ "$files" -le "${R2_SMALL:-1000}" ] || python3 -I packaging/r2-budget.py "$BUCKET" "$files" "$bytes" || exit 1

# Content first, then what points at it (the channel, latest, latest-iso,
# installer, page), so nobody is sent to a file that isn't there yet. Then what's
# old goes (packaging/r2-prune.sh). releases/latest-image, which older namiOS
# Installers read, is never uploaded (a site made before may still have one): the
# bucket's stays as it is, naming the release with the image they write.
# What's compared is what the listing says: comparing dates asks R2 about each
# file, and setting them writes each again (that cost 40M reads in a month).
copy="--checksum --no-update-modtime --s3-no-head --transfers 64 --checkers 64 --stats-one-line --stats 10s"
if [ -n "${COMMUNITY_ONLY:-}" ]; then
  # The signature first: a nami that reads the list between the two uploads finds the old
  # list with the new signature, refuses it and keeps the one it has.
  [ -e "$site/menu/community.json.sig" ] || { echo "no $site/menu/community.json.sig; run packaging/community-update.sh"; exit 1; }
  rclone copyto "$site/menu/community.json.sig" "r2:$BUCKET/menu/community.json.sig" $copy
  rclone copyto "$site/menu/community.json" "r2:$BUCKET/menu/community.json" $copy
  echo "community recipes up"
  exit 0
fi
if [ -n "${SEARCH_ONLY:-}" ]; then
  # The new search's folder, then search/live that names it; then the old ones go.
  [ -e "$site/search/live" ] || { echo "no $site/search/live; run packaging/search-update.sh"; exit 1; }
  # Flathub's apps' icons first (menu/objects: the ones the bucket hasn't got), which the search names.
  if [ -s "$work/new-objects" ]; then
    echo "$(wc -l < "$work/new-objects") new objects (Flathub's icons)"
    rclone copy "$site/menu/objects" "r2:$BUCKET/menu/objects" $copy --files-from "$work/new-objects" --no-traverse --ignore-existing
  fi
  rclone copy "$site/search" "r2:$BUCKET/search" $copy --exclude /live
  rclone copyto "$site/search/live" "r2:$BUCKET/search/live" $copy
  echo "package search up: $(cat "$site/search/live")"
  packaging/r2-prune.sh search
  exit 0
fi
if [ -n "${INSTALLER_ONLY:-}" ]; then
  [ -e "$site/install" ] || { echo "no $site/install; run INSTALLER_ONLY=1 packaging/publish.sh first"; exit 1; }
  rclone copyto "$site/install" "r2:$BUCKET/install" $copy
  [ ! -e "$site/uninstall" ] || rclone copyto "$site/uninstall" "r2:$BUCKET/uninstall" $copy
  echo "installer up (the site serves it within a minute)"
  exit 0
fi
if [ -n "${RELEASE_ONLY:-}" ]; then
  # Only the new release's folder is listed, not the whole bucket.
  rclone copy "$site" "r2:$BUCKET" $copy --exclude 'releases/latest' --exclude 'releases/latest-iso' --exclude 'releases/latest-iso-aarch64' --exclude 'releases/latest-image'
  rclone copy "$site" "r2:$BUCKET" $copy --include 'releases/latest' --include 'releases/latest-iso' --include 'releases/latest-iso-aarch64'
  echo "release up: $(cat "$site/releases/latest")"
  packaging/r2-prune.sh releases
  exit 0
fi
if [ -s "$work/new-objects" ]; then
  echo "$(wc -l < "$work/new-objects") new objects (of $(ls "$site/menu/objects" | wc -l))"
  rclone copy "$site/menu/objects" "r2:$BUCKET/menu/objects" $copy --files-from "$work/new-objects" --no-traverse --ignore-existing
fi
rclone copy "$site" "r2:$BUCKET" $copy --fast-list --exclude-from "$work/rules" --exclude 'menu/*' --exclude 'install' --exclude 'releases/latest' --exclude 'releases/latest-iso' --exclude 'releases/latest-iso-aarch64' --exclude 'releases/latest-image' --exclude 'installer/**'
rclone copy "$site" "r2:$BUCKET" $copy --fast-list --exclude-from "$work/rules" --exclude 'releases/latest-image' --exclude 'installer/**'
packaging/r2-prune.sh catalogs
packaging/r2-prune.sh objects
packaging/r2-prune.sh releases

[ -z "${CATALOG_ONLY:-}" ] || { echo "catalog up: $(cat "$site"/menu/nixos-unstable 2>/dev/null)"; exit 0; }

echo "up: the site's Worker serves it (packaging/deploy-site.sh deploys the Worker and the pages)"
