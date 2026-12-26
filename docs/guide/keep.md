---
title: "Reproducible setups"
description: "Pinned versions in nami.lock, and local copies of downloads from outside nixpkgs, to install the same versions again after their sources are gone."
---

nami.lock records the exact version of everything your file installs. Packages from nixpkgs remain available: cache.nixos.org keeps their builds, and their sources are fetched by hash. Everything else depends on a host still serving a file: a Flathub app at one commit, a GitHub release's file, a cask's download. `keep` stores a copy of each in a folder you choose.

## Pins in nami.lock

| Source | Pinned to |
|---|---|
| nixpkgs | The catalog's release, and each package's store paths |
| Community packages and `github:` | A commit |
| The AUR (`aur:`) | A commit; each source and Arch package by its sha256 |
| PyPI, npm, crates.io, Go, RubyGems, NuGet, Hackage, LuaRocks (`pypi:`, `npm:`, `crates:`, `go:`, `gem:`, `dotnet:`, `hackage:`, `luarocks:`) | A version; each wheel, tarball, crate, module, gem, package, .cabal revision and rock by its sha256 |
| `version latest` | A release, and its file's sha256 |
| Flathub | The commits of the app, its runtime and their extensions |
| Homebrew casks | A version, and its download's sha256 |
| Homebrew formulae | A version; each bottle, including dependencies, by its address and sha256 |
| Mac App Store apps | The app's id (for a name, the resolved id), and the version installed |
| A package's downloads | Each file's address and sha256 |
| Installed .deb, .rpm and AppImage files | Each file's sha256 |

| Command | Effect on pins |
|---|---|
| `nami apply` | Installs the pinned versions, Flathub apps included. |
| `nami upgrade`, `nami apply --upgrade` | Move pins to the newest versions and update nami.lock. |
| `nami upgrade --flathub` | The daily Flathub update. Records the new commits. |
| `nami undo` | Restores Flathub apps to the commits nami.lock had then, from the keep when it has them, otherwise from Flathub. |

A Flathub app's extensions are graphics drivers (`org.freedesktop.Platform.GL.default`), codecs and translations. nami.lock records each one's commit; nami restores and keeps them with the app.

Installed .deb, .rpm and AppImage files are recorded only in nami.lock, by sha256, not in user.nami. `nami apply --locked` installs missing ones again, from the original file if it is still in place, otherwise from the keep. A plain `nami apply` does not touch them. `nami remove` also removes the entry from nami.lock.

## Set the keep folder

```nami file="~/.config/nami/user.nami"
from flathub import org.gnome.Calculator as calculator

user ada {
	keep /mnt/backup/nami
	packages {
		calculator
	}
}
```

Use a folder on another disk or a network share: a copy on the same disk is lost with that disk. Each file is named by its sha256, and `index.json` beside them describes each one. Without `keep`, nothing is kept.

`nami keep` creates the folder the first time. An apply never creates it, so a disconnected backup disk does not cause copies to fill the computer's own disk.

## Fill the keep

```sh
nami keep
```

```text
✓ 4 things added to /mnt/backup/nami; 0 there already
```

After that, each apply and install adds its downloads from outside nixpkgs.

## List missing copies

```sh
nami keep --check
```

```text
Not in /mnt/backup/nami:
  flathub:org.gnome.Calculator: app/org.gnome.Calculator/x86_64/stable at 6c1d0b7e2f4a
3 of 4 kept · nami keep adds them
```

The exit code is 1 when something is not kept.

## Restore a setup

```sh
nami apply --locked
```

nami fetches each file from the keep before its original source. Before changing anything, it checks that every item is available: on the computer, in the keep, or at its source. If any is not, it lists them and changes nothing:

```text
  flathub:org.gnome.Calculator: app/org.gnome.Calculator/x86_64/stable at 6c1d0b7e2f4a: not in your keep (/mnt/backup/nami), and flathub doesn't have that commit, or can't be reached
error: /home/ada/.config/nami/user.nami can't be set up exactly as nami.lock has it: 1 thing can't be had, so nothing was changed
```

Items from outside nixpkgs need no network when the keep has them all. Packages from nixpkgs come from cache.nixos.org, or from a binary cache of your own ([Share builds](share-builds.md)).

A Flathub app restored from the keep remains a Flathub app: `nami upgrade` updates it from Flathub.

## Serve the keep

The folder is plain files, so any web host can serve it. With an address, nami reads from it:

```nami file="~/.config/nami/user.nami"
user ada {
	keep https://files.example.org/nami
}
```

An address is read-only. `nami keep --to ~/keep-upload` fills a folder to upload.

## Exceptions

- NVIDIA's graphics extensions for Flathub apps (`org.freedesktop.Platform.GL.nvidia-550-54-14`, and `GL32`). Each must match the computer's NVIDIA driver. nami.lock records them, but nami does not restore or keep them. Flatpak installs the one that matches the driver.
- A cask without a checksum. It is downloaded from its website.
- Mac App Store apps. The App Store installs only an app's current version.
