#!/bin/sh
# A new catalog when nixos-unstable has a new release: built (index/
# build-index.sh, with the version histories, which add just the new
# release), signed and uploaded, next to the nami release that's there.
# Computers' daily updates (nami os-update) and `nami update` pick it up.
# Nothing else is published: no new nami, no pages.
#
# How it runs: on GitHub's runners, daily. The public repo's
# .github/workflows/catalog.yml runs this script in its own checkout (CHECKOUT=<it>): a job per system builds and checks the
# catalog, with no secrets (NO_UPLOAD=1), and one job, in the `catalog`
# environment, takes what they built and signs, checks and uploads each, one
# after another (BUILT=1, the key in a file of its own: KEY_FILE). Catalogs are
# signed with a key that signs catalogs and nothing else (packaging/catalog-keys:
# nami-catalog-1): nami never takes it for a release, and the release keys
# (packaging/keys) never go to GitHub.
#
# By hand, as a fallback (GitHub down, or to try a change): on a computer with
# Nix (or nami), the catalog key's secret in KEY_DIR (or KEY_FILE) and the
# Cloudflare settings in ENV_FILE:
#   SYSTEM=aarch64-darwin NO_UPLOAD=1 packaging/catalog-update.sh   # build and check only
#   SYSTEM=aarch64-darwin packaging/catalog-update.sh               # build, check, sign, upload
# Then it runs from its own checkout of what's pushed (WORK/repo), never from a
# working copy being edited, and keeps its catalogs in WORK. Don't leave
# packaging/catalog-update.timer running beside the workflow: both would build
# the same release.
#
# Needs: Nix, or nami (namiOS: the tools come from the checkout's
# project.nami.yaml, the catalog's from index/project.nami.yaml), the catalog key, and
# the Cloudflare settings for packaging/deploy-r2.sh (CLOUDFLARE_API_TOKEN and
# CLOUDFLARE_ACCOUNT_ID, in the environment or as NAME=value lines in
# ENV_FILE); for a Mac's, gh signed in to GitHub (to read the public repo's
# artifacts: ICONS_REPO, default shiolabs/nami; GH_TOKEN on GitHub's runners).
# The catalog is built at the lowest CPU and disk priority (with nami, on half
# the cores: WORKERS), so the computer stays usable while it runs.
# usage: [WORK=~/.cache/tray-catalog] [ENV_FILE=...] [KEY_NAME=nami-catalog-1] [KEY_DIR=...|KEY_FILE=...]
#        [BASE_URL=https://namios.dev] [FORCE=1] [CHECK_ONLY=1|NO_UPLOAD=1|BUILT=1] [SIGNED_ONLY=1]
#        [CHECKOUT=<dir>|BRANCH=main] packaging/catalog-update.sh
#   CHECK_ONLY=1: only say whether there's a new release to build ("up to date: <rev>",
#   or "new: <live> -> <rev>").
#   NO_UPLOAD=1: stop once the catalog is built, before signing and uploading
#   (to try it; it's left in WORK/out.new; a Mac's or ARM's in WORK/out-<system>.new).
#   BUILT=1: sign and upload the catalog NO_UPLOAD=1 left there (or a copy of it,
#   from another computer), instead of building one; not if the live catalog
#   moved on since it was built (FORCE=1: anyway).
#   SIGNED_ONLY=1: stop once it's signed and checked, before uploading (it's left
#   in WORK/site; a Mac's or ARM's in WORK/site-<system>).
#   CHECKOUT=<dir>: run the code of that checkout as it is (the workflow's own),
#   instead of a checkout of BRANCH's pushed code.
#   KEY_NAME: a key in packaging/catalog-keys; its secret (`name:base64`, as
#   `nami keygen` writes it) is KEY_DIR/KEY_NAME.secret (KEY_DIR default
#   ~/.config/tray-publish), or the file KEY_FILE names. The key whose public
#   half isn't the one packaging/catalog-keys lists isn't used, and none is
#   ever made here.
#
# A Mac's catalog: SYSTEM=aarch64-darwin (Apple silicon) or SYSTEM=x86_64-darwin (Intel).
# It's made from the nixpkgs that has Mac builds (cache.nixos.org builds the Mac packages of
# nixpkgs-unstable; nixos-unstable is tested for Linux alone): NIXPKGS (default
# nixpkgs-unstable; Intel Macs: nixpkgs-26.05-darwin, the last nixpkgs to build for them,
# until the end of 2026). It goes in menu/<rev>/index-<system>.json.xz, and its channel is
# menu/nixos-unstable.<system>; Linux's catalog and channel stay as they are. No histories or
# pages for it yet; its icons are those of Homebrew's casks (the public repo's cask-icons.yml
# makes them; `gh` fetches its newest, docs/macos.md). Nothing in it is built: it's
# evaluated and checked against cache.nixos.org, so a Linux computer makes it.
#   e.g. SYSTEM=aarch64-darwin packaging/catalog-update.sh
#
# ARM Linux's catalog: SYSTEM=aarch64-linux. From nixos-unstable, as x86_64's (Hydra builds
# aarch64-linux in full), checked with index/check-cached.py as a Mac's is, in
# menu/<rev>/index-aarch64-linux.json.xz (beside x86_64's when it's the same release), with
# its own channel, menu/nixos-unstable.aarch64-linux: x86_64's menu/nixos-unstable stays as
# it is. No histories, icons, build definitions or pages for it yet (docs/arm.md).
#   e.g. SYSTEM=aarch64-linux packaging/catalog-update.sh
set -eu
SYSTEM=${SYSTEM:-x86_64-linux}
case $SYSTEM in
  x86_64-linux) NIXPKGS=${NIXPKGS:-nixos-unstable} live_channel=nixos-unstable out_name=out ;;
  aarch64-linux) NIXPKGS=${NIXPKGS:-nixos-unstable} live_channel=nixos-unstable.$SYSTEM out_name=out-$SYSTEM ;;
  aarch64-darwin) NIXPKGS=${NIXPKGS:-nixpkgs-unstable} live_channel=nixos-unstable.$SYSTEM out_name=out-$SYSTEM ;;
  x86_64-darwin) NIXPKGS=${NIXPKGS:-nixpkgs-26.05-darwin} live_channel=nixos-unstable.$SYSTEM out_name=out-$SYSTEM ;;
  *) echo "SYSTEM is x86_64-linux, aarch64-linux, aarch64-darwin or x86_64-darwin, not $SYSTEM"; exit 1 ;;
esac
WORK=${WORK:-$HOME/.cache/tray-catalog}
BASE_URL=${BASE_URL:-https://namios.dev}
KEY_NAME=${KEY_NAME:-nami-catalog-1}
KEY_DIR=${KEY_DIR:-$HOME/.config/tray-publish}
REPO=${REPO:-https://github.com/shiolabs/nami.git}
# The branch it runs the code of (BRANCH=arm-linux: before ARM Linux's scripts are on main).
BRANCH=${BRANCH:-main}
# (The .env at the top of this checkout, git-ignored; this script is in its
# nami/packaging/, or in packaging/ before nami/ was a folder.)
here=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
case $here in */nami/packaging) top=${here%/nami/packaging} ;; *) top=${here%/packaging} ;; esac
ENV_FILE=${ENV_FILE:-$top/.env}
export ENV_FILE
site=$WORK/site; [ "$SYSTEM" = x86_64-linux ] || site=$WORK/site-$SYSTEM
mkdir -p "$WORK"
# One at a time.
exec 9>"$WORK/lock-$SYSTEM"
flock -n 9 || { echo "another catalog update is running"; exit 0; }

out=$WORK/$out_name
# What's newest (BUILT: what was built), and what's published.
live=$(curl -fsS "$BASE_URL/menu/$live_channel" || true)
if [ -n "${BUILT:-}" ]; then
  [ -s "$out.new/git-revision" ] || { echo "nothing built in $out.new (NO_UPLOAD=1 builds it)"; exit 1; }
  rev=$(cut -c1-12 "$out.new/git-revision")
  was=$(cat "$out.new/live-before" 2>/dev/null || true)
  if [ "$rev" = "$live" ] && [ -z "${FORCE:-}" ]; then
    echo "up to date: $live"
    exit 0
  fi
  if [ "$live" != "$was" ] && [ -z "${FORCE:-}" ]; then
    echo "the live catalog moved on since $rev was built (from ${was:-none} to ${live:-none}): it isn't uploaded (FORCE=1 uploads it)"
    exit 1
  fi
  echo "== $live -> $rev (as built)"
else
  release=$(curl -fsSI "https://channels.nixos.org/$NIXPKGS" | tr -d '\r' | sed -n 's/^[Ll]ocation: *//p' | tail -1)
  [ -n "$release" ] || { echo "can't find $NIXPKGS's newest release"; exit 1; }
  rev=${release##*.}
  if [ "$rev" = "$live" ] && [ -z "${FORCE:-}" ]; then
    echo "up to date: $live"
    exit 0
  fi
  echo "== $live -> $rev ($release)"
  [ -z "${CHECK_ONLY:-}" ] || { echo "new: ${live:-none} -> $rev"; exit 0; }
fi

if [ -n "${CHECKOUT:-}" ]; then
  echo "== the code, as it is in $CHECKOUT"
  cd "$CHECKOUT"
else
  echo "== the code, as pushed"
  if [ -d "$WORK/repo/.git" ]; then
    git -C "$WORK/repo" fetch -q origin "$BRANCH" && git -C "$WORK/repo" reset -q --hard "origin/$BRANCH"
  else
    git clone -q --branch "$BRANCH" "$REPO" "$WORK/repo"
  fi
  cd "$WORK/repo"
  # The rest is the pushed code's own: its copy of this script, which knows where
  # everything is in it (nami/ is a folder since 0.19.1; before, all was at the top).
  if [ -z "${CATALOG_UPDATE_PUSHED:-}" ]; then
    for s in nami/packaging/catalog-update.sh packaging/catalog-update.sh; do
      if [ -f "$s" ]; then
        cmp -s "$s" "$here/catalog-update.sh" || { echo "   (its own catalog-update.sh)"; exec 9>&-; CATALOG_UPDATE_PUSHED=1 exec sh "$WORK/repo/$s"; }
        break
      fi
    done
  fi
fi
git log -1 --format='   %h %s' 2>/dev/null || true
[ ! -d nami ] || cd nami
# The checkout's tools: its dev shell, or where there's no Nix, nami's
# projects: project.nami.yaml (to build nami), index/project.nami.yaml (the rest).
tools() {
  project=$1; shift
  if command -v nix >/dev/null 2>&1; then nix develop -c "$@"
  elif [ "$project" = index ]; then nami run --project "$PWD/index" -- sh index/nami-env.sh "$@"
  else nami run --project "$PWD/$project" -- "$@"; fi
}
# check_signed <rev>: every signature in the site's catalog checks, as a nami that trusts
# only its own catalog keys would (a computer installed today), and by KEY_NAME's key.
check_signed() {
  echo "== checked"
  scratch=$(mktemp -d)
  NAMI_ROOT=$scratch target/release/nami catalog verify "$site/menu/$1"
  NAMI_ROOT=$scratch target/release/nami catalog verify "$site/menu/$1" --key "$catalog_key" >/dev/null
  rm -rf "$scratch"
}
catalog_key=$(grep -v '^#' packaging/catalog-keys | grep "^$KEY_NAME:" || true)
[ -n "$catalog_key" ] || { echo "$KEY_NAME isn't a catalog key (packaging/catalog-keys): catalogs are signed with one alone"; exit 1; }

echo "== nami, to sign and check with"
tools . cargo build --release -q

if [ -z "${BUILT:-}" ]; then
echo "== the catalog ($SYSTEM)"
rm -rf "$out.new"
# Without Nix, build-index.sh gets its own tools from nami, and lowers its priority itself.
if command -v nix >/dev/null 2>&1; then
  BASE_URL=$BASE_URL SYSTEM=$SYSTEM nice -n 19 ionice -c3 nix develop -c index/build-index.sh "$release" "$out.new"
else
  BASE_URL=$BASE_URL SYSTEM=$SYSTEM index/build-index.sh "$release" "$out.new"
fi
[ "$(cut -c1-12 "$out.new/git-revision")" = "$rev" ] || { echo "the built catalog isn't $rev"; exit 1; }
# ARM Linux's and a Mac's: every package it lists installs from cache.nixos.org (or is marked
# as not ready-built).
if [ "$SYSTEM" != x86_64-linux ]; then
  tools index python3 -I index/check-cached.py "$out.new/index-$SYSTEM.json.xz" > "$out.new/cached.log" ||
    { echo "packages the cache doesn't have, not marked (see $out.new/cached.log)"; exit 1; }
fi
# (What was live then: BUILT=1 uploads it only over that one.)
printf '%s\n' "$live" > "$out.new/live-before"
if [ -n "${NO_UPLOAD:-}" ]; then
  echo "built in $out.new; NO_UPLOAD: not signed, not uploaded"
  exit 0
fi
fi
rm -rf "$out.old" && { [ ! -d "$out" ] || mv "$out" "$out.old"; } && mv "$out.new" "$out"

# A Mac's: the icons of Homebrew's casks, as the public repo's cask-icons.yml made them on
# GitHub's runners (weekly): its newest good run's on main, its artifact `cask-icons` (gh, signed
# in to GitHub as anyone: it reads alone). publish.sh checks each icon and puts its sha256 in the
# catalog it signs. Without the network or gh: the ones fetched before; without those, none.
cask_icons=
case $SYSTEM in *-darwin)
  echo "== the icons of Homebrew's casks"
  # (cask-icons.tar, and cask-screenshots.tar: the Mac App Store's screenshots of the apps it sells.)
  got=$WORK/cask-icons
  # Only a run of the repo's own main, scheduled or started by hand: a pull request's run (whose
  # branch a fork can call main, with its own copy of the workflow) is never taken.
  run=$(gh api "repos/${ICONS_REPO:-shiolabs/nami}/actions/workflows/cask-icons.yml/runs?branch=main&status=success&per_page=50" \
    --jq '[.workflow_runs[] | select((.event == "schedule" or .event == "workflow_dispatch") and .head_branch == "main" and .head_repository.full_name == .repository.full_name)][0].id // empty' 2>/dev/null) || run=
  if [ -n "$run" ]; then
    rm -rf "$got.new"
    if gh run download "$run" -R "${ICONS_REPO:-shiolabs/nami}" -n cask-icons -D "$got.new" >/dev/null && [ -s "$got.new/cask-icons.tar" ]; then
      rm -rf "$got" && mv "$got.new" "$got"
      echo "   from run $run"
    fi
    rm -rf "$got.new"
  fi
  if [ -s "$got/cask-icons.tar" ]; then cask_icons=$got; else echo "   none (no run of cask-icons.yml to take them from): the catalog goes up without them"; fi ;;
esac

echo "== signed"
# The key: KEY_DIR's, or KEY_FILE's in a folder of this run's own, gone when it ends. Its public
# half must be the one packaging/catalog-keys lists; none is made (NO_KEYGEN).
keys=$KEY_DIR
if [ -n "${KEY_FILE:-}" ]; then
  keys=$(mktemp -d) && chmod 700 "$keys"
  trap 'rm -rf "$keys"' EXIT
  (umask 077 && cp "$KEY_FILE" "$keys/$KEY_NAME.secret")
fi
[ -s "$keys/$KEY_NAME.secret" ] || { echo "no secret for $KEY_NAME (KEY_DIR=$KEY_DIR, or KEY_FILE)"; exit 1; }
secret=$(tr -d ' \r\n' < "$keys/$KEY_NAME.secret")
[ "${secret%%:*}" = "$KEY_NAME" ] || { echo "the secret in $keys/$KEY_NAME.secret is another key's (${secret%%:*})"; exit 1; }
public="$KEY_NAME:$(printf '%s' "${secret#*:}" | base64 -d | tail -c 32 | base64 | tr -d '\n')"
unset secret
[ "$public" = "$catalog_key" ] || { echo "the secret for $KEY_NAME isn't the key packaging/catalog-keys lists ($catalog_key)"; exit 1; }
[ "$keys" = "$KEY_DIR" ] && [ -e "$keys/$KEY_NAME.public" ] || printf '%s\n' "$public" > "$keys/$KEY_NAME.public"
rm -rf "$site"
tools index env OUT="$out" SYSTEM="$SYSTEM" CATALOG_ONLY=1 NO_KEYGEN=1 KEY_NAME="$KEY_NAME" KEY_DIR="$keys" BASE_URL="$BASE_URL" CASK_ICONS="$cask_icons" packaging/publish.sh "$site"
if [ -n "${KEY_FILE:-}" ]; then rm -rf "$keys"; trap - EXIT; fi
check_signed "$rev"
if [ -n "${SIGNED_ONLY:-}" ]; then
  echo "signed and checked in $site; SIGNED_ONLY: not uploaded"
  exit 0
fi

echo "== uploaded"
if [ -e "$ENV_FILE" ]; then set -a; . "$ENV_FILE"; set +a; fi
tools index env CATALOG_ONLY=1 packaging/deploy-r2.sh "$site"
now=$(curl -fsS "$BASE_URL/menu/$live_channel")
[ "$now" = "$rev" ] || { echo "uploaded, but the site still says $now"; exit 1; }
rm -rf "$out.old"
echo "catalog $rev ($SYSTEM) is live"
