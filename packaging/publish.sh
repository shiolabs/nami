#!/bin/sh
# Builds the static site Nami installs from, ready to upload to any static
# host (GitHub Pages/Releases, R2, S3...):
#
#   install                          the installer: curl -fsSL $BASE_URL/install | sh
#   uninstall                        the uninstaller: curl -fsSL $BASE_URL/uninstall | sh
#   releases/latest                  the current version
#   releases/latest-iso              the newest version with namiOS's ISO (the USB Writer's)
#   releases/latest-iso-aarch64      the newest version with namiOS's ISO for ARM
#   releases/<v>/nami-<v>-x86_64-linux.tar.gz, SHA256SUMS
#   releases/<v>/notes.md            what's new (docs/releases/<v>.md), in SHA256SUMS
#   releases/<v>/nami-<v>-x86_64-linux.run          offline installer, if dist/ has it
#   releases/<v>/namios-<v>-x86_64.iso              namiOS's ISO, to try and install, if dist/ has it
#                                                   (packaging/namios-image.sh)
#   releases/<v>/namios-<v>-aarch64.iso             the same for ARM computers, if dist/ has it
#                                                   (ARCH=aarch64 packaging/namios-image.sh)
# (releases/latest-image, from before: the release whose namiOS image, namios-<v>-x86_64.img.xz,
# older namiOS Installers write. Nothing writes it now; it stays in the bucket as it is, and
# packaging/r2-prune.sh keeps its release, until those Installers are let go.)
#   menu/<channel>                   a channel: names the current release dir
#   menu/<rev>/index-x86_64-linux.json.xz(.sig)   the catalog, signed
#   menu/<rev>/icons-128.tar         app icons (hashes in the catalog)
#   menu/<rev>/defs/                 build definitions (and closure parts), in 4096
#                                    shards by sha256, fetched one at a time (index/defs.py)
#   menu/<rev>/drvs/                 build closures in one piece, fetched one at a time
#   menu/<rev>/versions/             earlier versions of each package, fetched one at a time
#   menu/<rev>/index-x86_64-linux.json.sig   the catalog's JSON signed, to check a patch's result
#   menu/<rev>/patches/<sha256>.zst  the patch to it from the catalog with that sha256 (its JSON):
#                                    a computer with that one downloads this, not the whole catalog
#   menu/<rev>/files.json            versions/, defs/, drvs/, icons-128.tar and each icon, by
#                                    sha256: they're kept once for every catalog, in
#   menu/objects/<sha256>            (packaging/catalog-objects.py; site/worker.js serves
#                                    them by their names; packaging/deploy-r2.sh uploads new ones)
#   cache/                           extra apps (packaging/apps), as a binary cache
#   releases/<v>/nami-<v>-aarch64-darwin.tar.gz, nami-<v>-x86_64-darwin.tar.gz
#                                    nami for Macs, if dist/ has them (the public repo's macos.yml,
#                                    dev/public/macos.yml here, builds them; dev/publish MAC=1
#                                    downloads them: gh run download -n nami-macos -D dist), in SHA256SUMS
#   releases/<v>/nami-<v>-aarch64-linux.tar.gz
#                                    nami for ARM Linux, if dist/ has it (the public repo's arm-linux.yml,
#                                    dev/public/arm-linux.yml here; dev/publish ARM=1:
#                                    gh run download -n nami-aarch64-linux -D dist), in SHA256SUMS
#   releases/<v>/nami-gui-<v>-x86_64-linux.tar.gz, nami-gui-<v>-aarch64-linux.tar.gz
#                                    nami's window (packaging/gui-release.sh; ARM Linux's by the
#                                    same arm-linux.yml, if dist/ has it: -n nami-gui-aarch64-linux),
#                                    each the one examples/packages/nami-gui names, in SHA256SUMS
#   menu/<rev>/index-aarch64-linux.json.xz(.sig)  ARM Linux's catalog (SYSTEM=aarch64-linux
#                                    CATALOG_ONLY=1), with menu/<channel>.aarch64-linux, as a Mac's:
#   menu/<rev>/index-aarch64-darwin.json.xz(.sig), index-x86_64-darwin.json.xz(.sig)
#                                    a Mac's catalog (SYSTEM=aarch64-darwin CATALOG_ONLY=1), with
#   menu/<channel>.<system>          its channel: the release a Mac's catalog is in (Macs read it
#                                    before menu/<channel>; their catalog is made apart, from the
#                                    nixpkgs that has Mac builds, and may be another release)
#   menu/<rev>/icons-<system>.tar, files-<system>.json, menu/objects/<sha256>
#                                    a Mac's icons of Homebrew's casks and App Store screenshots (CASK_ICONS=<folder>,
#                                    packaging/publish-cask-icons.py): their sha256s in its catalog
#
# Only the catalog is signed; it lists the sha256 of every icon and build
# definition, so the host doesn't have to be trusted. Extra apps' entries
# name cache/ and its key (tray-apps-1, also in $KEY_DIR); the cache's
# narinfos are signed with it (packaging/publish-apps.sh). The signing key stays
# in $KEY_DIR (default ~/.config/tray-publish), never in the site or repo.
# KEY_NAME: a release's key is one in packaging/keys; a catalog's (CATALOG_ONLY)
# one in packaging/catalog-keys, which signs nothing else (refused here for a
# release or the installer). NO_KEYGEN=1: a key that isn't in KEY_DIR stops it,
# rather than a new one being made.
#
# Needs target/release/nami, dist/nami-gui-<v>-x86_64-linux.tar.gz
# (packaging/gui-release.sh, before nami is built; and ARM Linux's, before it too, for an ARM
# release) and out/ (see
# packaging/bundle.sh; OUT=<dir> for another).
# CATALOG_ONLY=1 makes just a new catalog (menu/<rev>, menu/<channel>), in a
# site of its own, to upload next to the release already there
# (packaging/catalog-update.sh).
# RELEASE_ONLY=1 makes just the release (releases/<v>, releases/latest), to
# upload next to the catalog already there: no out/, and so no Nix, needed.
# Enough for computers to update; the installer stays as it was.
# INSTALLER_ONLY=1 makes just the installer (install, and uninstall), for the release and
# catalog already there: nothing built, nothing signed.
# The installer knows the keys in packaging/keys (and KEY_NAME's), and has a
# computer trust the ones the release and the catalog are signed with.
# A new catalog has patches from the one BASE_URL's channel names now, and
# from PATCH_FROM's (releases, space-separated): from this site, else BASE_URL.
# SYSTEM=aarch64-darwin (or x86_64-darwin) with CATALOG_ONLY=1 makes a Mac's catalog
# (index/build-index.sh's, in OUT): menu/<rev>/index-<system>.json.xz, signed, its patches
# from the Mac catalog before, and menu/<channel>.<system>; with CASK_ICONS=<folder> (cask-icons.yml's artifact), the
# icons of Homebrew's casks and their App Store screenshots in it and beside it. Nothing of Linux's is touched.
# SYSTEM=aarch64-linux the same for ARM Linux's: menu/<rev>/index-aarch64-linux.json.xz and
# menu/<channel>.aarch64-linux; x86_64's catalog and menu/<channel> stay as they are.
# usage: [BASE_URL=https://namios.dev] [CHANNEL=nixos-unstable] [KEY_NAME=tray-3] [SYSTEM=x86_64-linux]
#        [KEY_DIR=...] [OUT=out] [CATALOG_ONLY=1] [RELEASE_ONLY=1] [INSTALLER_ONLY=1] [NO_APPS=1] [CASK_ICONS=...]
#        [PATCH_FROM="<rev> ..."]
#        packaging/publish.sh [site-dir (default dist/site)]
set -eu
cd "$(dirname "$0")/.."
BASE_URL=${BASE_URL:-https://namios.dev}
CHANNEL=${CHANNEL:-nixos-unstable}
KEY_NAME=${KEY_NAME:-tray-3}
KEY_DIR=${KEY_DIR:-$HOME/.config/tray-publish}
site=$(realpath -m "${1:-dist/site}")
out=$(realpath -m "${OUT:-out}")
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
SYSTEM=${SYSTEM:-x86_64-linux}
case $SYSTEM in
  x86_64-linux) ;;
  aarch64-linux|aarch64-darwin|x86_64-darwin) [ -n "${CATALOG_ONLY:-}" ] || { echo "SYSTEM=$SYSTEM: its catalog goes up by itself (CATALOG_ONLY=1)"; exit 1; } ;;
  *) echo "SYSTEM is x86_64-linux, aarch64-linux, aarch64-darwin or x86_64-darwin, not $SYSTEM"; exit 1 ;;
esac
# (Here it makes a catalog, or the installer: releases are made where their key is.)
[ -n "${CATALOG_ONLY:-}${INSTALLER_ONLY:-}" ] || { echo "CATALOG_ONLY=1 (a catalog) or INSTALLER_ONLY=1 (the installer)"; exit 1; }
# installer: $site/install, knowing packaging/keys and KEY_NAME's key; and $site/uninstall.
installer() {
  [ -e "$KEY_DIR/$KEY_NAME.public" ] || { echo "no key $KEY_NAME in $KEY_DIR"; exit 1; }
  key=$(cat "$KEY_DIR/$KEY_NAME.public")
  # (A catalog key never: the installer checks releases with these, and nami knows its catalog keys itself.)
  if grep -v '^#' packaging/catalog-keys | grep -qxF "$key"; then
    echo "$KEY_NAME signs catalogs alone (packaging/catalog-keys): the installer names a release key (packaging/keys)"; exit 1
  fi
  if grep -v '^#' packaging/keys | grep "^${key%%:*}:" | grep -qvxF "$key"; then
    echo "packaging/keys has another ${key%%:*} than $KEY_DIR/$KEY_NAME.public"; exit 1
  fi
  keys=$( { grep -v '^#' packaging/keys | grep .; echo "$key"; } | awk '!seen[$0]++' | tr '\n' ' ' | sed 's/ $//')
  mkdir -p "$site"
  sed -e "s|@BASE@|$BASE_URL|g" -e "s|@CHANNEL@|$CHANNEL|g" -e "s|@KEYS@|$keys|g" -e "s|@KEY@|$key|g" \
    packaging/install-web.sh > "$site/install"
  sed -e "s|@BASE@|$BASE_URL|g" packaging/uninstall-web.sh > "$site/uninstall"
}
if [ -n "${INSTALLER_ONLY:-}" ]; then
  installer
  echo "installer ready: $site/install (releases signed by $key; knows $keys)"
  echo "  upload it with INSTALLER_ONLY=1 packaging/deploy-r2.sh $site"
  exit 0
fi
[ -e target/release/nami ] || { echo "missing target/release/nami"; exit 1; }
[ -n "${CATALOG_ONLY:-}${NAMIOS_INSTALLER_ONLY:-}" ] || mkdir -p "$site/releases/$version"
if [ -z "${RELEASE_ONLY:-}${NAMIOS_INSTALLER_ONLY:-}" ] && [ "$SYSTEM" = x86_64-linux ]; then
rev=$(cut -c1-12 "$out/git-revision")
for f in "$out/index-x86_64-linux.json.xz" "$out/icons.tar" "$out/drvs" "$out/git-revision"; do
  [ -e "$f" ] || { echo "missing $f"; exit 1; }
done
menu=$site/menu/$rev
rm -rf "$menu" && mkdir -p "$menu"

echo "== catalog $rev"
python3 -I packaging/publish-icons.py "$out/index-x86_64-linux.json.xz" "$out/icons.tar" "$menu/index-x86_64-linux.json.xz" "$menu/icons-128.tar"
# Build definitions in shards (index/defs.py: a few thousand files, not one
# per package), and the closures in one piece, which every nami reads from drvs/.
python3 -I index/defs.py "$out" "$menu/drvs"
cp -al "$out/defs" "$menu/defs" 2>/dev/null || cp -r "$out/defs" "$menu/defs"
[ -d "$out/versions" ] && { cp -al "$out/versions" "$menu/versions" 2>/dev/null || cp -r "$out/versions" "$menu/versions"; }
cp "$out/git-revision" "$menu/git-revision"   # the nixpkgs commit, for `nami usb`
# The site picker's package search, for this catalog (site/src/pages/build.astro loads it).
python3 -I packaging/picker-index.py "$menu/index-x86_64-linux.json.xz" > "$menu/picker.json"

echo "== extra apps (packaging/apps)"
if [ -n "${NO_APPS:-}" ]; then
  echo "NO_APPS: left out"
else
  BASE_URL=$BASE_URL KEY_DIR=$KEY_DIR packaging/publish-apps.sh "$menu/index-x86_64-linux.json.xz" "$menu/icons-128.tar" "$site/cache" "$out/index-x86_64-linux.json.xz"
fi

fi

echo "== signing with $KEY_NAME ($KEY_DIR)"
mkdir -p "$KEY_DIR" && chmod 700 "$KEY_DIR"
# A catalog key (packaging/catalog-keys) signs catalogs alone: never a release, nor an
# installer that would name it as the releases' key.
if [ -z "${CATALOG_ONLY:-}" ] && [ -e "$KEY_DIR/$KEY_NAME.public" ] && grep -v '^#' packaging/catalog-keys | grep -qxF "$(cat "$KEY_DIR/$KEY_NAME.public")"; then
  echo "$KEY_NAME signs catalogs alone (packaging/catalog-keys): a release is signed with a key in packaging/keys"; exit 1
fi
# NO_KEYGEN=1: a key that isn't there stops it, instead of a new one being made
# (packaging/catalog-update.sh: the catalog's key is the one packaging/catalog-keys lists).
if [ ! -e "$KEY_DIR/$KEY_NAME.secret" ] && [ -n "${NO_KEYGEN:-}" ]; then
  echo "no key $KEY_NAME in $KEY_DIR (NO_KEYGEN: none is made)"; exit 1
fi
# sign <file>: writes <file>.sig with the catalog key. Also used for the
# release's SHA256SUMS, which `nami self-update` checks the same way.
# nami runs as root of a user namespace (or as root, when it is: a container),
# with a scratch root whose keys directory is $KEY_DIR; without user namespaces,
# in Docker (with a nami that runs in Ubuntu: one built by Nix's dev shell doesn't).
if [ "$(id -u)" = 0 ] || unshare -r true 2>/dev/null; then
  sign() {
    troot=$(mktemp -d) && mkdir -p "$troot/nix/var/nami" && ln -s "$KEY_DIR" "$troot/nix/var/nami/keys"
    if [ "$(id -u)" = 0 ]; then t() { NAMI_ROOT=$troot "$PWD/target/release/nami" "$@" >/dev/null; }
    else t() { NAMI_ROOT=$troot unshare -r "$PWD/target/release/nami" "$@" >/dev/null; }; fi
    [ -e "$KEY_DIR/$KEY_NAME.secret" ] || t keygen "$KEY_NAME"
    t catalog sign "$1" --key "$KEY_NAME"
    rm -rf "$troot"
  }
elif command -v docker >/dev/null 2>&1; then
  sign() {
    d=$(dirname "$1") f=$(basename "$1")
    docker run --rm -v "$PWD/target/release/nami":/usr/local/bin/nami:ro -v "$KEY_DIR":/nix/var/nami/keys \
      -v "$d":/d ubuntu:24.04 sh -euc "
        [ -e /nix/var/nami/keys/$KEY_NAME.secret ] || nami keygen $KEY_NAME >/dev/null 2>&1
        nami catalog sign /d/$f --key $KEY_NAME >/dev/null
        chown -R $(id -u):$(id -g) /nix/var/nami/keys /d"
  }
else
  echo "can't sign here: no user namespaces (unshare -r) and no Docker"; exit 1
fi
# unxz <file>: what's in it, on stdout.
unxz() { python3 -I -c 'import lzma, shutil, sys; shutil.copyfileobj(lzma.open(sys.argv[1]), sys.stdout.buffer)' "$1"; }
# patches: patches/<sha256 of an older catalog's JSON>.zst in $menu, to the
# new catalog's JSON ($menu/index-$SYSTEM.json), from the catalog
# computers have now (BASE_URL's channel's: a Mac's own) and PATCH_FROM's.
patches() {
  channel=$CHANNEL; [ "$SYSTEM" = x86_64-linux ] || channel=$CHANNEL.$SYSTEM
  was=$(curl -fsS "$BASE_URL/menu/$channel" 2>/dev/null | tr -d '[:space:]') || was=
  tmp=$(mktemp -d)
  for r in $was ${PATCH_FROM:-}; do
    case $r in "$rev"|*[!A-Za-z0-9._-]*) continue ;; esac
    if [ -e "$site/menu/$r/index-$SYSTEM.json.xz" ]; then
      unxz "$site/menu/$r/index-$SYSTEM.json.xz" > "$tmp/old.json"
    elif curl -fsS -o "$tmp/old.json.xz" "$BASE_URL/menu/$r/index-$SYSTEM.json.xz"; then
      unxz "$tmp/old.json.xz" > "$tmp/old.json"
    else
      echo "no catalog $r to make a patch from"; continue
    fi
    mkdir -p "$menu/patches"
    target/release/nami catalog patch "$tmp/old.json" "$menu/index-$SYSTEM.json" "$menu/patches/$(sha256sum "$tmp/old.json" | cut -d' ' -f1).zst"
  done
  rm -rf "$tmp"
}
# A Mac's catalog, or ARM Linux's: its index only (no build definitions or, for now,
# histories: nothing's built on a Mac; a Mac's icons are those of Homebrew's casks alone,
# CASK_ICONS), in the release folder of the nixpkgs it was made from, beside x86_64 Linux's
# when that's the same one. Its own channel file says where it is; x86_64 Linux's catalog
# and channel stay as they are.
if [ "$SYSTEM" != x86_64-linux ]; then
  rev=$(cut -c1-12 "$out/git-revision")
  [ -e "$out/index-$SYSTEM.json.xz" ] || { echo "missing $out/index-$SYSTEM.json.xz (SYSTEM=$SYSTEM index/build-index.sh)"; exit 1; }
  menu=$site/menu/$rev
  mkdir -p "$menu"
  cp "$out/index-$SYSTEM.json.xz" "$menu/"
  # A Mac's: the icons of Homebrew's casks and the App Store's screenshots (CASK_ICONS, the folder of the public repo's cask-icons.yml's
  # artifact), each one's sha256 in the catalog before it's signed, the files beside it.
  case $SYSTEM in *-darwin)
    if [ -n "${CASK_ICONS:-}" ]; then
      python3 -I packaging/publish-cask-icons.py "$menu/index-$SYSTEM.json.xz" "$CASK_ICONS" "$SYSTEM"
    else
      echo "no CASK_ICONS: the catalog has no icons of Homebrew's casks"
    fi ;;
  esac
  # A Mac's unfree packages' build definitions (index/in-container.sh), in folders of the
  # platform's own (index.rs's beside): Linux's may share this release folder.
  if [ -d "$out/defs" ]; then
    rm -rf "$menu/drvs-$SYSTEM" "$menu/defs-$SYSTEM"
    python3 -I index/defs.py "$out" "$menu/drvs-$SYSTEM"
    cp -r "$out/defs" "$menu/defs-$SYSTEM"
  fi
  # (Where the folder isn't Linux's too, this lets r2-prune.sh tell its age.)
  [ -e "$menu/git-revision" ] || cp "$out/git-revision" "$menu/git-revision"
  if [ -d "$out/versions-$SYSTEM" ]; then
    rm -rf "$menu/versions-$SYSTEM" && cp -r "$out/versions-$SYSTEM" "$menu/versions-$SYSTEM"
    sign "$menu/versions-$SYSTEM"
  fi
  sign "$menu/index-$SYSTEM.json.xz"
  unxz "$menu/index-$SYSTEM.json.xz" > "$menu/index-$SYSTEM.json"
  sign "$menu/index-$SYSTEM.json"
  patches
  rm "$menu/index-$SYSTEM.json"
  echo "$rev" > "$site/menu/$CHANNEL.$SYSTEM"
  echo
  echo "$SYSTEM catalog ready: $menu (signed by $(cat "$KEY_DIR/$KEY_NAME.public")), channel $site/menu/$CHANNEL.$SYSTEM"
  echo "  upload it with CATALOG_ONLY=1 packaging/deploy-r2.sh $site"
  exit 0
fi
if [ -z "${RELEASE_ONLY:-}" ]; then
  sign "$menu/index-x86_64-linux.json.xz"
  # The version histories: each shard signed too (fetched one at a time).
  [ ! -d "$menu/versions" ] || sign "$menu/versions"
  # The JSON in it signed as well (only the signature is published): what a
  # patch from an older catalog makes is checked against it.
  unxz "$menu/index-x86_64-linux.json.xz" > "$menu/index-x86_64-linux.json"
  sign "$menu/index-x86_64-linux.json"
  patches
  rm "$menu/index-x86_64-linux.json"
  # What's kept by content, for every catalog at once (menu/objects/).
  python3 -I packaging/catalog-objects.py "$site/menu" "$rev"
fi
[ -e "$KEY_DIR/$KEY_NAME.public" ] || { echo "no key $KEY_NAME in $KEY_DIR"; exit 1; }
key=$(cat "$KEY_DIR/$KEY_NAME.public")
if [ -z "${RELEASE_ONLY:-}" ]; then
  mkdir -p "$site/menu"
  echo "$rev" > "$site/menu/$CHANNEL"
fi
if [ -n "${CATALOG_ONLY:-}" ]; then
  echo
  echo "catalog ready: $site/menu/$rev (signed by $key); upload it with CATALOG_ONLY=1 packaging/deploy-r2.sh $site"
  exit 0
fi
