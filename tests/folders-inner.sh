#!/bin/bash
# Runs inside a privileged Ubuntu container; see tests/folders.sh.
set -u
fails=0
ok() { echo "  ok   $1"; }
bad() { echo "  FAIL $1"; fails=$((fails + 1)); }
check() { if eval "$2" >/tmp/out 2>&1; then ok "$1"; else bad "$1"; sed 's/^/       /' /tmp/out | tail -30; fi; }

/src/install.sh /new/nami >/dev/null
nami update --from "$NAMI_TEST_INDEX" --unsigned >/dev/null || { echo "FAIL the catalog didn't load"; exit 1; }
nami daemon 2>/tmp/daemon.log &
sleep 1
useradd -m -s /bin/bash alice
as() { su - alice -c "$1"; }
D=/home/alice/.config/nami
LOCK=$D/nami.lock
mkdir -p $D/dev/db $D/dev/go $D/shell $D/bat
printf 'packages:\n  - ./dev\n  - ./shell\n  - ./bat\n' > $D/user.nami.yaml
printf 'packages:\n  - ./db\n  - ./go\n' > $D/dev/package.nami.yaml
# db is a package of the catalog too (Berkeley DB), and go is one it lists itself.
printf 'packages:\n  - nixpkgs:\n      - sqlite\nfiles:\n  ~/.agents/db.md: hello\n' > $D/dev/db/package.nami.yaml
printf 'packages:\n  - hello\nenv:\n  GOBIN: $HOME/go/bin\n' > $D/dev/go/package.nami.yaml
# No package of that name, and none listed: a setup alone.
printf 'aliases:\n  hi: echo hi\n' > $D/shell/package.nami.yaml
# None listed: the catalog's bat, set up.
printf 'files:\n  ~/.config/bat/config: --theme=ansi\n' > $D/bat/package.nami.yaml
chown -R alice: /home/alice/.config

check "it applies" "as 'nami apply' > /tmp/a 2>&1"
check "nothing is said to be left out, or namiOS's" "! grep -E 'left out|leaving out|only namiOS|program alone' /tmp/a"
check "what the folders list is installed, and bat by its folder's name" "as 'sqlite3 --version && hello && bat --version'"
check "db and go of the catalog aren't" "jq -e '.packages | keys == [\"bat\", \"hello\", \"sqlite\"]' $LOCK"
check "their files, env and aliases apply" "grep -q hello /home/alice/.agents/db.md && grep -q theme /home/alice/.config/bat/config && grep -q GOBIN $D/env.sh && grep -q hi= $D/env.sh"
check "again, and locked: nothing more" "as 'nami apply' > /tmp/b 2>&1 && as 'nami apply --locked' > /tmp/c 2>&1 && ! grep -E 'left out|leaving out' /tmp/b /tmp/c"
# As an earlier nami left it: db in the lock.
sed -i 's|  - ./bat|  - ./bat\n  - db|' $D/user.nami.yaml && as 'nami apply' >/dev/null 2>&1
sed -i '/^  - db$/d' $D/user.nami.yaml
check "one that came by a folder's name before is said as it goes" "as 'nami apply' > /tmp/d 2>&1 && grep -q './dev/db is the packages it lists, so db from the catalog goes' /tmp/d"
check "and only then" "as 'nami apply' > /tmp/e 2>&1 && ! grep -q 'from the catalog goes' /tmp/e"

[ $fails = 0 ] && echo "folders: PASS" || { echo "folders: $fails FAILED"; exit 1; }
