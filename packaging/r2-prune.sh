#!/bin/sh
# What's kept in the R2 bucket, so frequent publishing can't outgrow its free
# storage. releases: the newest six without an ISO (a nami of a few versions ago still
# downloads its nami-gui, and a Homebrew not updated yet its nami), the newest with namiOS's ISO (gigabytes,
# and not in every release), the ones releases/latest-iso and latest-iso-aarch64 name, and the one
# releases/latest-image names (the image older namiOS Installers write:
# kept until they're let go). catalogs: the ones uploaded in the last 14 days, the newest four
# however old, and the ones a channel names. A computer follows a new catalog with its daily
# update, or days later if it was off: until then it reads versions and build definitions
# from its own. (A project's
# nami.lock pinned to an older one still works where it's been used: nami keeps
# a copy; a fresh clone needs `nami update`.) objects: the catalogs' files
# kept by content (menu/objects/, packaging/catalog-objects.py) that no
# catalog in the bucket names in its files.json (or a Mac's files-<system>.json, its icons of
# Homebrew's casks) any more, nor a kept package search's Flathub file (its apps' icons,
# packaging/packages-data.py), and that are over a
# day old (a catalog being uploaded has its objects up before its files.json).
# search: the package search's folders (packaging/packages-data.py), but the one
# search/live names and the newest other (a page open since still asks it for
# descriptions).
# R2_DRY=1: only say what would go.
# rclone's r2: remote comes from the environment, as packaging/deploy-r2.sh sets it.
# usage: [BUCKET=namios] [R2_DRY=1] packaging/r2-prune.sh releases|catalogs|objects|search
set -eu
BUCKET=${BUCKET:-namios}
purge() {
  case $1 in releases/?*|menu/?*|search/?*) ;; *) echo "not removing $1"; exit 1 ;; esac
  echo "removing $1"
  [ -n "${R2_DRY:-}" ] || rclone purge "r2:$BUCKET/$1" --fast-list
}
case ${1:?releases or catalogs} in
  releases)
    latest=$(rclone cat "r2:$BUCKET/releases/latest")
    [ -n "$latest" ] || { echo "no releases/latest: nothing removed"; exit 1; }
    iso=$(rclone lsf "r2:$BUCKET/releases" -R --files-only --include '*.iso' | cut -d/ -f1 | sort -V | tail -1)
    # The one the namiOS USB Writer and the pages offer (packaging/publish.sh
    # writes it): kept, whatever the listing says.
    named=$(rclone cat "r2:$BUCKET/releases/latest-iso" 2>/dev/null | tr -d '[:space:]') || named=
    # (And ARM's, releases/latest-iso-aarch64, which the pages offer.)
    arm=$(rclone cat "r2:$BUCKET/releases/latest-iso-aarch64" 2>/dev/null | tr -d '[:space:]') || arm=
    # And the image older Installers write, named by releases/latest-image (nothing
    # writes it now): kept as it is, until those Installers are let go.
    old=$(rclone cat "r2:$BUCKET/releases/latest-image" 2>/dev/null | tr -d '[:space:]') || old=
    # A release's files without an ISO are some 200 MB: KEEP of them.
    with_iso=$(rclone lsf "r2:$BUCKET/releases" -R --files-only --include '*.iso' | cut -d/ -f1 | sort -u)
    all=$(rclone lsf "r2:$BUCKET/releases" --dirs-only | tr -d /)
    recent=$(for v in $all; do echo "$with_iso" | grep -qxF "$v" || echo "$v"; done | sort -V | tail -"${KEEP:-6}")
    for v in $all; do
      ! echo "$recent" | grep -qxF "$v" || continue
      [ "$v" = "$latest" ] || [ "$v" = "$iso" ] || [ "$v" = "$named" ] || [ "$v" = "$arm" ] || [ "$v" = "$old" ] || purge "releases/$v"
    done ;;
  catalogs)
    current=$(rclone cat "r2:$BUCKET/menu/nixos-unstable")
    [ -n "$current" ] || { echo "no current catalog: nothing removed"; exit 1; }
    # (And the release each Mac's channel names, menu/nixos-unstable.<system>: made apart.)
    for f in $(rclone lsf "r2:$BUCKET/menu" --files-only --include '/nixos-unstable.*'); do
      current="$current $(rclone cat "r2:$BUCKET/menu/$f" | tr -d '[:space:]')"
    done
    rclone lsf "r2:$BUCKET/menu" -R --files-only --include '/*/git-revision' --format tp --fast-list --use-server-modtime |
      sort -r | sed -n '5,$p' | awk -F';' -v from="$(date -u -d '14 days ago' '+%Y-%m-%d %H:%M:%S')" '$1 < from' |
      sed 's/.*;\(.*\)\/git-revision$/\1/' | while read -r rev; do
        case " $current " in *" $rev "*) ;; *) purge "menu/$rev" ;; esac
      done ;;
  objects)
    work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
    # Every catalog left, and what each names: if any can't be read, nothing goes.
    rclone lsf "r2:$BUCKET/menu" -R --files-only --include '/*/files.json' --include '/*/files-*-darwin.json' --fast-list | sed 's|^|menu/|' > "$work/manifests"
    # And the package searches' Flathub files (the search keeps two folders), each naming its apps' icons.
    rclone lsf "r2:$BUCKET/search" -R --files-only --include '/*/flathub-*.json' --fast-list | sed 's|^|search/|' >> "$work/manifests"
    : > "$work/list"
    while read -r m; do
      case $m in menu/*/files.json|menu/*/files-*-darwin.json|search/*/flathub-*.json) ;; *) continue ;; esac
      f=$work/$(echo "$m" | tr / _)
      { rclone cat "r2:$BUCKET/$m" > "$f" && python3 -I -c 'import json, sys; json.load(open(sys.argv[1]))' "$f"; } ||
        { echo "can't read $m: no objects removed"; exit 1; }
      echo "$f" >> "$work/list"
    done < "$work/manifests"
    python3 -I packaging/catalog-objects.py --referenced < "$work/list" > "$work/named"
    # Over a day old: R2's listing gives each one's upload time.
    day=$(date -u -d '1 day ago' '+%Y-%m-%d %H:%M:%S')
    rclone lsf "r2:$BUCKET/menu/objects" --files-only --format tp --separator ';' --use-server-modtime --fast-list |
      awk -F';' -v day="$day" '$1 < day { print $2 }' | { grep -E '^[0-9a-f]{64}$' || true; } | sort > "$work/old"
    comm -23 "$work/old" "$work/named" > "$work/unnamed"
    n=$(wc -l < "$work/unnamed")
    echo "objects: $(wc -l < "$work/named") named by $(wc -l < "$work/list") catalogs and searches; removing $n"
    [ "$n" -eq 0 ] || [ -n "${R2_DRY:-}" ] || rclone delete "r2:$BUCKET/menu/objects" --files-from "$work/unnamed" --no-traverse ;;
  search)
    live=$(rclone cat "r2:$BUCKET/search/live" | sed -n 's/.*"v": *"\([^"]*\)".*/\1/p')
    [ -n "$live" ] || { echo "no search/live: nothing removed"; exit 1; }
    rclone lsf "r2:$BUCKET/search" -R --files-only --include '/*/names.json' --format tp --separator ';' --use-server-modtime --fast-list |
      sort -r | sed 's/.*;\(.*\)\/names.json$/\1/' | grep -vx "$live" | sed -n '2,$p' | while read -r v; do
        purge "search/$v"
      done ;;
  *) echo "releases, catalogs, objects or search"; exit 1 ;;
esac
