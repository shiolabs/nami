#!/usr/bin/env sh
# formulae: Homebrew's formulae on Linux, without Homebrew, on Ubuntu 22.04, whose glibc is older
# than the bottles need:
# - search, info and check know them; one that's a Mac's alone says so
# - the folder they go in is made once, by a person with sudo; installs then take none
# - jq (its own libraries), bat (GCC's), openssl@3 (a bottle for that folder alone), node (steps
#   after its bottle) and yt-dlp (Python and what it needs) run
# - nami.lock has each bottle's sha256, --locked puts the same ones back, a bottle that isn't what
#   it should be is refused; remove, undo and cleaning up
# It fetches the bottles from Homebrew (ghcr.io).
# usage: tests/formulae.sh <index.json.xz or index.json> [image]
set -eu
cd "$(dirname "$0")/.."
PATH="$PWD/tests/lib:$PATH"   # docker, or rootless podman where there is none
index=$(realpath "${1:?index}")
image=${2:-ubuntu:22.04}
case $index in *.xz) at=/i.xz ;; *) at=/i.json ;; esac
# shellcheck disable=SC2086 # NAMI_TEST_DOCKER_ARGS is words
docker run --rm --privileged ${NAMI_TEST_DOCKER_ARGS:-} -v "$PWD/target/release/nami":/new/nami:ro -v "$PWD":/src:ro -v "$index":$at:ro -e NAMI_TEST_INDEX=$at \
  -v "$PWD/tests/formulae-inner.sh":/run.sh:ro "$image" \
  bash -c "apt-get -qq update >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get -qq install -y python3 sudo ca-certificates >/dev/null && bash /run.sh"
