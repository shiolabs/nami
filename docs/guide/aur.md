---
title: "Packages from the AUR"
description: "Packages from the Arch User Repository: sandboxed PKGBUILD builds with nixpkgs' or Arch's libraries, pinned to a commit."
---

> Of the 275 most used AUR packages nami tested on 2026-12-13, 218 build with nixpkgs' libraries and 19 more on Arch Linux with Arch's. 38 do not build: [test results](#test-results).

## Install a package

The Arch User Repository (AUR) has build scripts (PKGBUILDs) for programs that distributions do not package. nami builds them on x86_64 Linux, on any distribution.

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

Anyone can upload a PKGBUILD, and nobody reviews them, so nami asks first. The default answer is No. Without a terminal, nami installs nothing and prints the `nami install --yes aur:tmatrix#approved=<commit>` that installs the commit it showed. `--yes` requires that commit: `nami install --yes aur:tmatrix` alone shows the same and installs nothing, unless your file already has tmatrix at a commit in nami.lock.

The question also lists each AUR dependency and each git source, with their commits. A yes covers those commits only. A build that needs anything else asks again; without a terminal, it stops and prints the command.

`nami info` shows the same without the question. In the nami app, Install shows the same and installs the commits it showed. `nami search <word> --source aur` finds packages.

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

## Build process

- **Pinned commit.** nami fetches the package's AUR repo with git, which verifies that the files belong to the commit. The commit must be on the repo's master. nami.lock records the commit, what was approved with it, and the address and sha256 of every file the build used.
- **Source checksums.** Each source is fetched before the build and checked against every checksum in the PKGBUILD (`sha256sums`, `b2sums`, `sha512sums`, also `md5sums` and `sha1sums`). A source without a sha256, sha512 or b2 sum must match the sha256 nami.lock recorded at its first fetch. A plain `http://` source is first fetched over `https://`. `ftp://` and `rsync://` sources are not downloaded.
- **Git sources.** A `git+` source follows a branch or a tag. nami pins the commit the question names. Submodules are fetched at the commits it pins, so `git submodule update` in `prepare()` works offline. `svn+`, `hg+` and other sources are not built.
- **Language dependencies.** Rust crates (by each Cargo.lock), Go modules (by go.sum) and npm packages (by package-lock.json) are fetched before the build and checked against their lock file's hashes. Zig packages (by build.zig.zon) must match the sha256 of their first fetch.
- **Sandbox.** `prepare()` and `build()` run in the sandbox without network, then `package()` runs under fakeroot. `check()` does not run. A build is stopped after 3 hours; `NAMI_BUILD_TIMEOUT=6h` extends the limit. A build that downloads anything else, such as Yarn or pnpm packages or an Electron, fails.
- **nixpkgs' libraries.** Arch's dependency names are matched to nixpkgs' packages, so the program uses the same libraries, GPU driver and theme as the rest of the computer. base-devel's libraries (zlib, openssl, curl, ncurses and others) are always available, with their headers.
- **Arch's packages** are used where nixpkgs has none, such as `libcurl-gnutls`, or where nixpkgs' version does not satisfy the constraint (`foo>=2.0`). nami takes the exact version from archive.archlinux.org and checks its signature against the Arch Linux keyring with pacman's trust rules (a master key, or a packager key three master keys certify). nami.lock records its sha256. A dependency from the AUR is built first, the same way, at the commit the question names.
- **Startup libraries.** Before anything is installed, every library the programs load at startup must be found. If one is missing, nothing is installed and nami names it. A library only a plugin needs, such as a JNI bridge's `libjvm.so`, is named and left out: that plugin does not load.
- **Runtime libraries.** Programs and libraries that open others by name at runtime (Wayland, EGL, Vulkan, libnotify, PulseAudio) find them in the package's dependencies. An optional dependency (`optdepends`) is added when the package's files name one of its libraries, such as `libxkbcommon-x11`. This also applies to Arch's packages installed as dependencies.

## Builds on Arch Linux

When a package does not build with nixpkgs' libraries, nami builds it with makepkg on Arch Linux instead, and prints the reason:

```text
aur:rstudio-desktop-bin: nixpkgs' libraries didn't build it: aur:rstudio-desktop-bin needs libR.so (needed by lib/rstudio/resources/app/bin/rsession), which neither nixpkgs nor Arch's packages have
aur:rstudio-desktop-bin: built with makepkg on Arch Linux (archive of 2026-12-10), with 120 of Arch's packages as its libraries: 1407 MB
```

- **Fixed date.** nami uses Arch's bootstrap system, with its signature checked, and packages from the Arch Linux Archive's repos of one day. nami.lock records the day, and each Arch package's address and sha256.
- **makepkg.** pacman installs base-devel and the package's depends and makedepends, in a user namespace. A dependency from the AUR is installed without its `.install` script and pacman hooks. makepkg gets the sources nami fetched, checked against the same checksums, and runs every function of the PKGBUILD without network. A PKGBUILD whose sources differ from its `.SRCINFO` is not built.
- **Separate libraries.** The package is installed with the closure of the Arch packages it depends on, which takes more disk space. They never mix with nixpkgs' or the computer's libraries.

## Unsupported parts

- **`.install` scripts.** pacman runs them to change the system: users, services, caches. nami does not, and the question names each one's functions. A package that depends on its script may need that step done by hand.
- **pacman hooks** (`/usr/share/libalpm/hooks`).
- **Arch's 32-bit `lib32-` packages** and Linux kernels.

## Offline copies

With `keep`, the AUR commit, each source, each Arch package and Arch's bootstrap system are kept by their sha256. `nami apply --locked` then rebuilds the package offline from the same files, after the AUR, Arch's archive or the source's site have changed. If anything else is needed, it stops and names it. A build that writes the date into a file can differ in that file. See [Reproducible setups](keep.md).

## Test results

nami's test builds the AUR's most used packages each week. The last one, on 2026-12-13, covered 275 of them. Of the 38 that did not build:

| Packages | Reason |
|---|---|
| 8 | `lib32-` packages |
| 3 | Kernels |
| 22 | Do not build with makepkg on Arch Linux either |
| 2 | Took too long |
| 3 | Other reasons |

`nami search`, `nami info` and the question before an install show the last test's result: "builds with nami", "built on Arch Linux, with Arch's libraries", or "known not to build with nami" and the reason.

```text
  aur:zen-browser  1.26b-1  Firefox-based web browser built from upstream release source snapshot  aur · known not to build with nami: takes too long to build
```

Such a package can still be installed, since it may have changed after the test. If its build fails, nami prints the reason and installs nothing.

## Updates

`nami upgrade`, or `nami apply --upgrade`, shows the newest commits (of the package, each AUR dependency and each git source), how many commits and by whom, and a new maintainer. It asks before building them. Without a terminal, it leaves the package at nami.lock's commits and prints the `nami install --yes` that builds the new ones.

`nami upgrade --dry-run` lists a package whose version in the AUR differs from the one built here. In the nami app, Update asks the same question. A plain `nami apply` uses the commits in nami.lock.

AUR packages are for x86_64 Linux. On other computers, nami prints an error and installs nothing.
