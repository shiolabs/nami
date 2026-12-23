#!/bin/bash
# Runs inside a privileged Ubuntu container; see tests/formulae.sh.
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
echo 'alice ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/alice
as() { su - alice -c "$1"; }
FILE=/home/alice/.config/nami/user.nami.yaml
LOCK=/home/alice/.config/nami/nami.lock
P=/home/linuxbrew/.linuxbrew
echo "glibc here: $(ldd --version | head -1)"

echo "== found"
check "a plain search doesn't fetch Homebrew's list" "as 'nami search ripgrep --json' > /tmp/s && ! grep -q 'formula:' /tmp/s && ! ls /home/alice/.cache/nami/formulae"
check "--source homebrew finds one nixpkgs has too" "as 'nami search --source homebrew ripgrep' | tee /tmp/s | grep -q 'formula:ripgrep'"
check "nami info says what it is" "as 'nami info formula:ripgrep' | grep -qi ripgrep"
check "a Mac's alone says so" "as 'nami info formula:blueutil' 2>&1 | grep -q 'for Macs'"
check "one Homebrew hasn't got says so" "as 'nami info formula:notthere-x' 2>&1 | grep -q \"isn't one of Homebrew\""

echo "== the folder"
check "without a terminal, the command that makes it is said, and nothing changes" "! as 'nami install formula:jq' > /tmp/i 2>&1 && grep -q 'sudo mkdir -p $P && sudo chown alice: $P' /tmp/i && ! grep -q formula $FILE"
as "sudo mkdir -p $P && sudo chown alice: $P"

echo "== installed"
check "jq installs" "as 'nami install formula:jq'"
check "and runs, with its library" "[ \"\$(as 'echo {\\\"a\\\":7} | jq .a')\" = 7 ] && as 'readlink -f \$(command -v jq)' | grep -q $P/Cellar/jq"
check "bat (GCC's library) installs and runs" "as 'nami install formula:bat && bat --version' | grep -q '^bat '"
check "openssl@3, built for this folder, finds its certificates" "as 'nami install formula:openssl@3 && openssl s_client -connect ghcr.io:443 -verify_return_error </dev/null' | grep -q 'Verify return code: 0'"
check "node and its npm" "as 'nami install formula:node && node -e \"console.log(6*7)\" && npm --version' | grep -qx 42"
check "yt-dlp, on Homebrew's Python" "as 'nami install formula:yt-dlp && yt-dlp --version' | grep -q '^20'"
check "curl, on what a Mac has itself (OpenLDAP, Kerberos)" "as 'nami install formula:curl && \$(readlink -f ~/.local/state/nami/profile/bin/curl) -fsS https://example.com' | grep -qi example"
check "neovim, which finds a library where brew links it" "as 'nami install formula:neovim' > /tmp/i 2>&1 && as 'nvim --version' | grep -q NVIM && ! grep -i 'provided twice' /tmp/i"
check "git, which needs gettext (it carries a compiled Java class)" "as 'nami install formula:git && \$(readlink -f ~/.local/state/nami/profile/bin/git) --version' | grep -q 'git version'"
check "glib, whose programs find zlib through its libraries" "as 'nami install formula:glib && gio version' | grep -q '^2'"
check "nothing names a placeholder still" "! grep -rlI '@@HOMEBREW_' $P/Cellar | grep -v '/share/doc/' | head -3 | grep ."
check "the file lists them" "grep -q 'formula:jq' $FILE && as 'nami check'"
check "nami list has them" "as 'nami list' | grep -q jq"
check "gcc for itself is refused, with nixpkgs' named" "! as 'nami install formula:gcc' > /tmp/i 2>&1 && grep -q 'nami install gcc' /tmp/i"
check "one for Macs is refused, and left out of the file" "! as 'nami install formula:blueutil' > /tmp/i 2>&1 && grep -q 'for Macs' /tmp/i && ! grep -q blueutil $FILE"
check "for everyone, not into a person's folder" "! nami install --system formula:jq > /tmp/i 2>&1 && grep -q \"is alice's\" /tmp/i"

echo "== the lock"
check "nami.lock has jq's bottle and its dependency's" "python3 - <<'PY'
import json,re
t=open('$LOCK').read()
assert 'homebrew/core/jq/blobs/sha256:' in t and 'homebrew/core/oniguruma/blobs/sha256:' in t
PY"
check "a keg that went comes back, the same, with --locked" "rm -rf $P/Cellar/jq && as 'nami apply --locked' && as 'jq --version'"
check "nami upgrade with nothing newer changes nothing" "cp $LOCK /tmp/lock && as 'nami upgrade' && cmp $LOCK /tmp/lock"
check "a loader that went is back with the next apply" "rm $P/lib/ld.so && as 'nami apply' && as 'jq --version'"

echo "== taken away"
check "remove, and undo brings it back" "as 'nami remove formula:jq' && ! as 'command -v jq' && as 'nami undo' && as 'jq --version'"
as 'nami remove formula:jq formula:node' >/dev/null 2>&1
# As a day later: history's changes gone, the kegs no longer new.
find $P/Cellar -name .nami-bottle -exec touch -d '3 days ago' {} +
as 'nami gc --old' >/tmp/gc 2>&1; nami gc --old >>/tmp/gc 2>&1
check "cleaning up takes the kegs nothing needs, and their links" "! ls -d $P/Cellar/jq $P/Cellar/node $P/opt/jq 2>/dev/null | grep . && ! find $P/lib -maxdepth 1 -xtype l | grep ."
check "what's still installed runs" "as 'bat --version && yt-dlp --version && nvim --version && curl --version'"
as 'nami remove formula:bat formula:openssl@3 formula:yt-dlp formula:neovim formula:curl formula:glib formula:git' >/dev/null 2>&1
find $P/Cellar -name .nami-bottle -exec touch -d '3 days ago' {} +
as 'nami gc --old' >>/tmp/gc 2>&1; nami gc --old >>/tmp/gc 2>&1
check "with none left, no kegs and no loader" "[ -z \"\$(find $P/Cellar $P/opt $P/lib -mindepth 1 ! -path '*/lib/gio*' ! -path '*/lib/node_modules*')\" ]"

[ $fails = 0 ] && echo "formulae: PASS" || { echo "formulae: $fails FAILED"; exit 1; }
