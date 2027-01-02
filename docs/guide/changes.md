# Generations and rollback

## Apply

`nami apply` builds the complete new setup beside the current one, then switches to it atomically. Each apply creates a numbered generation (`change` in nami's output).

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
✓ Applied your user.nami in 12 s · change 13 · 58 MB more on disk
  Undo with nami undo
```

A generation contains packages, dotfiles, desktop settings, services, `/etc` files and the nami file it was built from. If the file has an error, nothing changes. A package that cannot be found is left out and named in the output.

## Dry run

`--dry-run` prints the difference without applying it.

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

It downloads the required packages, so the following apply does not download them again.

## History

`nami history` lists every generation, newest first, with its package changes. `●` marks the current one.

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

## Rollback

`nami undo` restores the previous generation, the nami file and its `nami.lock`. The next `nami apply` therefore does not repeat the undone change.

```sh
nami undo
```

```text
Apps
  − ripgrep 15.2.0
✓ Back at change 12 · your user.nami and nami.lock restored
  Go forward again with nami undo 13
```

The previous generation is the one the current generation was created from. After an undo, an install and a second undo, the setup is the one from before the install: the generation undone first is not restored. `nami undo 11` switches to any generation, older or newer.

Undo does not change files in `home/` or files linked with `source`. Keep those in git. With [Sync](sync.md#undo-a-sync), `nami sync undo` reverts what a sync changed in `home/`.

### Automatic rollback

After an apply, nami monitors the services it started or restarted for a few seconds, including those that `restarts` names for a changed file. If one fails or keeps restarting, nami offers a rollback:

```text
✗ web.service failed after change 13 · its log: journalctl -u web.service
Go back to change 12? [Y/n]
```

When no prompt is possible (a script, `--json`, the daily update, an agent), nami rolls back automatically and the command fails with the reason `went_back`. The nami file is unchanged: fix it and apply again. `nami apply --keep` keeps the generation despite the failure.

- A change to `system.nami` that leaves the computer without a network is rolled back in the same way.
- A service that had already failed before the apply is ignored.
- systemd is required. Services on macOS are not monitored.


## Garbage collection

Old generations keep their packages in the store, so `nami undo` needs no download. A generation is deleted when it is 30 days old, with the packages no other generation uses. The current generation and the 3 newest are always kept. `cleanup` configures this:

`~/.config/nami/user.nami`

```hcl
user ada {
  cleanup 7d  // after a week
  // cleanup off  // never by themselves
  // cleanup {  // both: older than 90 days, and 5 kept
  // 	older-than 90d
  // 	keep 5
  // }
}
```

Cleanup runs with the daily update and when you next use nami. In `system.nami`, `cleanup` applies to the system's generations. When free disk space is below 10% or 5 GB, old generations are deleted regardless of age. `history 10` keeps only the newest 10 generations, after every apply.

Removing an app prints the space it still uses:

```text
✓ Removed brave 1.80 · from your user.nami
  Undo with nami undo
  450 MB can be freed now with nami gc --old · or it goes by itself after 30 days
```

`nami gc` deletes generations and unused packages on demand:

```sh
nami gc --keep 5            # keep the newest 5
nami gc --older-than 30d    # keep the last 30 days
nami gc --old               # keep only the current change
nami gc --now               # what cleanup keeps: the newest 3 and the current one
nami gc                     # keep every change, remove only what none uses
nami gc --dry-run --old     # say what would go, and how much it frees
```

```text
✓ Freed 2.4 GB · 327 packages no longer used · changes 1, 2 and 3 removed
```

These commands act on the system's generations. `--user` selects your own and needs no administrator. `nami storage` prints the disk usage of each part of nami and what a cleanup would free. In the nami app, this is **Apps › Installed › Storage**.

## Lock file

`nami apply` writes `nami.lock` next to the nami file: `~/.config/nami/nami.lock` for `user.nami`, `/etc/nami/nami.lock` for `system.nami`. It records the exact build of each package and the catalog it came from. Commit it with the file.

```sh
nami apply --locked     # install exactly what the lock says, or fail
```

Use `--locked` in CI, or on a second computer that must match. To archive packages from outside nixpkgs, see [Reproducible setups](keep.md).

## Upgrade

A newer catalog does not change installed packages. `nami upgrade` does. It checks for a newer catalog first, as `nami install` and `nami apply` do.

```sh
nami upgrade --dry-run    # see what would move
nami upgrade              # move, and rewrite the lock
```

`~/.config/nami/nami.lock`

```diff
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

| Entry | Upgrades to |
|---|---|
| `firefox` | The newest version. |
| `firefox 150` | The newest 150.x. |
| `python3 3.12.4` | Nothing: the version is fixed. |

`nami apply --upgrade` upgrades and applies in one step. `nami undo` reverts an upgrade.

When a package's new version cannot be built or downloaded, an upgrade keeps the installed version, prints the reason and upgrades the rest. The next upgrade tries again. This does not apply to:

- `nami install`, `nami apply` without `--upgrade` and `nami apply --locked`, which fail
- a package with no installed version, which makes the upgrade fail
- the kernel modules, firmware and graphics drivers of a namiOS system, which make the update fail

On namiOS, an update of the system keeps a system package in the same way.

## Drift detection

`nami status` reports unapplied edits to the nami file and managed `/etc` files that were edited by hand.

```sh
nami status
```

```text
ada · only you
  ✓ Change 13 is in use · 22 apps
  ✓ Catalog · 147,997 packages · updated 2 days ago
  ⚠ user.nami has changes not applied yet · nami apply
```

When an apply restores a managed `/etc` file, it keeps the edited version as `<file>.nami-backup`.

## Adopt programs installed outside nami

A program installed with `apt install`, `pip install --user`, `pipx`, `uv tool`, `npm install -g`, `cargo install` or, on macOS, `brew install` is not in the nami file, so applying the file on another computer does not install it. `nami status` lists such programs:

```text
  ○ 3 programs from outside nami: htop (apt), ruff (pip) and prettier (npm) · nami adopt
```

`nami adopt` installs each one from the matching source and lists it in `user.nami`:

```sh
nami adopt
```

```text
From outside nami
  htop 3.3.0-4build2 · apt → htop
  ruff 0.17.8 · pip → pypi:ruff
  prettier 3.4.2 · npm → npm:prettier
✓ Installed htop 3.5.3, pypi:ruff and npm:prettier · in your user.nami · 240 MB more on disk
  Undo with nami undo
The copies from outside are still there. To remove them:
  sudo apt remove htop
  pip uninstall ruff
  npm uninstall -g prettier
```

`nami adopt htop` adopts one program. `nami undo` reverts the adoption. As root, programs are added to `system.nami`. For apt, only packages you installed by name count, not preinstalled packages or dependencies. Programs that no source has are listed and not changed.
