---
title: "Your exact setup, later"
description: "Keep a copy of everything you have from outside nixpkgs, so nami can set up the same versions again after their websites have moved on."
---

nami.lock records the exact version of everything your file installs. Packages from nixpkgs can always be had again from that record: cache.nixos.org keeps their builds, and their sources are fetched by hash. Everything else depends on someone still hosting a file: a Flathub app at one commit, a GitHub release's file, a cask's download. `keep:` keeps a copy of each in a folder you choose.

## What nami.lock pins

| From | Pinned to |
|---|---|
| nixpkgs | The catalog's release, and each package's store paths |
| Community packages and `github:` | A commit |
| The AUR (`aur:`) | A commit; each source and Arch package by its sha256 |
| PyPI, npm, crates.io, Go, RubyGems, NuGet, Hackage, LuaRocks (`pypi:`, `npm:`, `crates:`, `go:`, `gem:`, `dotnet:`, `hackage:`, `luarocks:`) | A version; each wheel, tarball, crate, module, gem, package, .cabal revision and rock by its sha256 |
| `version: latest` | A release, and its file's sha256 |
| Flathub | The app's commit, its runtime's, and their extensions' |
| Homebrew casks (Mac) | A version, and its download's sha256 |
| A package's downloads | Each file's address and sha256 |
| The .deb, .rpm and AppImage files you install | Each file's sha256 |

A plain `nami apply` keeps everything where nami.lock has it, Flathub apps too. `nami upgrade` and `nami apply --upgrade` move them to the newest and update nami.lock. The daily Flathub update, `nami upgrade --flathub`, records the new commits too.

`nami undo` and `nami rollback` put Flathub apps back at the commits nami.lock had then, from the keep when it has them, else from Flathub.

### Flathub extensions

A Flathub app's extensions come with it: graphics drivers (`org.freedesktop.Platform.GL.default`), codecs and translations. nami.lock records each one's commit, and nami puts them back at those commits and keeps them, like the app.

NVIDIA's graphics extensions (`org.freedesktop.Platform.GL.nvidia-550-54-14`, and `GL32`) are the exception. Each one must match the NVIDIA driver the computer runs, so a copy from another computer, or from before a driver update, would stop the app's graphics working. nami.lock records them, but nami doesn't put them back or keep them. Flatpak installs the one that matches when it installs the runtime.

### Downloads you install

When you install a .deb, .rpm or AppImage, your nami.lock records it by the file's sha256, and the keep keeps a copy of the file. `nami apply --locked` installs any that are missing again, from the file if it's still where it was, else from the keep. A plain `nami apply` doesn't touch them.

They aren't listed in your user.nami.yaml. The file says what you want, by names that mean the same on any computer. A download is a file only you have: listed, it would be a sha256, or a path to a file in Downloads that may be gone. nami.lock already records exact versions, so they go there. Remove one with `nami remove`, and it leaves nami.lock too.

## Choose where copies go

```yaml file="~/.config/nami/user.nami.yaml"
keep: /mnt/backup/nami
packages:
  - flathub:org.gnome.Calculator
```

Use a folder on another disk or a network share. Each file is named by its sha256, and `index.json` beside them says what each one is. Unset, nothing is kept: a copy on the same disk doesn't outlive that disk, and a Flatpak runtime alone is often over a gigabyte.

An apply never makes the folder, so a backup disk that isn't plugged in doesn't fill up your own disk instead. `nami keep` makes it the first time.

## Fill it

```sh
nami keep
```

```text
✓ 4 things added to /mnt/backup/nami; 0 there already
```

From then on, each apply and install adds what it downloads from outside nixpkgs, Flathub extensions too. The .deb, .rpm and AppImage files you install are kept too.

## See what isn't kept

```sh
nami keep --check
```

```text
Not in /mnt/backup/nami:
  flathub:org.gnome.Calculator: app/org.gnome.Calculator/x86_64/stable at 6c1d0b7e2f4a
3 of 4 kept · nami keep adds them
```

It exits with 1 when something isn't kept, for scripts.

## Set it up again

```sh
nami apply --locked
```

Each file comes from the keep before its website. Before it changes anything, nami checks that it can get every item: from this computer, from the keep, or from where it came from. If it can't get one, it lists each one and changes nothing:

```text
  flathub:org.gnome.Calculator: app/org.gnome.Calculator/x86_64/stable at 6c1d0b7e2f4a: not in your keep (/mnt/backup/nami), and flathub doesn't have that commit, or can't be reached
error: /home/ada/.config/nami/user.nami.yaml can't be set up exactly as nami.lock has it: 1 thing can't be had, so nothing was changed
```

When the keep has everything from outside nixpkgs, those items need no network. Packages from nixpkgs come from cache.nixos.org, or from a binary cache of your own ([Share builds](share-builds.md)).

A Flathub app set up from the keep is still Flathub's: `nami upgrade` updates it from Flathub, as before.

## Serve it

The folder is plain files, so any web host can serve it. Name the address, and nami reads from it:

```yaml file="~/.config/nami/user.nami.yaml"
keep: https://files.example.org/nami
```

nami only reads from an address. To fill a folder to upload, use `nami keep --to ~/keep-upload`.

## What isn't kept

- NVIDIA's graphics extensions for Flathub apps. Flatpak gets the one that matches your driver from Flathub.
- A cask without a checksum. It comes from its website.
