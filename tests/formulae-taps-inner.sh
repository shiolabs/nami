#!/bin/bash
# Runs inside a privileged Ubuntu container; see tests/formulae-taps.sh.
set -u
fails=0
ok() { echo "  ok   $1"; }
bad() { echo "  FAIL $1"; fails=$((fails + 1)); }
check() { if eval "$2" >/tmp/out 2>&1; then ok "$1"; else bad "$1"; sed 's/^/       /' /tmp/out | tail -${LINES_SHOWN:-40}; fi; }

/src/install.sh /new/nami >/dev/null
nami update --from "$NAMI_TEST_INDEX" --unsigned >/dev/null || { echo "FAIL the catalog didn't load"; exit 1; }
nami daemon 2>/tmp/daemon.log &
sleep 1
useradd -m -s /bin/bash alice
echo 'alice ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/alice
as() { su - alice -c "$1"; }
FILE=/home/alice/.config/nami/user.nami.yaml
LOCK=/home/alice/.config/nami/nami.lock
P=/home/linuxbrew/.linuxbrew
as "sudo mkdir -p $P && sudo chown alice: $P"
# The command it says yes with, from the last refusal.
yes() { grep -o 'nami install --yes [^ ]*' /tmp/i | tail -1; }

echo "== a bottle"
check "asked about first, and nothing changes" "! as 'nami install formula:brewsci/bio/psmc' > /tmp/i 2>&1; cat /tmp/i; grep -q 'pours its bottle from ghcr.io' /tmp/i && grep -q 'not reviewed by nami or Homebrew' /tmp/i && ! grep -q psmc $FILE"
check "with a yes, poured and run" "as \"$(yes)\" && as 'psmc 2>&1 | grep -i usage'"

echo "== files put in place"
check "asked about, with where they go" "! as 'nami install formula:charmbracelet/tap/gum' > /tmp/i 2>&1; cat /tmp/i; grep -q 'puts its download from github.com in' /tmp/i"
check "with a yes, installed and run" "as \"$(yes)\" && as 'gum --version' | grep -q gum"

echo "== built from source"
check "its file is shown, and nothing runs without a yes" "! as 'nami install formula:mhzawadi/cbonsai/cbonsai' > /tmp/i 2>&1; cat /tmp/i; grep -q 'nami builds it from source' /tmp/i && grep -q 'bin.install \"cbonsai\"' /tmp/i && grep -qE 'approved=[0-9a-f]{40}-[0-9a-f]{16}' /tmp/i && ! ls -d $P/Cellar/cbonsai"
check "a yes to another file isn't one to this" "! as \"$(yes | sed 's/.$/0/;s/00$/01/')\" > /tmp/i2 2>&1; cat /tmp/i2; grep -q 'nobody said yes to this one' /tmp/i2"
check "with a yes, make builds it with ncurses" "as \"$(yes)\" && as 'TERM=xterm cbonsai -p' | grep -q '&'"
check "it runs with the bottles' loader" "grep -qa $P/lib/ld.so $P/Cellar/cbonsai/1.3.1_1/bin/cbonsai"
check "nami.lock has its download, its commit and the file said yes to" "grep -q 'cbonsai-v1.3.1.tar.gz' $LOCK && grep -qE 'formula-file:[0-9a-f]{64}' $LOCK"
! as 'nami install formula:PX4/px4/fastcdr' > /tmp/i 2>&1
check "CMake builds a library" "as \"$(yes)\" && ls $P/opt/fastcdr/lib/libfastcdr.so"
! as 'nami install formula:PX4/px4/genromfs' > /tmp/i 2>&1
check "one with a patch, which nami fetches first" "as \"$(yes)\" && as 'genromfs -h 2>&1' | grep -qi genromfs"
check "a keg that went is built again, from the same store path" "rm -rf $P/Cellar/cbonsai && as 'nami apply --locked' && as 'TERM=xterm cbonsai -p' | grep -q '&'"
check "nami upgrade with nothing newer changes nothing" "cp $LOCK /tmp/lock && as 'nami upgrade' && cmp $LOCK /tmp/lock"
check "remove, and undo brings it back" "as 'nami remove formula:mhzawadi/cbonsai/cbonsai' && ! as 'command -v cbonsai' && as 'nami undo' && as 'TERM=xterm cbonsai -p' | grep -q '&'"
check "one for Macs says so" "! as 'nami install formula:Aayush9029/tap/imsg' > /tmp/i 2>&1; cat /tmp/i; grep -q 'for Macs' /tmp/i"
check "one fetched with git says so" "! as 'nami install formula:Macaulay2/tap/macaulay2-common' > /tmp/i 2>&1; y=\$(yes); ! as \"\$y\" > /tmp/i 2>&1; cat /tmp/i; grep -qE 'git|post-install' /tmp/i"

[ $fails = 0 ] && echo "formulae-taps: PASS" || { echo "formulae-taps: $fails FAILED"; exit 1; }
