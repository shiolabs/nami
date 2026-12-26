---
title: "system.nami on your distribution"
description: "As an administrator, install apps for everyone, run services and write files in /etc from one file, /etc/nami/system.nami."
---

`/etc/nami/system.nami` is the computer's file: what everyone on it gets. On Ubuntu, Fedora or any other distribution it holds apps, services and `/etc` files, and those that the [packages it lists](packages.md#set-up-the-program-with-its-package) set up. The distribution keeps its own users, kernel and settings.

## Install an app for everyone

Anyone in your distribution's admin group (`sudo`, `wheel` or `admin`) can change the computer's file. Run nami as yourself, not with `sudo`:

```sh
nami install --system htop
```

```nami file="/etc/nami/system.nami" diff
+ from nixpkgs import htop
+
  system {
+ 	packages {
+ 		htop
+ 	}
  }
```

nami's daemon asks for your password and makes the change as root. `nami status` tells you whether you're an admin.

## Edit the file, then apply

That command writes a line in the file and applies it. You can write the line yourself:

```nami file="/etc/nami/system.nami"
from nixpkgs import htop
from aur import google-chrome

system {
	packages {
		htop
		google-chrome  // from the AUR: nami builds it here
	}
}
```

```sh
sudo nami apply
```

Without `sudo`, `nami apply` is your own user.nami. Each apply is a [change](changes.md) you can undo, with `sudo nami undo`.
What's for a whole system, such as `users`, `timezone` and a name after `system`, is skipped here with a warning: your distribution keeps its own.

## Run a service

List a service under `services` and `sudo nami apply` turns it on:

```nami file="/etc/nami/system.nami"
system {
	services {
		syncthing@ada  // the unit the package ships, for ada
		tailscaled {
			package "tailscale"  // the unit isn't named after its package
		}
		cups.socket  // a unit by its whole name
	}
}
```

nami installs each package with its unit and starts it with the computer. Take it out and apply, and the service stops and its unit goes. A change that makes a service fail [goes back](changes.md#when-a-change-breaks-a-service). Services need systemd, or launchd on a Mac ([On a Mac](#on-a-mac)); without either, nami sets up everything else and says so.

The same entries in your user.nami run as your own services ([user.nami](user-nami.md#run-a-service-for-yourself)).

### Change a package's service

Settings under an entry go into a drop-in, and nami doesn't change the package's own unit:

```nami file="/etc/nami/system.nami"
system {
	services {
		syncthing@ada {
			environment {
				STNORESTART "1"
			}
			after {
				network-online.target
			}
			restart "always"
		}
	}
}
```

Other keys are `enable false`, `description`, `dir` and `user`. Every key is in [the options reference](https://namios.dev/docs/reference/options#services-package).

### Run your own program

Give an entry `run` and nami writes the unit for you:

```nami file="/etc/nami/system.nami"
system {
	services {
		myapp {
			run "myapp-server --port 8080"  // one command line
			environment {
				RUST_LOG "info"
			}
			after {
				network-online.target
			}
			/etc/myapp/config.toml {  // its own file: it restarts when this changes
				port 8080
			}
		}
	}
}
```

It runs as a user made up for it, with `/var/lib/myapp` for its data, starts with the computer and restarts when it fails. Give `user` to run it as someone else.

### Run a script on a schedule

`script` runs several lines with `bash -e`, and `at` starts it on a schedule instead of with the computer:

```nami file="/etc/nami/system.nami"
system {
	services {
		backup {
			script `
				cd /srv
				tar czf /backup/srv.tgz .
				`
			at "daily"  // or "Mon..Fri 18:00", "*-*-* 04:00"
			systemd {  // any other systemd setting, by section
				Service {
					Nice 10
				}
				Timer {
					RandomizedDelaySec "15min"
				}
			}
		}
	}
}
```

A run missed while the computer was off happens when it's back on. `systemd` can set anything except `ExecStart`.

### See what apply will do

`--dry-run` shows which units nami writes, starts and restarts, without changing anything:

```sh
sudo nami apply --dry-run
```

```text
write /etc/systemd/system/myapp.service
start myapp.service
restart syncthing@ada.service (/etc/syncthing/config.xml changed)
```

A service whose unit didn't change keeps running. Units go in `/etc/systemd/system`, so `systemctl status myapp` works. Change them in your file: nami puts its own copy back at the next apply.

### On a Mac

On a Mac, launchd runs the services. `sudo nami apply` makes each service in system.nami a LaunchDaemon, `/Library/LaunchDaemons/dev.namios.svc.<name>.plist`, and starts it, and it starts again with the Mac. The services in your user.nami are LaunchAgents in `~/Library/LaunchAgents`, and run while you're logged in. Changing, removing and undoing a service, and its own files in `/etc`, work the same on both.

```sh
sudo launchctl print system/dev.namios.svc.myapp    # yours: launchctl print gui/$(id -u)/dev.namios.svc.myapp
```

Each service's output is in `/Library/Logs/nami/<name>.log`, and yours in `~/Library/Logs/nami`. `nami status` shows whether each one is running.

A few things are different on a Mac:

- A Mac can't make up a user for a service, so a service without `user` runs as root, and nami says so the first time it starts. `user` runs it as someone the Mac has.
- A service's data folder is `/var/lib/<name>` on both, so its settings files are the same.
- `at` takes the schedules launchd can follow: `hourly`, `daily`, `weekly`, `monthly`, `yearly`, and times like `Mon..Fri 18:00`, `*-*-* 04:00` or `*-*-01 03:30`. A run missed while the Mac was asleep happens when it wakes, but not one missed while it was off.
- `after` doesn't apply. launchd starts services together, and starts one again when it fails, so a service whose database isn't ready yet tries again.
- `systemd` settings that launchd has, such as `Type "oneshot"`, `Nice`, `UMask` and `StateDirectory`, apply. Sandboxing and limits don't, and nami names any other setting it leaves out.

A package's own unit runs on a Mac when launchd can run it. A unit that a socket starts, that forks into the background, or that has its own command to stop it is left out, and `nami apply` says why. Most nixpkgs packages ship their units for Linux only. For those, give the service a command for Macs under `macos`:

```nami file="~/.config/nami/user.nami"
user ada {
	services {
		syncthing.service {
			macos {
				run "syncthing serve --no-browser"
			}
		}
	}
}
```

`macos` takes the same settings as the service. On a Mac they replace the service's own, except that `environment` and `systemd` add to them. Linux ignores them. A program that won't run as root, such as PostgreSQL, gets `user "nobody"` there.

## Write a file in /etc

Most programs read their settings from `/etc`. Write those files under `files`:

```nami file="/etc/nami/system.nami"
system {
	files {
		/etc/ssh/sshd_config.d/10-nami.conf {
			content `
				PasswordAuthentication no
				`
			restarts {
				"sshd.service"  // restarted when the file changes
			}
		}
		/etc/docker/daemon.json {  // settings, written as JSON
			log-driver "local"
		}
		/etc/sudoers.d/90-ops {
			content `
				%ops ALL=(ALL) ALL
				`
			mode "0440"
		}
	}
}
```

nami copies each file into place, owned by root unless you give `owner` and `group`, and moves a file that was already there to `<file>.nami-backup`. `reload` runs a command when a file changes. `source "./certs"` in a path's block copies a file or folder from next to your nami file. On a Mac, `restarts` restarts a service that nami runs there.

nami won't write `/etc/passwd`, `/etc/shadow`, `/etc/group`, `/etc/gshadow`, `/etc/sudoers`, `/etc/fstab`, `/etc/crypttab` or `/etc/nami`: a mistake there can lock everyone out or stop the computer from starting. Use a file under `/etc/sudoers.d/` instead. Units go under `services`, not in `/etc/systemd`. Every form is in [the options reference](https://namios.dev/docs/reference/options#files).
