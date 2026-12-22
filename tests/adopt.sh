#!/usr/bin/env sh
# adopt: programs installed from outside nami, on Ubuntu, are noticed and brought in:
# - htop by `apt install`, ruff by `pip install --user`, prettier by an `npm install -g` (its
#   record, as npm leaves it)
# - `nami status` counts them, `nami state --json` lists each with what installs it with nami
# - `nami adopt htop ruff` installs them with nami and lists them in user.nami.yaml; they are
#   no longer from outside, and `nami undo` makes them so again
# usage: tests/adopt.sh <index.json.xz or index.json>
set -eu
cd "$(dirname "$0")/.."
PATH="$PWD/tests/lib:$PATH"   # docker, or rootless podman where there is none
index=$(realpath "${1:?index}")
case $index in *.xz) at=/i.xz ;; *) at=/i.json ;; esac
# shellcheck disable=SC2086 # NAMI_TEST_DOCKER_ARGS is words
docker run --rm --privileged ${NAMI_TEST_DOCKER_ARGS:-} -v "$PWD/target/release/nami":/new/nami:ro -v "$PWD":/src:ro -v "$index":$at:ro -e NAMI_TEST_INDEX=$at \
  -v "$PWD/tests/adopt-inner.sh":/run.sh:ro ubuntu:24.04 \
  bash -c "apt-get -qq update >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get -qq install -y jq python3 python3-pip htop >/dev/null && bash /run.sh"
