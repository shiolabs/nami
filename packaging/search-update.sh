#!/bin/sh
# The site's package search, made again from the catalogs the site serves now
# (packaging/packages-data.py) and uploaded beside them (packaging/deploy-r2.sh's
# SEARCH_ONLY): the search page loads whichever search/live names, so a new
# catalog's packages are found without the site being built again. The catalogs'
# workflow runs it after it has published them; by hand, after
# packaging/catalog-update.sh. The community packages (menu/community.json) are
# in it too, so it runs again after a new community index as well, and so are
# Homebrew's casks, Flathub's apps and the AUR's packages' names (fetched from them each time).
# The apps with a page of their own come from the site too (/packages/apps.json,
# packaging/apps-data.py), so they're found by their names there.
# Needs python3, curl and rclone; Cloudflare's settings as deploy-r2.sh's, in the
# environment or in ENV_FILE.
# Nothing goes up when the live search is these catalogs' already (FORCE=1: it does).
# usage: [BASE_URL=https://namios.dev] [ENV_FILE=...] [DRY_RUN=1] [FORCE=1] packaging/search-update.sh
set -eu
cd "$(dirname "$0")/.."
BASE_URL=${BASE_URL:-https://namios.dev}
if [ -n "${ENV_FILE:-}" ] && [ -e "$ENV_FILE" ]; then set -a; . "$ENV_FILE"; set +a; fi
site=$(mktemp -d); trap 'rm -rf "$site"' EXIT
# Flathub's apps' icons go with the catalogs' objects (menu/objects/<sha256>): the new ones go up.
FLATHUB_ICONS="$site/menu/objects" python3 -I packaging/packages-data.py "$BASE_URL" "$site/search"
live=$(curl -fsS "$BASE_URL/search/live" 2>/dev/null || true)
# Its catalogs and its community packages', casks', Flathub apps' and AUR names' files (each named by what's in it).
which='import json, sys; l = json.load(open(sys.argv[1]) if sys.argv[1:] else sys.stdin); print(l["v"], l.get("community", ""), l.get("homebrew", ""), l.get("flathub", ""), l.get("aur", ""), l.get("same", ""))'
if [ "$(python3 -I -c "$which" "$site/search/live")" = \
     "$(printf %s "$live" | python3 -I -c "$which" 2>/dev/null || true)" ] && [ -z "${FORCE:-}" ]; then
  echo "the package search is these catalogs', community packages', casks', Flathub apps' and AUR names' already"
  exit 0
fi
if [ -n "${DRY_RUN:-}" ]; then
  echo "dry run: the package search isn't uploaded"
  exit 0
fi
SEARCH_ONLY=1 sh packaging/deploy-r2.sh "$site"
