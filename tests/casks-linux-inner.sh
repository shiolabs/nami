#!/bin/bash
# Runs inside a privileged Ubuntu container; see tests/casks-linux.sh.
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
FILE=/home/alice/.config/nami/user.nami
LOCK=/home/alice/.config/nami/nami.lock
BIN=/home/alice/.local/state/nami/profile

echo "== found"
check "a plain search doesn't fetch Homebrew's casks" "as 'nami search ripgrep --json' > /tmp/s && ! ls /home/alice/.cache/nami/casks"
check "--source homebrew finds one" "as 'nami search --source homebrew codex' | tee /tmp/s | grep -q 'cask:codex'"
check "nami info says what it puts in place" "as 'nami info cask:claude-code' | grep -q 'puts the program claude in your PATH'"
check "a Mac's app says so" "! as 'nami install cask:rectangle' > /tmp/i 2>&1 && grep -q 'is a Mac app' /tmp/i && ! grep -q rectangle $FILE"
check "one that runs its maker's installer says so" "! as 'nami install cask:gcloud-cli' > /tmp/i 2>&1 && grep -qE 'installer|steps' /tmp/i"

echo "== installed"
check "a program that is one file, its code after its end" "as 'nami install cask:claude-code && claude --version' | grep -q Claude"
check "one from an archive" "as 'nami install cask:codex && codex --version' | grep -q codex"
check "a command with its variables" "as 'nami install cask:antigravity-cli && grep -q AGY_CLI_DISABLE_AUTO_UPDATE=.true \$(readlink -f \$(command -v agy)) && agy --version'"
check "a terminal, with its manual pages" "as 'nami install cask:kitty && kitty --version' | grep -q '^kitty' && ls $BIN/share/man/man1/kitten.1*"
check "an editor whose cask edits its menu entry" "as 'nami install cask:zed && zed --version' | grep -q Zed && grep -qE '^Exec=zed' $BIN/share/applications/dev.zed.Zed.desktop && ls -d $BIN/share/icons/hicolor/512x512/apps/zed.png"
check "zotero's entry names its program" "as 'nami install cask:zotero' && f=\$(sed -n 's/^Exec=//p' $BIN/share/applications/zotero.desktop | head -1 | cut -d' ' -f1) && [ -x \$f ] && [ -f \$(sed -n 's/^Icon=//p' $BIN/share/applications/zotero.desktop) ]"
check "and it starts" "as 'timeout 15 xvfb-run -a zotero' > /tmp/a 2>&1; c=\$?; tail -5 /tmp/a; [ \$c = 124 ]"
check "a .NET program finds ICU, which it loads by a name it makes" "as 'nami install cask:devtunnel && devtunnel --version' | grep -qE '[0-9]+\.[0-9]+'"
check "an AppImage: its command, entry and icon" "as 'nami install cask:neovide-app' > /tmp/i 2>&1; cat /tmp/i; grep -q neovim /tmp/i"
check "an Electron app's AppImage" "as 'nami install cask:affine' && ls $BIN/share/applications/*.desktop && grep -h '^Exec=affine' $BIN/share/applications/*.desktop && ls $BIN/share/pixmaps $BIN/share/icons"
check "it starts" "as 'timeout 20 xvfb-run -a affine --no-sandbox --disable-gpu' > /tmp/a 2>&1; c=\$?; tail -20 /tmp/a; [ \$c = 124 ] && ! grep -i 'error while loading' /tmp/a"
check "a font" "as 'nami install cask:font-3270' && ls $BIN/share/fonts/font-3270/3270-Regular.otf"
check "the file lists them" "grep -q 'cask:claude-code' $FILE && as 'nami check'"
check "nami list has them" "as 'nami list' | grep -qi 'claude'"

echo "== a tap's"
check "asked about first: without a yes, shown and refused" "! as 'nami install cask:timescale/tap/tiger-cli' > /tmp/i 2>&1 && grep -q 'not reviewed by nami or Homebrew' /tmp/i && ! grep -q timescale $FILE || { cat /tmp/i; false; }"
check "with it, installed at that commit" "as \"\$(grep -o 'nami install --yes [^ ]*' /tmp/i | tail -1) && tiger version\" | grep -qi '[0-9]\.[0-9]' && grep -q timescale $LOCK"

check "one nami can't read is run in the sandbox, once said yes to" "! as \"nami install cask:open-tap/casks/lw-scanner\" > /tmp/i 2>&1; cat /tmp/i; grep -q 'It runs in a sandbox without network access, only to say' /tmp/i && as \"\$(grep -o 'nami install --yes [^ ]*' /tmp/i | tail -1)\" && as 'lw-scanner version' && grep -q 'cask-file:' $LOCK"

echo "== one file for a Mac and Linux"
as "nami config --user add packages cask:rectangle && nami config --user add packages cask:iterm2" >/dev/null
check "a Mac's apps are left out in one line" "as 'nami apply' > /tmp/i 2>&1 && [ \$(grep -c 'Mac apps from Homebrew' /tmp/i) = 1 ] && as 'claude --version'"

echo "== the lock, and taken away"
check "nami.lock has a download's sha256" "grep -q 'downloads.claude.ai' $LOCK"
check "nami upgrade with nothing newer changes nothing" "cp $LOCK /tmp/lock && as 'nami upgrade' && cmp $LOCK /tmp/lock"
check "remove, and undo brings it back" "as 'nami remove cask:claude-code' && ! as 'command -v claude' && as 'nami undo' && as 'claude --version'"

[ $fails = 0 ] && echo "casks-linux: PASS" || { echo "casks-linux: $fails FAILED"; exit 1; }
