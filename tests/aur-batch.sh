#!/usr/bin/env sh
# aur-batch: how many of the AUR's most used packages nami builds. Takes the top N by
# popularity (then votes) from the AUR's metadata dump, builds each in a container with
# `nami install --yes aur:<name>#approved=...` under a time limit, and writes a row per package:
# ok, or failed with a class and the one-line reason (tests/lib/aur-classify.py).
#
# usage: tests/aur-batch.sh <index.json[.xz] | live> <out dir> [N | --names <file>]
#   live: the catalog nami updates to, from namios.dev
#   JOBS=4       containers at once (each builds one package at a time)
#   LIMIT=1800   seconds per package
#   STORE_MB=2500  a container frees its store (nami gc) once it's bigger than this
#   MEM=8g       memory per container
#   META=<file>  the AUR's packages-meta-v1.json.gz, instead of fetching it
#   NO_ARCH=1    nixpkgs' builds alone, no makepkg on Arch Linux after one fails (quicker,
#                for trying a change to them)
# Out: <out>/report.json, report.csv, summary.md; logs/<name>.log, rows/<name>.json.
# A package with a row already is skipped: run it again to finish a run that stopped.
# `touch <out>/stop` ends the run after the packages being built. Past DISK_MAX% (93) of the
# disk, the containers are stopped at once.
set -eu
cd "$(dirname "$0")/.."
PATH="$PWD/tests/lib:$PATH"   # docker, or rootless podman where there is none
out=$(mkdir -p "${2:?out dir}" && realpath "$2")
if [ "${1:?index}" = live ]; then
  catalog=""
else
  index=$(realpath "$1")
  case $index in *.xz) at=/i.xz ;; *) at=/i.json ;; esac
  catalog="-v $index:$at:ro -e NAMI_TEST_INDEX=$at"
fi
jobs=${JOBS:-4} limit=${LIMIT:-1800} store_mb=${STORE_MB:-2500}
bin=${NAMI_BIN:-$PWD/target/release/nami}
[ -x "$bin" ] || { echo "no nami at $bin (cargo build --release)"; exit 1; }

# The list: the names given, or the top N of the AUR's dump.
if [ "${3:-}" = --names ]; then
  grep -v '^#' "${4:?names file}" | sed '/^$/d' > "$out/list.all"
else
  meta=${META:-$out/packages-meta-v1.json.gz}
  [ -s "$meta" ] || curl -sSfL -o "$meta" https://aur.archlinux.org/packages-meta-v1.json.gz
  python3 -I -c '
import gzip, json, sys
d = json.load(gzip.open(sys.argv[1]))
d.sort(key=lambda p: (-p["Popularity"], -p["NumVotes"], p["Name"]))
for p in d[: int(sys.argv[2])]:
    print(p["Name"])
' "$meta" "${3:-100}" > "$out/list.all"
fi
mkdir -p "$out/rows" "$out/logs"
rm -rf "$out/claim" "$out/stop" "$out/pause"
# Those not done yet.
: > "$out/list"
while read -r p; do [ -e "$out/rows/$p.json" ] || echo "$p" >> "$out/list"; done < "$out/list.all"
echo "aur-batch: $(wc -l < "$out/list") of $(wc -l < "$out/list.all") packages to build, $jobs at once, ${limit}s each"

ids=""
cleanup() {
  for id in $ids; do docker rm -f "$id" >/dev/null 2>&1 || true; done
}
trap cleanup EXIT INT TERM
i=0
while [ $i -lt "$jobs" ]; do
  i=$((i + 1))
  id=$(docker run -d --rm --privileged --memory "${MEM:-8g}" --name "aurbatch-$$-$i" -e NO_ARCH="${NO_ARCH:-}" \
    -v "$bin":/new/nami:ro -v "$PWD":/src:ro $catalog \
    -v "$out":/out -v "$PWD/tests/aur-batch-inner.sh":/run.sh:ro -v "$PWD/tests/lib/aur-classify.py":/classify.py:ro \
    ubuntu:24.04 bash -c "apt-get -qq update >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get -qq install -y python3 >/dev/null && bash /run.sh $limit $store_mb")
  ids="$ids $id"
done
# Wait for them, saying how far it's got; stop them all if the disk fills up.
while :; do
  running=0
  for id in $ids; do docker inspect -f '{{.State.Running}}' "$id" 2>/dev/null | grep -q true && running=$((running + 1)); done
  [ $running -eq 0 ] && break
  use=$(df --output=pcent "$out" | tail -1 | tr -dc 0-9)
  # One below DISK_MAX: no new package until it's two below.
  if [ "$use" -ge $((${DISK_MAX:-93} - 1)) ]; then
    [ -e "$out/pause" ] || echo "aur-batch: the disk is ${use}% full: waiting"
    touch "$out/pause"
  elif [ "$use" -lt $((${DISK_MAX:-93} - 2)) ] && [ -e "$out/pause" ]; then
    echo "aur-batch: the disk is ${use}% full: going on"
    rm -f "$out/pause"
  fi
  if [ "$use" -ge "${DISK_MAX:-93}" ]; then
    echo "aur-batch: the disk is ${use}% full: stopping"
    touch "$out/stop"
    cleanup
    break
  fi
  sleep 30
done
python3 -I "$PWD/tests/lib/aur-report.py" "$out"
