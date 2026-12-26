#!/bin/sh
# nami's services on a Mac, as launchd jobs (src/launchd.rs), for real: e2e.sh runs it with
# nami installed, as the person (sudo for the computer's). Never on a Mac someone uses: it
# changes their user.nami and system.nami, and starts and stops jobs.
#   yours (user.nami)      a LaunchAgent from a script, running as you with its env,
#                               its log in ~/Library/Logs/nami; an `at daily` one loaded
#                               with its schedule, not running; nami status says active;
#                               nami undo stops them and takes their plists away
#   the computer's (system)     a LaunchDaemon as root with /var/lib/<name> made for it and
#                               its own /etc file, which changed restarts it; one as nobody
#                               (`user`) whose folders (StateDirectory, RuntimeDirectory) are
#                               made nobody's before it becomes nobody; --dry-run says what
#                               it'd write and start; sudo nami undo, twice, takes it all away
# usage: tests/mac/services.sh
set -eu
[ "$(uname -s)" = Darwin ] || { echo "this is for a Mac"; exit 1; }
work=$(mktemp -d /tmp/nami-services.XXXXXX)
step() { printf '\n=== %s\n' "$*"; }
fail() { printf '\nFAIL: %s\n' "$*"; exit 1; }
nami_root=/nix/var/nami/bin/nami
uid=$(id -u) me=$(id -un)
uf=$HOME/.config/nami/user.nami sf=/etc/nami/system.nami
agents=$HOME/Library/LaunchAgents daemons=/Library/LaunchDaemons
# A job's state, as launchctl prints it (sudo for the computer's).
printed() { case $1 in system/*) sudo launchctl print "$1" ;; *) launchctl print "$1" ;; esac > "$work/print.txt" 2>&1; }
running() { printed "$1" && grep -q 'state = running' "$work/print.txt"; }
wait_for() { i=0; until running "$1"; do i=$((i + 1)); [ $i -lt 60 ] || { cat "$work/print.txt"; fail "$1 isn't running"; }; sleep 0.5; done; }
wait_line() { i=0; until sudo grep -q "$2" "$1" 2>/dev/null; do i=$((i + 1)); [ $i -lt 60 ] || { sudo cat "$1" 2>/dev/null; fail "$1 doesn't say $2"; }; sleep 0.5; done; }
gone_job() { ! printed "$1" || { cat "$work/print.txt"; fail "$1 is still loaded ($2)"; }; }
# A nami file (a copy of it) without its last }, for more to go in; one with nothing in it yet starts as $2.
opened() { if grep -q '^}' "$1"; then sed '$d' "$1"; else echo "$2"; fi; }
pid_of() { printed "$1" && sed -n 's/^[[:space:]]*pid = \([0-9]*\).*/\1/p' "$work/print.txt" | head -1; }

step "your services: LaunchAgents"
mkdir -p "$(dirname "$uf")"
touch "$uf"
# The change before ours applies this file, so nami undo goes back to it (e2e.sh's last
# change may have applied an old ~/user.nami, which undo would bring back instead).
nami apply >/dev/null 2>&1 || nami apply
cp "$uf" "$work/user.was"
! grep -q '^[[:space:]]services ' "$uf" || fail "$uf has services already"
{ opened "$work/user.was" "user $me {"; cat <<'EOF'; } > "$uf"
	services {
		namitest-mine {
			script `
				echo "started as $(id -un) with $NAMI_SVC in $PWD"
				exec /bin/sleep 100000
				`
			environment {
				NAMI_SVC "hello"
			}
			dir "/private/tmp"
		}
		namitest-later {
			run "/bin/echo later"
			at "daily"
		}
	}
}
EOF
nami apply 2>&1 | tee "$work/apply-user.log"
mine=gui/$uid/dev.namios.svc.namitest-mine later=gui/$uid/dev.namios.svc.namitest-later
for j in namitest-mine namitest-later; do
  plutil -lint "$agents/dev.namios.svc.$j.plist" || fail "$j's plist isn't one launchd reads"
done
wait_for "$mine"
wait_line "$HOME/Library/Logs/nami/namitest-mine.log" "started as $me with hello in /private/tmp"
printed "$later" || { cat "$work/print.txt"; fail "the daily job isn't loaded"; }
! grep -q 'state = running' "$work/print.txt" || fail "the daily job runs now; it should wait for its time"
plutil -extract StartCalendarInterval.0.Hour raw "$agents/dev.namios.svc.namitest-later.plist" | grep -qx 0 || fail "the daily job's schedule isn't midnight"
nami status --json > "$work/status.json"
grep -q '"namitest-mine"' "$work/status.json" && grep -q '"active"' "$work/status.json" || { cat "$work/status.json"; fail "nami status doesn't say namitest-mine is active"; }
nami undo
gone_job "$mine" "after nami undo"
gone_job "$later" "after nami undo"
[ ! -e "$agents/dev.namios.svc.namitest-mine.plist" ] && [ ! -e "$agents/dev.namios.svc.namitest-later.plist" ] || fail "nami undo left the plists in $agents"
! grep -q namitest "$uf" || fail "nami undo didn't put $uf back"

step "the computer's: LaunchDaemons, as root and as nobody, with an /etc file"
sudo cat "$sf" > "$work/system.was"
! grep -q '^[[:space:]]services ' "$work/system.was" || fail "$sf has services already"
{ opened "$work/system.was" "system {"; cat <<'EOF'; } | sudo tee "$sf" >/dev/null
	services {
		namitest-root {
			script `
				echo "root: $(id -un), says $(cat /etc/namitest/said.txt), data $STATE_DIRECTORY"
				date > "$STATE_DIRECTORY/started"
				exec /bin/sleep 100000
				`
			/etc/namitest/said.txt `
				one
				`
		}
		namitest-nobody {
			script `
				echo "nobody: $(id -un) home $HOME"
				touch /var/lib/namitest-nobody/mine /var/run/namitest-nobody/mine
				exec /bin/sleep 100000
				`
			user "nobody"
			systemd {
				Service {
					StateDirectory "namitest-nobody"
					RuntimeDirectory "namitest-nobody"
				}
			}
		}
	}
}
EOF
sudo "$nami_root" apply --dry-run 2>&1 | tee "$work/dry.log"
grep -q "write $daemons/dev.namios.svc.namitest-root.plist" "$work/dry.log" && grep -q "start dev.namios.svc.namitest-nobody" "$work/dry.log" || fail "--dry-run doesn't say what it'd write and start"
sudo "$nami_root" apply 2>&1 | tee "$work/apply-system.log"
grep -q "services.namitest-root: runs as root on a Mac" "$work/apply-system.log" || fail "apply didn't say namitest-root runs as root"
root=system/dev.namios.svc.namitest-root nobody=system/dev.namios.svc.namitest-nobody
for j in namitest-root namitest-nobody; do
  plutil -lint "$daemons/dev.namios.svc.$j.plist" || fail "$j's plist isn't one launchd reads"
  [ "$(stat -f '%Su:%Sg %Lp' "$daemons/dev.namios.svc.$j.plist")" = "root:wheel 644" ] || fail "$j's plist isn't root's, 644: $(stat -f '%Su:%Sg %Lp' "$daemons/dev.namios.svc.$j.plist")"
done
wait_for "$root"
wait_line /Library/Logs/nami/namitest-root.log "root: root, says one, data /var/lib/namitest-root"
sudo test -f /var/lib/namitest-root/started || fail "namitest-root's /var/lib/namitest-root wasn't made"
wait_for "$nobody"
wait_line /Library/Logs/nami/namitest-nobody.log "nobody: nobody home /var/empty"
for d in /var/lib/namitest-nobody /var/run/namitest-nobody; do
  # It says its line before it makes its files: wait for them, not a time.
  i=0; while [ $i -lt 20 ] && ! sudo test -e "$d/mine"; do sleep 0.5; i=$((i + 1)); done
  [ "$(stat -f %Su "$d")" = nobody ] && [ "$(stat -f %Su "$d/mine")" = nobody ] || fail "$d isn't nobody's"
done
# Its /etc file changed: it restarts, and reads the new one.
was=$(pid_of "$root")
sudo sed -i '' 's/^\([[:space:]]*\)one$/\1two/' "$sf"
sudo "$nami_root" apply 2>&1 | tee "$work/apply-system2.log"
wait_line /Library/Logs/nami/namitest-root.log "says two"
[ "$(pid_of "$root")" != "$was" ] || fail "namitest-root wasn't restarted for its file"
# Undone twice: the file as it was, then no services, nor their plists or file.
sudo "$nami_root" undo
wait_line /Library/Logs/nami/namitest-root.log "says one"
sudo "$nami_root" undo
gone_job "$root" "after sudo nami undo"
gone_job "$nobody" "after sudo nami undo"
[ ! -e "$daemons/dev.namios.svc.namitest-root.plist" ] && [ ! -e "$daemons/dev.namios.svc.namitest-nobody.plist" ] || fail "sudo nami undo left the plists in $daemons"
[ ! -e /etc/namitest/said.txt ] || fail "sudo nami undo left /etc/namitest/said.txt"
! sudo grep -q namitest "$sf" || fail "sudo nami undo didn't put $sf back"
printf '\nPASS: services as launchd jobs\n'
