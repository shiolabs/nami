#!/bin/bash
# Runs inside a privileged Ubuntu container; see tests/adopt.sh.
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
outside() { as 'nami state --json' | jq -e "$1"; }

# From outside nami: htop by apt (tests/adopt.sh), ruff by pip, prettier as npm -g leaves it.
as 'pip install --user --break-system-packages -q ruff' || { echo "FAIL pip didn't install ruff"; exit 1; }
mkdir -p /usr/local/lib/node_modules/prettier /usr/local/lib/node_modules/lodash
echo '{"name":"prettier","version":"3.4.2","bin":"bin/prettier.cjs"}' > /usr/local/lib/node_modules/prettier/package.json
echo '{"name":"lodash","version":"4.17.21"}' > /usr/local/lib/node_modules/lodash/package.json

echo "== noticed"
check "nami state lists htop, from apt, with nami's package for it" "outside '.outside | any(.name == \"htop\" and .by == \"apt\" and .entries == [\"htop\"] and .remove == \"sudo apt remove htop\" and (.version | length > 0))'"
check "ruff, from pip, as pypi:ruff" "outside '.outside | any(.name == \"ruff\" and .by == \"pip\" and .entries == [\"pypi:ruff\"])'"
check "prettier, from npm, as npm:prettier; a library there isn't a program" "outside '.outside | any(.name == \"prettier\" and .by == \"npm\" and .entries == [\"npm:prettier\"]) and all(.name != \"lodash\")'"
check "not the system as it was installed, nor what apt pulled in" "outside '.outside | all(.name != \"bash\" and .name != \"coreutils\" and .name != \"apt\" and .name != \"libc6\" and .name != \"libncursesw6\")'"
check "pip itself came by apt: listed once, by apt" "outside '[.outside[] | select(.name | test(\"pip\"))] | all(.by == \"apt\")'"
check "nami status counts them and says how to bring them in" "as 'nami status' > /tmp/st && grep -q 'from outside nami' /tmp/st && grep -q 'nami adopt' /tmp/st"
check "nami status --json has the same list" "as 'nami status --json' | jq -e '.outside | any(.name == \"htop\")'"
check "nami state, for a person, names them" "as 'nami state' > /tmp/s && grep -q 'From outside nami' /tmp/s && grep -q 'htop · apt · nami has it: htop' /tmp/s"
# apt's answer is kept while dpkg's records and the catalog stay as they are.
ms() { local s; s=$(date +%s%N); as "$1" >/dev/null 2>&1; echo $(( ($(date +%s%N) - s) / 1000000 )); }
again=$(ms 'nami status'); plain=$(ms 'nami list --json')
check "nami status doesn't match apt's packages against the catalog each time ($again ms; nami list: $plain ms)" "[ $again -lt 300 ]"

echo "== adopted"
check "a name that isn't from outside is refused, as data" "! as 'nami adopt nothere --json' > /tmp/e 2>/dev/null && jq -e '.error.code == \"not_found\"' /tmp/e"
check "nami adopt htop ruff installs both with nami" "as 'nami adopt htop ruff --yes' > /tmp/a 2>&1 && grep -q 'htop .* apt → htop' /tmp/a && grep -q 'ruff .* pip → pypi:ruff' /tmp/a"
check "and then says how to remove the copies from outside" "tail -3 /tmp/a | head -1 | grep -q 'still there' && tail -2 /tmp/a | grep -qx '  sudo apt remove htop' && tail -1 /tmp/a | grep -qx '  pip uninstall ruff' && ! grep -q prettier /tmp/a"
check "user.nami lists them" "grep -q '^from nixpkgs import.*htop' $FILE && grep -q '^from pypi import ruff' $FILE && grep -qP '^\t\thtop\$' $FILE && grep -qP '^\t\truff\$' $FILE"
check "nami list has them, from their sources" "as 'nami list --json' > /tmp/l && jq -e 'any(.attr == \"htop\") and any(.attr == \"pypi:ruff\")' /tmp/l"
check "nami's htop and ruff run" "as '~/.local/state/nami/profile/bin/htop --version' | grep -q htop && as '~/.local/state/nami/profile/bin/ruff --version' | grep -q '^ruff '"
check "they aren't from outside any more; prettier still is" "outside '.outside | all(.name != \"htop\" and .name != \"ruff\") and any(.name == \"prettier\")'"
check "nami state has them in the person's setup, with sources" "outside '.user.packages | any(.entry == \"htop\" and .source == \"nixpkgs\") and any(.entry == \"pypi:ruff\" and .source == \"pypi\")' && outside '.user.change >= 1 and .user.pending == false and .user.name == \"alice\"'"
check "adopting one already brought in says it isn't from outside" "! as 'nami adopt htop --json' > /tmp/e 2>/dev/null && jq -e '.error.code == \"not_found\"' /tmp/e"

echo "== undone"
check "nami undo takes the change back" "as 'nami undo'"
check "htop too: apt's kept answer is still right" "outside '.outside | any(.name == \"htop\" and .by == \"apt\")'"
check "a package apt installs later is seen (dpkg's records changed)" "DEBIAN_FRONTEND=noninteractive apt-get -qq install -y tree >/dev/null 2>&1 && outside '.outside | any(.name == \"tree\" and .entries == [\"tree\"])'"
check "ruff is from outside again" "outside '.outside | any(.name == \"ruff\" and .by == \"pip\")'"

echo "== with sudo, for everyone"
check "as root, nami adopt jq lists it in system.nami" "nami adopt jq --yes --json > /tmp/r 2>/tmp/r.err && grep -q '^from nixpkgs import.*jq' /etc/nami/system.nami && grep -qP '^\t+(packages )?jq\$' /etc/nami/system.nami"
check "with --json, stdout is the JSON alone; the rest is on stderr" "[ \"\$(cat /tmp/r)\" = '{\"ok\":true}' ] && grep -q 'Installed jq' /tmp/r.err && grep -q 'sudo apt remove jq' /tmp/r.err"
check "the same for nami install and nami remove" "as 'nami install tree --json 2>/tmp/i.err' > /tmp/i && [ \"\$(cat /tmp/i)\" = '{\"ok\":true}' ] && grep -q 'Installed tree' /tmp/i.err && as 'nami remove tree --json 2>/dev/null' > /tmp/i && [ \"\$(cat /tmp/i)\" = '{\"ok\":true}' ]"
check "a failure is the error alone" "! as 'nami install no-such-package-here --json 2>/dev/null' > /tmp/i && jq -e '.error.code' /tmp/i && [ \"\$(wc -l < /tmp/i)\" = 1 ]"
check "it isn't from outside for alice either" "outside '.outside | all(.name != \"jq\")' && outside '.system.packages | any(.entry == \"jq\")'"

[ $fails = 0 ] && echo PASS || { echo "FAILED: $fails"; exit 1; }
