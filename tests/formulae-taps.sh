#!/usr/bin/env sh
# formulae-taps: formulae from people's Homebrew taps on Linux, on Ubuntu 22.04:
# - one with a bottle for Linux (brewsci/bio/psmc)
# - one without, whose install only puts files in place (charmbracelet/tap/gum): nothing runs
# - ones built from source by running their file, in the sandbox: make with a library
#   (mhzawadi/cbonsai/cbonsai) and CMake, a library (PX4/px4/fastcdr)
# - each asked about first; a source build's yes is to its file; nami.lock carries it
# It fetches from the taps on GitHub, Homebrew (ghcr.io) and the makers.
# usage: tests/formulae-taps.sh <index.json.xz or index.json> [image]
set -eu
cd "$(dirname "$0")/.."
PATH="$PWD/tests/lib:$PATH"   # docker, or rootless podman where there is none
index=$(realpath "${1:?index}")
image=${2:-ubuntu:22.04}
case $index in *.xz) at=/i.xz ;; *) at=/i.json ;; esac
# shellcheck disable=SC2086 # NAMI_TEST_DOCKER_ARGS is words
docker run --rm --privileged ${NAMI_TEST_DOCKER_ARGS:-} -v "$PWD/${NAMI_BIN:-target/release/nami}":/new/nami:ro -v "$PWD":/src:ro -v "$index":$at:ro -e NAMI_TEST_INDEX=$at \
  -v "$PWD/tests/formulae-taps-inner.sh":/run.sh:ro "$image" \
  bash -c "apt-get -qq update >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get -qq install -y python3 sudo ca-certificates >/dev/null && bash /run.sh"
