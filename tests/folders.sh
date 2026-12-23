#!/usr/bin/env sh
# folders: a user.nami.yaml made of a person's own package folders, on Ubuntu (the setup of
# nami's issue 2): each folder is the packages it lists, never the catalog's package that happens
# to have the folder's name; its files, env and lines apply; and apply says nothing is left out.
# usage: tests/folders.sh <index.json.xz or index.json>
set -eu
cd "$(dirname "$0")/.."
PATH="$PWD/tests/lib:$PATH"   # docker, or rootless podman where there is none
index=$(realpath "${1:?index}")
case $index in *.xz) at=/i.xz ;; *) at=/i.json ;; esac
# shellcheck disable=SC2086 # NAMI_TEST_DOCKER_ARGS is words
docker run --rm --privileged ${NAMI_TEST_DOCKER_ARGS:-} -v "$PWD/target/release/nami":/new/nami:ro -v "$PWD":/src:ro -v "$index":$at:ro -e NAMI_TEST_INDEX=$at \
  -v "$PWD/tests/folders-inner.sh":/run.sh:ro ubuntu:24.04 \
  bash -c "apt-get -qq update >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get -qq install -y jq >/dev/null && bash /run.sh"
