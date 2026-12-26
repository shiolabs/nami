---
title: "system.nami on your distribution"
description: "Apps for all users, services and /etc files, defined in /etc/nami/system.nami."
---

`/etc/nami/system.nami` defines the configuration of the computer for all users. On Ubuntu, Fedora and other distributions, it contains apps, services and `/etc` files, including those configured by the [packages it lists](packages.md#set-up-the-program-with-its-package). Users, the kernel and system settings remain under the distribution's control.

## Install for all users

Members of the distribution's administrator group (`sudo`, `wheel` or `admin`) can change `system.nami`. Run the command without `sudo`:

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

nami's daemon asks for your password and makes the change as root. `nami status` reports whether you are an administrator.

## Edit and apply

`nami install --system` edits the file and applies it. The file can also be edited directly:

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

Without `sudo`, `nami apply` applies your `user.nami`. Each apply creates a [generation](changes.md) (`change` in nami's output), which `sudo nami undo` reverts.
Keys that define a whole system, such as `users`, `timezone` and a name after `system`, are skipped with a warning: the distribution controls these.

## Services

`sudo nami apply` enables and starts each service listed under `services`:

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

nami installs each package with its unit and starts the unit at boot. Removing the entry and applying stops the service and removes its unit. If a change makes a service fail, nami [rolls back](changes.md#automatic-rollback). Services require systemd, or launchd on macOS ([macOS](#macos)). Without either, nami applies everything else and prints a message.

The same entries in `user.nami` run as [user services](user-nami.md#user-services).

### Override a package's unit

Settings under an entry are written to a drop-in. The package's unit is not modified:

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

Other keys are `enable false`, `description`, `dir` and `user`. All keys are in [the options reference](https://namios.dev/docs/reference/options#services-package).

### Define a service

An entry with `run` generates a unit:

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

The service runs as a dynamically allocated user, stores its data in `/var/lib/myapp`, starts at boot and restarts on failure. `user` selects another account.

### Scheduled scripts

`script` runs several lines with `bash -e`. `at` starts the service on a schedule instead of at boot:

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

A run missed while the computer was off starts at the next boot. `systemd` can set anything except `ExecStart`.

### Dry run

`--dry-run` lists the units nami would write, start and restart, without changing anything:

```sh
sudo nami apply --dry-run
```

```text
write /etc/systemd/system/myapp.service
start myapp.service
restart syncthing@ada.service (/etc/syncthing/config.xml changed)
```

A service whose unit did not change keeps running. Units are written to `/etc/systemd/system`, so `systemctl status myapp` works. Edit services in `system.nami`: the next apply overwrites edits to the unit files.

### macOS

On macOS, launchd runs the services.

| | `system.nami` | `user.nami` |
|---|---|---|
| Type | LaunchDaemon | LaunchAgent |
| Location | `/Library/LaunchDaemons/dev.namios.svc.<name>.plist` | `~/Library/LaunchAgents` |
| Runs | From boot | While you are logged in |
| Log | `/Library/Logs/nami/<name>.log` | `~/Library/Logs/nami` |

Changing, removing and undoing a service, and its files in `/etc`, work as on Linux. `nami status` reports whether each service is running.

```sh
sudo launchctl print system/dev.namios.svc.myapp    # yours: launchctl print gui/$(id -u)/dev.namios.svc.myapp
```

Differences from Linux:

- **User.** macOS cannot allocate a dynamic user, so a service without `user` runs as root. nami prints a message the first time it starts. `user` selects an existing account.
- **Data.** The data folder is `/var/lib/<name>` on both systems, so the service's settings files are the same.
- **Schedules.** `at` accepts `hourly`, `daily`, `weekly`, `monthly`, `yearly`, and times such as `Mon..Fri 18:00`, `*-*-* 04:00` or `*-*-01 03:30`. A run missed during sleep starts on wake. A run missed while the computer was off is skipped.
- **Order.** `after` has no effect. launchd starts services together and restarts one that fails, so a service whose database is not ready retries.
- **systemd settings.** Those with a launchd equivalent, such as `Type "oneshot"`, `Nice`, `UMask` and `StateDirectory`, apply. Sandboxing and limits do not. nami lists the settings it ignores.

A package's own unit runs if launchd supports it. `nami apply` skips a unit that is socket-activated, forks into the background or has its own stop command, and prints the reason. Most nixpkgs packages include units for Linux only. For those, set a command under `macos`:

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

`macos` accepts the same settings as the service. On macOS they replace the service's own, except `environment` and `systemd`, which are merged. Linux ignores them. A program that refuses to run as root, such as PostgreSQL, needs `user "nobody"` there.

## Files in /etc

`files` writes files in `/etc`:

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

| Key | Definition |
|---|---|
| `content` | The file's text. |
| `source "./certs"` | Copies a file or folder from a path relative to the nami file. |
| `owner`, `group` | Ownership. Default: root. |
| `mode` | Permissions. |
| `restarts` | Services to restart when the file changes. On macOS, services that nami runs. |
| `reload` | A command to run when the file changes. |

Files are copied into place. An existing file is moved to `<file>.nami-backup`.

nami refuses to write `/etc/passwd`, `/etc/shadow`, `/etc/group`, `/etc/gshadow`, `/etc/sudoers`, `/etc/fstab`, `/etc/crypttab` and `/etc/nami`, because an error there can prevent login or boot. For sudo rules, use a file under `/etc/sudoers.d/`. Define units under `services`, not in `/etc/systemd`. All forms are in [the options reference](https://namios.dev/docs/reference/options#files).
