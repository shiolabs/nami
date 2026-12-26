---
title: "Troubleshooting"
description: "Diagnostic commands, common error messages and their fixes, rollback, logs and problem reports."
---

Most of nami's messages include the command to run. This page covers the common ones.

## Diagnostics

These commands change nothing:

```sh
nami status      # who you are to nami, your change, the catalog, services
nami doctor      # the store, graphics drivers, and whether services can run
nami check       # problems in your file, line by line
```

`nami status` marks each line with `✓`, `⚠` or `✗` and names the command to run:

```text
ada · only you
  ✓ Change 13 is in use · 22 apps
  ✓ Catalog · 147,997 packages · updated 2 days ago
  ⚠ system.nami has changes not applied yet · sudo nami apply
```

`✗ No catalog yet` means there is no catalog to install from: `nami update --refresh` fetches one. In `nami doctor`, `⚠ Graphics drivers aren't set up` means apps with a window may not start: run `nami apply`.

## Daemon and catalog errors

| Message | Fix |
|---|---|
| `the nami daemon isn't running` | `sudo systemctl enable --now nami-daemon`. If it does not start, see `journalctl -u nami-daemon`. |
| `the nami daemon closed the connection` | The daemon restarted. Run the command again. |
| `no package catalog here yet` | Run the installer again. |
| On a Mac: `Restart the Mac, then install nami again` | An empty `/nix` from an earlier Nix or nami installation remains until macOS restarts. Restart, then run the installer again. |
| `... isn't signed` or `signed by "nami-1", which this computer doesn't trust` | Pass the key with `--trust`, or `--unsigned` for a catalog you built yourself. |
| `the signature by "nami-1" doesn't match` | The catalog was changed after it was signed. Do not use it; fetch it again from nami's site. |

Without systemd, start the daemon with `sudo rc-service nami-daemon start` (OpenRC) or `sudo ln -s /etc/sv/nami-daemon /var/service/` (runit).

## File errors

`nami apply` checks the whole file first and changes nothing if it has an error. Each message gives the line:

```text
/home/ada/.config/nami/user.nami:7: error: settings: org.gnome.desktop.interface has no key colour-scheme (did you mean `color-scheme`?)
```

| Message | Fix |
|---|---|
| `` unknown key `pakages` (did you mean `packages`? or this file needs a newer nami (nami self-update)) `` | Correct the name. If it is correct, nami is too old: `nami self-update`. |
| `true or false: write false (no is text)` | Write `true` or `false`, not `yes`, `no`, `on` or `off`. |
| `` `users` only works on namiOS `` | A warning: the distribution manages its own users, hostname and time zone. |
| `home settings are each person's own` | Move `settings` and dotfiles to user.nami. |
| `~/user.nami and ~/.config/nami/user.nami are both there` | nami uses `~/user.nami`. Move what you want to keep into one file and delete the other. |
| `files writes /etc, so it's only for system.nami` | Put `/etc` files in [system.nami](system-nami.md#files-in-etc). |
| `... is a project's file` | Use `nami shell` and `nami run` in the project, not `nami apply` ([Projects](projects.md)). |

## Installation errors

nami skips packages it cannot install, sets up the rest and lists the skipped ones at the end.

| Message | Fix |
|---|---|
| `` fierfox isn't in the catalog, so it's left out (did you mean `firefox`?) `` | `nami search <word>` finds the current name. |
| `no binary cache has foo-1.2 (nixpkgs couldn't build it)` | The build failed in nixpkgs. Run `nami update --refresh` later and apply again. |
| `not a version the catalog has` | `nami versions <name>` lists every version. |
| `Not changed: that needs an administrator's name and password.` | Install for your own user, or ask an admin. To make ada an admin: `sudo usermod -aG sudo ada` (Ubuntu) or `sudo usermod -aG wheel ada` (Fedora, Arch). |
| `steam isn't free software, and this file says unfree false` | Remove `unfree false`. Unfree apps are built on the computer, which takes longer. |
| `cache https://... isn't trusted on this machine` | Only an admin can add a cache, in system.nami's `caches` ([Share builds](share-builds.md)). |

## Lock file errors

| Message | Fix |
|---|---|
| `ripgrep isn't in nami.lock; apply without --locked` | Apply without `--locked`, then commit the new `nami.lock`. |
| `... builds something different from what nami.lock says` | A package file changed. Apply without `--locked` to update the lock file. |
| `the pinned catalog isn't on this computer` | `nami apply --upgrade` moves the lock file to the current catalog. |

## Build failures

A failed build prints the path of its log:

```text
error: build failed (exit status: 2); full log: /nami/cache/logs/abc123...-mytool-1.0.log
```

`nami build -K <folder>` keeps the build folder for inspection ([Custom packages](packages.md)).

## Other errors

| Message | Fix |
|---|---|
| `none of your keys can open it` | Run `nami secret key` and send the output to someone who can already open it ([Secrets](secrets.md)). |
| `settings: skipped, no desktop session here` | Run `nami apply` from a terminal in the desktop session, not over ssh. |
| `couldn't edit this file's layout in place safely` | `nami config` cannot change that part of the file. Edit it by hand. |
| `couldn't update ~/.config/nami from the repo` | The pull conflicts with uncommitted edits. Resolve it in `~/.config/nami`, starting with `git status`. |
| `... (it was changed by hand)` | nami restored its own copy and moved the changed file aside. Make the change in your nami file. |
| `nami's window couldn't open` | The app requires Vulkan. `nami doctor` shows the graphics drivers. The `nami` command does everything the app does. |
| A device ignores a new udev rule | Run `sudo udevadm trigger` for devices already plugged in. |

## Commands not found on a Mac

A macOS update can replace /etc/zshrc and remove the lines that add nami's programs to PATH. nami restores them when the Mac starts and once a day. `nami doctor` reports if they are missing. To restore them now:

```sh
sudo nami os-update --set-up
```

Then open a new terminal window.

## Rollback

Each apply creates a generation (`change` in nami's output). `nami history` lists them; `nami undo` activates another:

```sh
nami undo          # the change before this one
nami history       # all of them
nami undo 7        # any change, back or forward
```

`nami undo` also restores your file and its `nami.lock`, so the next apply keeps the restored generation ([Generations and rollback](changes.md#rollback)).

## Logs

| Log | Location |
|---|---|
| The daemon | `journalctl -u nami-daemon` |
| Builds | `/nami/cache/logs/` (on a Mac, `/nix/var/nami/cache/logs/`) |
| System services | `journalctl -u <name>` |
| User services | `journalctl --user -u <name>` |
| A project's services | `nami logs` |

## Report a problem

`nami report` asks what happened and shows everything it will send before sending it:

```sh
nami report
nami report --show       # only show what would be sent
```

A report contains your text, nami's version, the distribution, the output of `nami doctor`, the last ten changes (the user's and the system's), user.nami and system.nami. Values marked `secret` are left out. A token written in plain text in a file is included: use `--no-files` if a file has one.
