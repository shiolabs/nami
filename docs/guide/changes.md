---
title: "Changes and undo"
description: "Apply a file, look back at what changed, and go back to any earlier setup."
---

## Apply a change

Each apply builds your whole new setup next to the one you have, then switches to it at once. That setup is a change, and it has a number.

```sh
nami apply
```

```text
Downloaded 8 packages · 58 MB
Apps
  + ripgrep 15.2.0
  ~ firefox 150.0 → 150.0.2
Files
  + ~/.gitconfig
✓ Applied your user.nami.yaml in 12 s · change 13 · 58 MB more on disk
  Undo with nami undo
```

A change holds your packages, dotfiles, desktop settings, services and `/etc` files, and the file it came from. If the file has a mistake, nothing changes. A package that can't be found is left out and named.

## See what would change

Add `--dry-run` to see the difference without changing anything.

```sh
nami apply --dry-run
```

```text
Apps
  + htop 3.5.3
  + git 2.56.0
  − jq 1.8.2
Dry run · 3 changes · nothing was changed yet · nami apply
```

It still downloads what's needed, so the real apply is quick afterwards.

## Look back

`nami history` lists every change, newest first, with what it did to your apps; `●` marks the one in use.

```sh
nami history
nami diff 11 13      # what differs between two changes
```

```text
● 13  just now        + ripgrep  ~ firefox 150.0 → 150.0.2  · in use
  12  yesterday       + gimp
  11  3 days ago      − vlc

What a change did: nami diff 13 · Go back one: nami undo
```

## Go back

`nami undo` goes back to the change before this one, and puts your file and its `nami.lock` back, so the next `nami apply` doesn't redo what you undid:

```sh
nami undo
```

```text
Apps
  − ripgrep 15.2.0
✓ Back at change 12 · your user.nami.yaml and nami.lock restored
  Go forward again with nami undo 13
```

Undo goes back to the change you made this one from: if you undo, then install something, then undo again, you're back where you were before the install, and what you undid first stays undone. `nami undo 11` goes to any change, earlier or later.

Undo doesn't change the files in `home/`, or files you link with `source:`. Keep those in git. With [Sync](sync.md#undo-a-sync), `nami sync undo` takes back what a sync changed in `home/`.

### When a change breaks a service

After a change, nami watches the services it started or restarted for a few seconds. If one fails or keeps restarting, nami asks whether to go back to the change before:

```text
✗ web.service failed after change 13 · its log: journalctl -u web.service
Go back to change 12? [Y/n]
```

When nobody can answer (a script, `--json`, the daily update, an agent), it goes back by itself and the command fails with the reason `went_back`. Your file stays as you wrote it: fix it and apply again. `nami apply --keep` keeps the change even so.

A change to system.nami.yaml that leaves the computer without a network goes back the same way. A service that had already failed before the change doesn't count. This needs systemd: a Mac's services aren't watched yet.


## Old changes go by themselves

Old changes keep their packages, so `nami undo` is instant. To save disk space, a change goes by itself once it's 30 days old, with the packages nothing else uses. The current change and the 3 newest always stay. `cleanup:` sets when:

```yaml file="~/.config/nami/user.nami.yaml"
cleanup: 7d                            # after a week
# cleanup: off                         # never by themselves
# cleanup:                             # both: older than 90 days, and 5 kept
#   older-than: 90d
#   keep: 5
```

It runs with the daily update, and when you next use nami. In `system.nami.yaml` it's for the computer's changes. When the disk gets full (less than 10% or 5 GB free), old changes go early, whatever their age. `history: 10` keeps only the newest 10 changes, after every apply.

Removing an app says what it left behind:

```text
✓ Removed brave 1.80 · from your user.nami.yaml
  Undo with nami undo
  450 MB can be freed now with nami gc --old · or it goes by itself after 30 days
```

`nami gc` frees space when you ask:

```sh
nami gc --keep 5            # keep the newest 5
nami gc --older-than 30d    # keep the last 30 days
nami gc --old               # keep only the current change
nami gc --now               # what cleanup: keeps: the newest 3 and the current one
nami gc                     # keep every change, remove only what none uses
nami gc --dry-run --old     # say what would go, and how much it frees
```

```text
✓ Freed 2.4 GB · 327 packages no longer used · changes 1, 2 and 3 removed
```

These act on the computer's changes. Add `--user` for your own, without an administrator. `nami storage` shows what each part of nami takes and what cleaning up now frees. The nami app has the same in **Apps › Installed › Storage**.

## Get the same apps on another computer

`nami apply` writes `nami.lock` next to your file: `~/.config/nami/nami.lock` for yours, `/etc/nami/nami.lock` for the computer's. It records the exact build of each package and the catalog it came from. Commit it with your file.

```sh
nami apply --locked     # install exactly what the lock says, or fail
```

Use `--locked` in CI, or on a second computer that must match. To keep a copy of what comes from outside nixpkgs, see [Your exact setup, later](keep.md).

## Upgrade

A newer catalog changes nothing until you ask.

```sh
nami update --refresh     # get the newest catalog
nami upgrade --dry-run    # see what would move
nami upgrade              # move, and rewrite the lock
```

```json file="~/.config/nami/nami.lock" diff
  "catalog": {
    "channel": "nixos-unstable",
-   "release": "55bfb4d7437b",
+   "release": "8c1e2f90aa3d",
  …
  "packages": {
    "firefox": {
-     "name": "firefox-150.0.2",
+     "name": "firefox-151.0",
  …
```

A name alone moves to the newest version, `firefox: 150` to the newest 150.x, and `python3: 3.12.4` stays put. `nami apply --upgrade` does the same while it applies. If you don't like the result, `nami undo`.

## Find edits made outside nami

`nami status` says when your file has edits you haven't applied, and when someone changed an `/etc` file of nami's by hand.

```sh
nami status
```

```text
ada · only you
  ✓ Change 13 is in use · 22 apps
  ✓ Catalog · 98,213 packages · updated 2 days ago
  ⚠ user.nami.yaml has changes not applied yet · nami apply
```

nami never throws away a hand edit. When an apply puts its own copy of an `/etc` file back, the edited one is kept as `<file>.nami-backup`.

## Bring in programs installed outside nami

A program installed with `apt install`, `pip install --user`, `pipx`, `uv tool`, `npm install -g`, `cargo install` or, on a Mac, `brew install` isn't in your file, so another computer set up from the file won't have it. `nami status` says when there are some:

```text
  ○ 3 programs from outside nami: htop (apt), ruff (pip) and prettier (npm) · nami adopt
```

`nami adopt` installs each with nami from the matching source and lists it in your user.nami.yaml, as `nami install` does:

```sh
nami adopt
```

```text
From outside nami
  htop 3.3.0-4build2 · apt → htop
  ruff 0.17.8 · pip → pypi:ruff
  prettier 3.4.2 · npm → npm:prettier
✓ Installed htop 3.5.3, pypi:ruff and npm:prettier · in your user.nami.yaml · 240 MB more on disk
  Undo with nami undo
The copies from outside are still there. To remove them:
  sudo apt remove htop
  pip uninstall ruff
  npm uninstall -g prettier
```

`nami adopt htop` brings in only that one, and `nami undo` takes the change back. With `sudo`, they go into the system's system.nami.yaml. Of apt's packages, nami counts those you asked for by name, not the system as it was installed or what they pulled in. A program nami's sources don't have is said and left as it is.
