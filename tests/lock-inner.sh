#!/bin/bash
# Runs inside a privileged Ubuntu container; see tests/lock.sh.
set -u
fails=0
ok() { echo "  ok   $1"; }
bad() { echo "  FAIL $1"; fails=$((fails + 1)); }
check() { if eval "$2" >/tmp/out 2>&1; then ok "$1"; else bad "$1"; sed 's/^/       /' /tmp/out | tail -8; fi; }

/src/install.sh /new/nami >/dev/null
nami update --from /i.xz --unsigned >/dev/null
nami daemon 2>/tmp/daemon.log &
sleep 1
useradd -m -s /bin/bash alice
useradd -m -s /bin/bash carol
as() { su - "$1" -c "$2"; }
paths() { as "$1" 'nami list --json' | jq -cS '[.[] | {attr, name}] | sort_by(.attr)'; }
profile_paths() { jq -cS '[.packages[] | .paths] | sort' "$(ls -d /nix/var/nami/profiles/per-user/$1/default-*.json | sort -V | tail -1)"; }

echo "== first apply writes nami.lock"
as alice 'mkdir -p ~/dots/recipes && cp -r /src/examples/packages/zcat-lite ~/dots/recipes/ && printf "from nixpkgs import hello\nfrom nixpkgs import jq\nfrom ./recipes import zcat-lite\n\nuser alice {\n\tpackages {\n\t\thello\n\t\tjq\n\t\tzcat-lite\n\t}\n}\n" > ~/dots/user.nami'
check "apply" "as alice 'cd ~/dots && nami apply ./user.nami'"
check "nami.lock written next to the nami file" "jq -e '.packages.hello.paths[0] | startswith(\"/nix/store/\")' /home/alice/dots/nami.lock"
check "locks the recipe too" "jq -e '.packages[\"./recipes/zcat-lite\"].name == \"zcat-lite-0.1.0\"' /home/alice/dots/nami.lock"
check "records which catalog" "jq -e '.catalog.sha256 | length == 64' /home/alice/dots/nami.lock"
HELLO=$(jq -r '.packages.hello.paths[0]' /home/alice/dots/nami.lock)
NAME=$(jq -r '.packages.hello.name' /home/alice/dots/nami.lock)
cp /home/alice/dots/nami.lock /tmp/original.lock
profile_paths alice > /tmp/alice-paths

echo "== the catalog moves on"
# Make the catalog say hello is something else (cowsay's build stands in for a newer hello).
xz -dc /i.xz | jq -c '.hello.outputs.out = .cowsay.outputs.out | .hello.name = "hello-9.9"' > /tmp/newer.json
nami update --from /tmp/newer.json --unsigned >/dev/null
check "plain apply keeps the locked hello" "as alice 'cd ~/dots && nami apply ./user.nami' && [ \"\$(jq -r '.packages.hello.paths[0]' /home/alice/dots/nami.lock)\" = $HELLO ] && as alice 'nami list --json' | grep -q $NAME"
check "a new package is resolved and added to the lock" "as alice \"cd ~/dots && nami config add packages ripgrep --file user.nami && nami apply ./user.nami\" && jq -e '.packages.ripgrep' /home/alice/dots/nami.lock"
check "--upgrade moves to the new catalog" "as alice 'cd ~/dots && nami apply ./user.nami --upgrade' && jq -e '.packages.hello.name == \"hello-9.9\"' /home/alice/dots/nami.lock"

echo "== an upgrade where one new version can't be had"
# Two packages of alice's: one's 2.0 can't be built, the other's can't be downloaded.
U=/home/alice/up
for p in unbuilt undownloaded; do
  mkdir -p $U/recipes/$p
  printf 'package %s {\n\tversion 1.0\n\tinstall "mkdir -p $out/bin; printf \x27#!/bin/sh\\necho %s 1.0\\n\x27 > $out/bin/%s; chmod +x $out/bin/%s"\n}\n' $p $p $p $p > $U/recipes/$p/package.nami
done
printf 'from nixpkgs import hello\nfrom ./recipes import {\n\tunbuilt\n\tundownloaded\n}\n\nuser alice {\n\tpackages {\n\t\thello\n\t\tunbuilt\n\t\tundownloaded\n\t}\n}\n' > $U/user.nami
chown -R alice: $U
nami update --from /i.xz --unsigned >/dev/null
check "both at 1.0" "as alice 'cd ~/up && nami apply ./user.nami && unbuilt && undownloaded' && jq -e '.packages[\"./recipes/unbuilt\"].name == \"unbuilt-1.0\"' /home/alice/up/nami.lock"
jq -S '.packages | del(.hello)' /home/alice/up/nami.lock > /tmp/kept-before
nami update --from /tmp/newer.json --unsigned >/dev/null
printf 'package unbuilt {\n\tversion 2.0\n\tinstall "echo no; exit 1"\n}\n' > $U/recipes/unbuilt/package.nami
printf 'package undownloaded {\n\tversion 2.0\n\tsource {\n\t\turl "http://127.0.0.1:9/x.tar.gz"\n\t\tsha256 "%064d"\n\t}\n}\n' 1 > $U/recipes/undownloaded/package.nami
check "without --upgrade it fails, and says why" "! as alice 'cd ~/up && nami apply ./user.nami'"
check "the upgrade goes on, and says what stays" "as alice 'cd ~/up && nami apply ./user.nami --upgrade' && grep -q 'unbuilt stays at 1.0' /tmp/out && grep -q 'undownloaded stays at 1.0' /tmp/out"
check "the rest is upgraded" "jq -e '.packages.hello.name == \"hello-9.9\"' /home/alice/up/nami.lock"
check "both still run, and nami.lock has them as they were" "as alice 'unbuilt && undownloaded' | grep -c 'loaded 1.0\|built 1.0' | grep -qx 2 && jq -S '.packages | del(.hello)' /home/alice/up/nami.lock | cmp - /tmp/kept-before"

echo "== reproduce exactly elsewhere"
as alice "cd ~/dots && nami config remove packages ripgrep --file user.nami"
cp /tmp/original.lock /home/alice/dots/nami.lock
cp -r /home/alice/dots /home/carol/dots && chown -R carol: /home/carol/dots
check "--locked on another account installs exactly the locked set" "as carol 'cd ~/dots && nami apply ./user.nami --locked'"
check "same store paths as alice's first apply" "[ \"\$(profile_paths carol)\" = \"\$(cat /tmp/alice-paths)\" ]"
check "even though the catalog says otherwise now" "as carol 'nami list --json' | grep -q $NAME"
check "--locked refuses packages missing from the lock" "as carol \"cd ~/dots && nami config add packages tree --file user.nami\" && ! as carol 'cd ~/dots && nami apply ./user.nami --locked' && grep -q \"tree isn't in nami.lock\" /tmp/out"

echo "== nami's own packages, and files in YAML"
# nami's own hello is built from a copy in each person's cache folder: the lock has its name.
useradd -m -s /bin/bash dave
nami update --from /i.xz --unsigned >/dev/null
as alice 'mkdir -p ~/own && printf "from nami import hello\n\nuser alice {\n\tpackages {\n\t\thello\n\t}\n}\n" > ~/own/user.nami'
check "nami's own package is locked by its name" "as alice 'cd ~/own && nami apply ./user.nami' && jq -e '.packages[\"nami:hello\"].name == \"hello-2.12.1\"' /home/alice/own/nami.lock && ! grep -q /home/alice /home/alice/own/nami.lock"
cp -r /home/alice/own /home/dave/own && chown -R dave: /home/dave/own
check "--locked takes it on another account" "as dave 'cd ~/own && nami apply ./user.nami --locked' && as dave hello && cmp /home/alice/own/nami.lock /home/dave/own/nami.lock"
sed 's#"nami:hello"#"/home/alice/.cache/nami/packages/hello"#' /home/alice/own/nami.lock > /home/dave/own/nami.lock
check "and from a lock an older nami wrote, with alice's path" "as dave 'cd ~/own && nami apply ./user.nami --locked'"
as alice 'mkdir -p ~/yaml && printf "packages:\n  - hello\n  - jq\n" > ~/yaml/user.nami.yaml && cd ~/yaml && nami apply ./user.nami.yaml' >/dev/null 2>&1
cp -r /home/alice/yaml /home/dave/yaml && chown -R dave: /home/dave/yaml
check "a file in YAML: locked, and --locked on another account" "jq -e '.packages.hello | .name != \"hello-2.12.1\" and (.paths | length) == 1' /home/alice/yaml/nami.lock && as dave 'cd ~/yaml && nami apply ./user.nami.yaml --locked' && cmp /home/alice/yaml/nami.lock /home/dave/yaml/nami.lock"

echo
[ "$fails" -eq 0 ] && echo PASS || { echo "$fails FAILED"; exit 1; }
