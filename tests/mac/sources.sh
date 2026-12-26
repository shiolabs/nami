#!/bin/sh
# Homebrew's formulae and the Mac App Store, for real (src/formulae/, src/appstore.rs): e2e.sh
# runs it with nami installed, as the person. Never on a Mac someone uses: it changes their
# user.nami and pours formulae.
#   formula:blueutil          a Mac-only tool: found by search and info, its bottle from ghcr.io
#                             checked by its sha256, poured into Homebrew's prefix (a keg with
#                             nami's .nami-bottle, its opt link), its program in PATH and running,
#                             nami.lock pinning the bottle; removed, undone
#   formula:jq                into a prefix of its own (NAMI_HOMEBREW_PREFIX: GitHub's Macs have
#                             Homebrew's own jq), with oniguruma: both :any bottles, relocated
#                             (no @@HOMEBREW_ left in their load commands), signed again, running
#   appstore:                 found by name and by id in search and info (Apple's lookup); an
#                             install by name with the App Store not signed in (GitHub's Macs aren't) says what to do and
#                             changes nothing; one in system.nami is refused by nami check
#   cask:antigravity-cli      Homebrew's cask is a command_wrapper alone: its script in PATH sets
#                             the cask's variable and runs agy from the download; removed
#   cask:goreleaser/tap/goreleaser  a real tap's cask (on_macos, on_arm/on_intel): without a
#                             terminal, shown and nothing changed, with the command for its commit;
#                             in a terminal (script(1)), the question, and No changes nothing; then
#                             installed with --yes at the commit shown, its program running; removed
# usage: tests/mac/sources.sh
set -eu
[ "$(uname -s)" = Darwin ] || { echo "this is for a Mac"; exit 1; }
work=$(mktemp -d /tmp/nami-sources.XXXXXX)
step() { printf '\n=== %s\n' "$*"; }
fail() { printf '\nFAIL: %s\n' "$*"; exit 1; }
uf=$HOME/.config/nami/user.nami
case $(uname -m) in arm64) prefix=/opt/homebrew ;; *) prefix=/usr/local ;; esac
mkdir -p "$(dirname "$uf")"
touch "$uf"
nami apply >/dev/null 2>&1 || nami apply
cp "$uf" "$work/user.was"
lock=$(dirname "$uf")/nami.lock

# Homebrew builds blueutil for Apple silicon only.
if [ "$(uname -m)" = arm64 ]; then
step "formula:blueutil: search, info"
nami search blueutil | tee "$work/f.log"
# (Where nixpkgs has blueutil ready-built for this Mac, search shows nixpkgs' instead.)
grep -qE '^ *(formula:)?blueutil ' "$work/f.log" || fail "nami search doesn't find blueutil"
nami info formula:blueutil --json > "$work/f.json"
grep -q '"source":"formula"' "$work/f.json" || fail "nami info formula:blueutil isn't Homebrew's formula: $(cat "$work/f.json")"

step "formula:blueutil: installed, poured, pinned"
nami install formula:blueutil 2>&1 | tee "$work/f.log"
grep -q '^from formula import.*blueutil' "$uf" || fail "user.nami doesn't list formula:blueutil"
hash -r
p=$(command -v blueutil) || fail "blueutil isn't in PATH"
case $p in */.local/state/nami/*|/nix/*) ;; *) fail "blueutil is $p, not nami's" ;; esac
blueutil --version || fail "blueutil doesn't run"
keg=$(ls -d "$prefix"/Cellar/blueutil/* | head -1)
if [ -f "$keg/.nami-bottle" ]; then
  [ "$(readlink "$prefix/opt/blueutil")" = "../Cellar/blueutil/$(basename "$keg")" ] || fail "opt/blueutil doesn't link to $keg"
  grep -q "$(cat "$keg/.nami-bottle")" "$lock" || fail "nami.lock doesn't pin blueutil's bottle by its sha256"
  grep -q 'ghcr.io/v2/homebrew/core/blueutil/blobs/sha256:' "$lock" || fail "nami.lock doesn't name blueutil's bottle"
else
  echo "blueutil is Homebrew's own here ($keg): nami used it"
fi

step "formula:blueutil: removed, undone"
nami remove formula:blueutil
hash -r
! command -v blueutil >/dev/null 2>&1 || case $(command -v blueutil) in */.local/state/nami/*|/nix/*) fail "blueutil still in PATH" ;; esac
nami undo
hash -r
command -v blueutil >/dev/null || fail "nami undo didn't bring blueutil back"
blueutil --version
else
step "formula:blueutil on an Intel Mac: Homebrew has no bottle, so nami refuses it"
cp "$uf" "$work/user.before-f"
! nami install formula:blueutil > "$work/f.log" 2>&1 || fail "formula:blueutil installed on an Intel Mac, with no bottle for one"
cat "$work/f.log"
cmp -s "$uf" "$work/user.before-f" || fail "user.nami changed"
fi

step "formula:jq in a prefix of its own: relocated, signed again, running"
own=$work/brew
mkdir -p "$own"
cp "$uf" "$work/user.before-jq"
NAMI_HOMEBREW_PREFIX=$own nami install formula:jq 2>&1 | tee "$work/f.log"
for k in jq oniguruma; do
  [ -f "$(ls -d "$own/Cellar/$k"/* | head -1)/.nami-bottle" ] || fail "$k wasn't poured into $own"
  [ -L "$own/opt/$k" ] || fail "no $own/opt/$k"
done
for f in "$own"/Cellar/jq/*/bin/jq "$own"/Cellar/jq/*/lib/libjq.*.dylib "$own"/Cellar/oniguruma/*/lib/libonig.*.dylib; do
  [ -L "$f" ] && continue
  otool -L "$f" | tee -a "$work/otool.log"
  ! otool -L "$f" | grep -q '@@HOMEBREW_' || fail "$f still names a placeholder"
  codesign --verify "$f" || fail "$f isn't signed"
done
grep -q "$own/opt/oniguruma/lib/libonig" "$work/otool.log" || fail "jq doesn't load oniguruma from $own/opt"
"$own"/Cellar/jq/*/bin/jq -n '1+1' | grep -qx 2 || fail "the relocated jq doesn't run"
cp "$work/user.before-jq" "$uf"
NAMI_HOMEBREW_PREFIX=$own nami apply

step "appstore: found by name and by id"
nami search xcode | tee "$work/a.log"
grep -q 'appstore:xcode' "$work/a.log" || fail "nami search doesn't show the App Store's Xcode as appstore:xcode"
nami info appstore:xcode | tee "$work/a.log"
grep -q 'Xcode' "$work/a.log" || fail "nami info appstore:xcode doesn't say Xcode"
nami info appstore:497799835 | tee "$work/a.log"
grep -q 'Xcode' "$work/a.log" || fail "nami info appstore:497799835 doesn't say Xcode"
printf 'from appstore import {\n\txcode\n\tfinal-cut-pro\n}\n\nuser ada {\n\tpackages {\n\t\txcode\n\t\tfinal-cut-pro\n\t}\n}\n' > "$work/user.nami"
nami check "$work/user.nami" > "$work/a.log" 2>&1 || { cat "$work/a.log"; fail "nami check refused App Store apps by name"; }

step "appstore: not signed in, it says what to do and changes nothing"
cp "$uf" "$work/user.before-app"
rc=0; perl -e "alarm 600; exec @ARGV" nami install appstore:amphetamine > "$work/a.log" 2>&1 < /dev/null || rc=$?
cat "$work/a.log"
[ "$rc" != 0 ] || fail "an App Store install with nobody signed in went through"
grep -Eq "isn't signed in to an Apple Account|mas asks for this Mac's password|mas couldn't install" "$work/a.log" || fail "it didn't say what to do"
! grep -qi 'apple account.s password:' "$work/a.log" || fail "something asked for the Apple Account's password"
cmp -s "$uf" "$work/user.before-app" || fail "user.nami changed"

step "appstore: refused in system.nami"
printf 'from appstore import 497799835 as xcode\n\nsystem {\n\tpackages {\n\t\txcode\n\t}\n}\n' > "$work/system.nami"
rc=0; nami check "$work/system.nami" > "$work/a.log" 2>&1 || rc=$?
cat "$work/a.log"
grep -q "each person's" "$work/a.log" || fail "nami check didn't refuse an App Store app for everyone"

step "cask:antigravity-cli: a command_wrapper, its script in PATH"
nami info cask:antigravity-cli | tee "$work/c.log"
grep -q "puts the command agy in your PATH: a script that runs antigravity from its download (AGY_CLI_DISABLE_AUTO_UPDATE=true)" "$work/c.log" || fail "nami info doesn't say what Antigravity CLI's command_wrapper does"
nami install cask:antigravity-cli 2>&1 | tee "$work/c.log"
hash -r
p=$(command -v agy) || fail "agy isn't in PATH"
case $p in */.local/state/nami/*|/nix/*) ;; *) fail "agy is $p, not nami's" ;; esac
cat "$p"
head -1 "$p" | grep -qx '#!/bin/sh' || fail "agy isn't nami's script"
grep -qx "export AGY_CLI_DISABLE_AUTO_UPDATE='true'" "$p" || fail "agy's script doesn't set the cask's variable"
real=$(sed -n "s/^exec '\\([^']*\\)'.*/\\1/p" "$p")
case $real in "/Library/Application Support/nami/casks/"*/nami-files/antigravity) ;; *) fail "agy's script runs $real, not the download nami keeps" ;; esac
[ -x "$real" ] || fail "$real isn't executable"
perl -e 'alarm 60; exec @ARGV' agy --version 2>&1 | tee "$work/c.log" || perl -e 'alarm 60; exec @ARGV' agy --help 2>&1 | tee "$work/c.log" || fail "agy doesn't run"
nami remove cask:antigravity-cli
hash -r
gone_agy=$(command -v agy 2>/dev/null || true)
case $gone_agy in */.local/state/nami/*|/nix/*) fail "agy still in PATH: $gone_agy" ;; esac

step "cask:goreleaser/tap/goreleaser: a real tap's cask, shown and asked about"
cp "$uf" "$work/user.before-tap"
t=cask:goreleaser/tap/goreleaser
rc=0; nami install "$t" < /dev/null > "$work/t.log" 2>&1 || rc=$?
cat "$work/t.log"
[ "$rc" != 0 ] || fail "a tap's cask was installed without a terminal or --yes"
grep -q "$t: goreleaser .*, from the tap goreleaser/tap" "$work/t.log" || fail "nami didn't show the tap's cask before changing anything"
grep -q "from github.com/goreleaser/homebrew-tap at " "$work/t.log" || fail "nami didn't say the tap's repo and commit"
grep -q "links the program goreleaser into your PATH" "$work/t.log" || fail "nami didn't say what the tap's cask does"
approved=$(grep -o "nami install --yes $t#approved=[0-9a-f]\\{40\\}" "$work/t.log" | head -1 | sed 's/^nami install --yes //')
[ -n "$approved" ] || fail "nami didn't say how to install the commit it showed"
cmp -s "$uf" "$work/user.before-tap" || fail "user.nami changed"
# In a terminal: the question itself; No changes nothing. (script(1) gives it one, on macOS.)
printf 'n\n' | script -q "$work/pty.log" nami install "$t" > /dev/null 2>&1 || true
cat "$work/pty.log"
grep -q "Install it, and trust the tap goreleaser/tap from now on? \\[y/N\\]" "$work/pty.log" || fail "nami didn't ask, in a terminal"
grep -q "not installed; nothing was changed" "$work/pty.log" || fail "No didn't leave it uninstalled"
cmp -s "$uf" "$work/user.before-tap" || fail "user.nami changed after No"
nami install --yes "$approved" 2>&1 | tee "$work/t.log"
nami config get packages --json --file "$uf" | grep -q "\"$t\"" || fail "user.nami doesn't list $t"
grep -q "${approved#*#approved=}" "$lock" || fail "nami.lock doesn't pin the commit shown"
hash -r
p=$(command -v goreleaser) || fail "goreleaser isn't in PATH"
case $p in */.local/state/nami/*|/nix/*) ;; *) fail "goreleaser is $p, not nami's" ;; esac
goreleaser --version || fail "goreleaser doesn't run"
nami remove "$t"
cp "$work/user.before-tap" "$uf"

cp "$work/user.was" "$uf"
nami apply
rm -rf "$work"
echo "OK: Homebrew's formulae, the App Store, a command_wrapper cask and a real tap's cask"
