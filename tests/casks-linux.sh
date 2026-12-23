#!/usr/bin/env sh
# casks-linux: Homebrew's casks that have a version for Linux, without Homebrew, on Ubuntu 22.04:
# - search, info and check know them; a Mac's app is left out, saying so
# - programs (one file, an archive, a command with its variables), an AppImage with its menu
#   entry and icon, an editor whose cask edits its menu entry, fonts; each one's programs run
# - a cask from someone's tap, asked about first and pinned to its commit
# - nami.lock has each download's sha256; remove, undo and upgrade
# It fetches the casks from their makers and Homebrew's lists.
# usage: tests/casks-linux.sh <index.json.xz or index.json> [image]
set -eu
cd "$(dirname "$0")/.."
PATH="$PWD/tests/lib:$PATH"   # docker, or rootless podman where there is none
index=$(realpath "${1:?index}")
image=${2:-ubuntu:22.04}
case $index in *.xz) at=/i.xz ;; *) at=/i.json ;; esac
# shellcheck disable=SC2086 # NAMI_TEST_DOCKER_ARGS is words
docker run --rm --privileged ${NAMI_TEST_DOCKER_ARGS:-} -v "$PWD/${NAMI_BIN:-target/release/nami}":/new/nami:ro -v "$PWD":/src:ro -v "$index":$at:ro -e NAMI_TEST_INDEX=$at \
  -v "$PWD/tests/casks-linux-inner.sh":/run.sh:ro "$image" \
  bash -c "apt-get -qq update >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get -qq install -y python3 sudo ca-certificates fontconfig xvfb >/dev/null && bash /run.sh"
