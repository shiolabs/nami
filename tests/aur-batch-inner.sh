#!/bin/bash
# One worker of tests/aur-batch.sh, in a privileged Ubuntu container. It takes packages off the
# shared list (/out/list) one at a time, claiming each with mkdir, builds it as a person would
# (`nami install --yes aur:<name>#approved=...`, as its question says) within a time limit, writes /out/rows/<name>.json and
# /out/logs/<name>.log, then puts the person's setup back and frees the store when it's grown.
# $1: the per-package time limit in seconds; $2: free the store past this many MB.
set -u
limit=${1:-1800}
store_mb=${2:-6000}
/src/install.sh /new/nami >/dev/null
if [ -n "${NAMI_TEST_INDEX:-}" ]; then
  nami update --from "$NAMI_TEST_INDEX" --unsigned >/dev/null || { echo "the catalog didn't load"; exit 1; }
else
  # The catalog every computer updates to (`nami update` asks where from).
  nami update --from https://namios.dev/menu/nixos-unstable >/dev/null || { echo "the catalog didn't load"; exit 1; }
fi
nami daemon 2>/tmp/daemon.log &
sleep 1
useradd -m -s /bin/bash alice
as() { su - alice -c "$1"; }
as "mkdir -p ~/.config/nami && : > ~/.config/nami/user.nami.yaml"
version=$(nami --version | awk '{print $2}')
mkdir -p /out/claim /out/rows /out/logs

while read -r pkg; do
  [ -n "$pkg" ] || continue
  # The disk's getting full (tests/aur-batch.sh says so): the store emptied, then a wait.
  if [ -e /out/pause ]; then
    nami gc >/dev/null 2>&1 || true
    while [ -e /out/pause ] && [ ! -e /out/stop ]; do sleep 20; done
  fi
  mkdir /out/claim/"$pkg" 2>/dev/null || continue
  [ -e /out/stop ] && break
  log=/out/logs/$pkg.log
  start=$(date +%s)
  # (Its yes is to the commit the question shows: read from it first.)
  timeout -k 30 "$limit" su - alice -c "${NO_ARCH:+export NAMI_AUR_NO_ARCH=1; }t=\$(nami install aur:$pkg </dev/null 2>&1 | grep -o 'aur:$pkg#approved=[0-9a-f-]*' | head -1); nami install --yes \"\${t:-aur:$pkg}\" </dev/null" >"$log" 2>&1
  code=$?
  secs=$(($(date +%s) - start))
  # The failing build's own log, for what it ran into (network, a compiler error...).
  full=$(grep -o 'full log: [^ ]*' "$log" | tail -1 | cut -d' ' -f3)
  if [ -n "$full" ] && [ -f "$full" ]; then
    { echo "----- $full (last 200 lines)"; tail -200 "$full"; } >>"$log"
  fi
  python3 /classify.py "$pkg" "$code" "$secs" "$version" "$log" >/out/rows/"$pkg".json
  # The person's setup as before; what it built goes when the store's grown.
  as ": > ~/.config/nami/user.nami.yaml; rm -f ~/.config/nami/nami.lock; nami apply >/dev/null 2>&1"
  rm -rf /nami/cache/logs/* /nami/cache/builds/* /tmp/nami-* 2>/dev/null
  used=$(du -sm /nix/store 2>/dev/null | cut -f1)
  if [ "${used:-0}" -gt "$store_mb" ]; then
    nami gc --old >/dev/null 2>&1 || true
    as "nami gc --user --old >/dev/null 2>&1" || true
    nami gc >/dev/null 2>&1 || true
  fi
  echo "$pkg $(python3 -c 'import json,sys; r=json.load(open(sys.argv[1])); print(r["result"], r["class"])' /out/rows/"$pkg".json) ${secs}s"
done < /out/list
echo "worker done"
