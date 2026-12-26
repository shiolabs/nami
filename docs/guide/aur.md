---
title: "Packages from the AUR"
description: "Install a package from the Arch User Repository: nami builds its PKGBUILD in its sandbox with nixpkgs' libraries, or on Arch Linux with Arch's, pinned to one commit."
---

> Of the 275 most used AUR packages nami tested on 2026-12-13, 218 build with nixpkgs' libraries and 19 more on Arch Linux with Arch's. 38 don't build: [which ones](#which-ones-build).

## Install one

The Arch User Repository (AUR) has build scripts (PKGBUILDs) for programs that distributions don't package. nami builds them on x86_64 Linux, on any distribution.

```sh
nami info aur:tmatrix
nami install aur:tmatrix
```

```text
tmatrix 1.4-1 · AUR package, maintained by WSDMatty · 4 votes
cmatrix-like replica of the digital rain from The Matrix
Built here from its PKGBUILD at commit 91930db, not reviewed by nami.
Effects
  runs its PKGBUILD's prepare(), build(), package() in nami's build sandbox: no network, no files outside its build
  fetches https://github.com/M4444/TMatrix/archive/v1.4.tar.gz (checked against the PKGBUILD's checksum)
  needs ncurses (nixpkgs' packages first; Arch's or the AUR's where nixpkgs has none)
  builds with cmake
  if nixpkgs' libraries don't build it: builds it with makepkg on Arch Linux (from its archive), from the same sources and with no network, with Arch's packages as its libraries, which go in with it
  source https://aur.archlinux.org/packages/tmatrix @ 91930db, not reviewed by nami
Goes into user.nami
Build and install tmatrix from the AUR? [y/N]
```

Anyone can upload a PKGBUILD, and nobody reviews them, so nami asks first. The answer is No unless you type yes. Without a terminal, nami installs nothing and prints the `nami install --yes aur:tmatrix#approved=<commit>` that installs the commit you were shown. `--yes` needs that commit: `nami install --yes aur:tmatrix` alone shows the same and installs nothing, unless your file already has tmatrix at a commit in nami.lock.

The question also lists each AUR package it needs and each git source, at their commits: a yes covers those commits and no others. A build that needs anything else asks again, or without a terminal stops and prints the command. `nami info` shows the same, without the question. In nami's app, Install shows the same and installs the commits it showed. `nami search <word> --source aur` finds packages.

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import ripgrep
+ from aur import tmatrix

  user ada {
  	packages {
  		ripgrep
+ 		tmatrix
  	}
  }
```

## How it's built

- **One commit.** The package's AUR repo is fetched with git, which checks its files are that commit's, and the commit must be on the repo's master. nami.lock keeps the commit, what was said yes to with it, and the address and sha256 of every file the build used.
- **Sources checked.** Each source is fetched before the build and checked against every checksum the PKGBUILD gives (`sha256sums`, `b2sums`, `sha512sums`, also `md5sums` and `sha1sums`). A source without a sha256, sha512 or b2 sum is held to the sha256 nami.lock recorded at its first fetch; one over plain `http://` is first fetched over `https://`. `ftp://` and `rsync://` sources aren't downloaded.
- **Git sources pinned.** A `git+` source follows a branch or a tag. nami pins the commit the question names. Its git submodules are fetched at the commits it pins, so `git submodule update` in `prepare()` works offline. `svn+`, `hg+` and other sources aren't built.
- **Downloads fetched first.** Rust crates (by each Cargo.lock), Go modules (by go.sum) and npm packages (by package-lock.json) are fetched before the build and checked against their lock file's hashes. Zig packages (by build.zig.zon) are held to the sha256 of their first fetch.
- **No network in the build.** `prepare()` and `build()` run in the sandbox, then `package()` runs under fakeroot. `check()` doesn't run. A build is stopped after 3 hours (`NAMI_BUILD_TIMEOUT=6h` gives it longer). A build that downloads anything else, such as Yarn or pnpm packages or an Electron, fails.
- **nixpkgs' libraries first.** Arch's dependency names are matched to nixpkgs' packages, so the program uses the same libraries, GPU driver and theme as the rest of your computer. base-devel's libraries (zlib, openssl, curl, ncurses and others) are always there, with their headers.
- **Arch's package where nixpkgs has none**, such as `libcurl-gnutls`, or where nixpkgs' version isn't one it asks for (`foo>=2.0`): the exact version from archive.archlinux.org, its signature checked against the Arch Linux keyring as pacman trusts it (a master key, or a packager key three master keys certify), its sha256 kept in nami.lock. A dependency from the AUR is built first, the same way, at the commit the question names.
- **Every library found.** Before anything is installed, every library its programs load as they start must be found. If one isn't, nothing is installed and nami names it. A library only a plugin needs, such as a JNI bridge's `libjvm.so`, is named and left out: that plugin won't load.
- **Libraries opened as it runs.** Programs and libraries that open others by name as they run (Wayland, EGL, Vulkan, libnotify, PulseAudio) find them in the packages it depends on. An optional dependency (`optdepends`) is added when its files name one of its libraries, such as `libxkbcommon-x11`. Arch's packages pulled in for it get the same.

## Built on Arch Linux

When nixpkgs' libraries don't build a package, nami builds it with makepkg on Arch Linux instead, and says why:

```text
aur:rstudio-desktop-bin: nixpkgs' libraries didn't build it: aur:rstudio-desktop-bin needs libR.so (needed by lib/rstudio/resources/app/bin/rsession), which neither nixpkgs nor Arch's packages have
aur:rstudio-desktop-bin: built with makepkg on Arch Linux (archive of 2026-12-10), with 120 of Arch's packages as its libraries: 1407 MB
```

- **Arch Linux of one day.** Arch's bootstrap system, its signature checked, and packages from the Arch Linux Archive's repos of that day. nami.lock keeps the day, and each Arch package's address and sha256.
- **makepkg's build.** pacman installs base-devel and the package's depends and makedepends, in a user namespace. A dependency from the AUR goes in without its `.install` script and pacman hooks. makepkg gets the sources nami fetched, the same ones and held to the same checksums, and runs every function of the PKGBUILD with no network. A PKGBUILD whose sources differ from its `.SRCINFO` isn't built.
- **Libraries of its own.** It's installed with the libraries of the Arch packages it depends on, all the way down, so it takes more room. They never mix with nixpkgs' or your computer's.

## What's left out

- **`.install` scripts.** pacman runs them to change the system: users, services, caches. nami doesn't, and the question names each one's functions. A package that needs its script to have run may need you to do that step yourself.
- **pacman hooks** (`/usr/share/libalpm/hooks`).
- **Arch's 32-bit `lib32-` packages**, and Linux kernels.

## Keep it

With `keep`, the AUR commit, each source, each Arch package and Arch's bootstrap system are kept by their sha256. `nami apply --locked` then builds the package again from the same files, offline, after the AUR, Arch's archive or the source's site have moved on. If anything else is needed, it stops and says what. A build that writes the date into a file can differ in that file. See [Your exact setup, later](keep.md).

## Which ones build

nami's test builds the AUR's most used packages each week. The last one, on 2026-12-13, reached 275 of them. Of the 38 that didn't build, 8 are `lib32-` packages and 3 are kernels, 22 don't build with makepkg on Arch Linux either, 2 took too long, and 3 failed for other reasons.

`nami search`, `nami info` and the question before an install say what the last test found: "builds with nami", "built on Arch Linux, with Arch's libraries", or "known not to build with nami" and why.

```text
  aur:zen-browser  1.26b-1  Firefox-based web browser built from upstream release source snapshot  aur · known not to build with nami: takes too long to build
```

You can still install one: the package may have changed since. If its build fails, nami says why and installs nothing.

## Update it

`nami upgrade`, or `nami apply --upgrade`, shows the newest commits (the package's, each AUR package it needs, each git source's), how many commits and by whom, and a new maintainer, and asks before it builds them. Without a terminal it leaves the package at nami.lock's commits and prints the `nami install --yes` that builds the new ones. `nami upgrade --dry-run` lists a package whose version in the AUR is another than the one built here; in nami's app, its Update asks the same question. A plain `nami apply` stays on the commits nami.lock has.

AUR packages are for x86_64 Linux. On other computers nami says so and installs nothing.
