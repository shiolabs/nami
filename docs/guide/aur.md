---
title: "Packages from the AUR"
description: "Install a package from the Arch User Repository: nami builds its PKGBUILD in its sandbox with nixpkgs' libraries, or on Arch Linux with Arch's, pinned to one commit."
---

> nami builds AUR packages against nixpkgs' libraries. Of the 275 most used AUR packages nami tested on 2026-12-13, 218 build that way and 19 more are built on Arch Linux with Arch's libraries. 38 don't build: [which ones](#which-ones-build).

## Install one

The Arch User Repository (AUR) has build scripts, PKGBUILDs, for programs no distribution packages. nami builds them on x86_64 Linux, on any distribution.

```sh
nami search tmatrix --source aur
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
  if nixpkgs' libraries don't build it: builds it with makepkg on Arch Linux (from its archive), with Arch's packages as its libraries, which go in with it
  source https://aur.archlinux.org/packages/tmatrix @ 91930db, not reviewed by nami
Goes into user.nami.yaml
Build and install tmatrix from the AUR? [y/N]
```

Anyone can upload a PKGBUILD, and nobody reviews them, so nami asks first and the answer is No unless you say yes. Without a terminal it installs nothing and prints the `nami install --yes aur:tmatrix#approved=<commit>` that installs the commit you were shown. `nami info aur:tmatrix` shows the same without installing.

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
    - ripgrep
+   - aur:tmatrix
```

## How it's built

- **Pinned.** The package's AUR repo at one commit. nami.lock keeps the commit, and the address and sha256 of every file the build used.
- **Sources by checksum.** nami fetches each source before the build and checks it against the PKGBUILD's `sha256sums`, `b2sums` or `sha512sums`. A source without one is held to the sha256 recorded in nami.lock at its first fetch.
- **Git sources at one commit.** A `git+` source, as most `-git` packages have, follows a branch or a tag. nami looks it up once, when the package is first installed, and pins that commit in nami.lock; the question before the install names it. Later builds use the same commit until `nami upgrade`. nami fetches the repo with git and checks that it has the commit, then builds from a checkout of it, as makepkg does. Its git submodules are fetched the same way, at the commits it pins them to, so `git submodule update` in `prepare()` works with no network. `svn+`, `hg+` and other sources still aren't built.
- **What the build would download, fetched first.** Rust's crates (by every Cargo.lock in its sources), Go's modules (by go.sum) and npm's packages (by package-lock.json) are fetched before the build, each checked against the hash its lock file has, and the build's tools read them from there. Zig's packages (by build.zig.zon, and theirs) are fetched the same way and held to the sha256 of their first fetch, and `zig build` finds them in its cache. This is how nixpkgs builds Rust, Go and Node.js programs too.
- **In the sandbox.** `prepare()` and `build()` run with no network, then `package()` runs under fakeroot. `check()` doesn't run. A build that downloads anything else during `build()`, such as Yarn or pnpm packages or an Electron, fails here.
- **Dependencies from nixpkgs first**, so the program uses the same libraries, GPU driver and theme as the rest of your computer. Arch's names are matched to nixpkgs' by name, by a table of the common ones, by what Arch's packages provide (`libegl` is in libglvnd), and by a library's file name. As in Arch's build root, base-devel's own libraries (zlib, openssl, curl, ncurses and others) are there with their headers, and so are the dependencies of each dependency.
- **Arch's own package where nixpkgs has none.** For example, `libcurl-gnutls`. nami takes the exact version from archive.archlinux.org and checks its signature against the Arch Linux keyring (`archlinux-keyring`, fetched over HTTPS from archive.archlinux.org). nami.lock then keeps its address and sha256, and later fetches are checked against those. Another AUR package as a dependency is built the same way first.
- **Every library checked.** Programs are patched to use the libraries found. Before anything is installed, every library its programs load as they start must be found. If one isn't, nothing is installed and nami names it. A library only a plugin or a module needs, such as a JNI bridge's `libjvm.so`, is named and left out: that part won't load. Files for other systems that packages carry along (Android's, musl's, Windows') aren't checked.
- **What it opens as it runs.** Many programs open libraries by name as they run rather than link them: Wayland, EGL, Vulkan, libnotify, PulseAudio. Its programs and its own libraries (Electron's `libGLESv2.so` opens `libEGL.so.1`) look for them in the packages it depends on, and in what those need when its files name the library. An optional dependency (`optdepends`) is added when it's a library its files name, such as `libxkbcommon-x11`. Arch's packages pulled in for it get the same.

## Built on Arch Linux, with Arch's libraries

When nixpkgs' libraries don't build a package (its build fails, a library it needs can't be found, or its build downloads as it goes), nami builds it with makepkg on Arch Linux instead, and says why:

```text
aur:android-sdk-build-tools: nixpkgs' libraries didn't build it: aur:android-sdk-build-tools needs libdl.so (needed by opt/android-sdk/build-tools/37.0.0/renderscript/lib/intermediates/x86_64/libc.so)
aur:android-sdk-build-tools: built with makepkg on Arch Linux (archive of 2026-12-09), with 22 of Arch's packages as its libraries: 187 MB
```

- **Arch Linux of one day.** Arch's bootstrap system (its signature checked against the Arch Linux keyring) and the packages pacman picks from the Arch Linux Archive's repos of that day. nami.lock keeps the day, and each Arch package's address and sha256.
- **As on Arch.** pacman, in a user namespace of its own, installs base-devel and the package's depends and makedepends. A dependency from the AUR is built the same way first. makepkg fetches the sources, checks them against the PKGBUILD's sums, and nami.lock keeps each one's sha256. Its prepare() runs with the network too, as on Arch, where many fetch what they build with (`go mod download`, `cargo fetch`). Then makepkg builds and packages it with no network.
- **Its own libraries.** What's installed is the package's files and the libraries of the Arch packages it depends on, all the way down, with its programs set to Arch's loader and those libraries. They never mix with nixpkgs' or your computer's, so it takes more room.
- **Kept.** `keep:` keeps the bootstrap, the Arch packages and the built package, so `nami apply --locked` lays it out again offline.

This is the fallback: each package built this way is one nixpkgs' libraries don't build yet. The weekly test counts both.

## What's left out

- **`.install` scripts.** pacman runs them while installing a package, to change the system: users, services, caches. nami doesn't run them, and the question says which functions each one has.
- **pacman hooks** (`/usr/share/libalpm/hooks`). They run on pacman's own changes.

A package that only works after its `.install` script runs may need you to do that step yourself.

## Keep it

AUR packages work with `keep:` like everything else from outside nixpkgs. The AUR snapshot, each source and each Arch package are kept by their sha256, so `nami apply --locked` builds the package again from the same commit and the same files after the AUR, Arch's archive or the source's website have moved on. If anything else would be needed, it stops and says what. A build that isn't reproducible bit for bit, such as one that writes the date into a file, can differ in those details. See [Your exact setup, later](keep.md).

## Which ones build

nami builds the AUR's 500 most used packages each week, and counts those built with nixpkgs' libraries and those built on Arch Linux apart. In the last test (2026-12-13, 275 packages), 218 built with nixpkgs' libraries, 19 on Arch Linux and 38 didn't build. Of those that didn't, 3 are Linux kernels and 8 are Arch's 32-bit `lib32-` packages, which nami leaves out on purpose; most of the others download during their build, which the sandbox doesn't allow, or don't build on Arch Linux either.

`nami search` and `nami info`, and the question before an install, say what came of it: "builds with nami", "built on Arch Linux, with Arch's libraries", or "known not to build with nami" and why, such as a library nami can't find or a build that downloads as it goes. You can still say yes: the AUR may have changed since. If the build fails, nami says why and nothing is installed.

```text
aur:baidunetdisk-bin  · aur · known not to build with nami: takes too long to build
```

## Update it

`nami upgrade`, or `nami apply --upgrade`, builds the AUR's newest commit, and the newest commit of each git source, and records them in nami.lock. A plain `nami apply` stays on the commit nami.lock has.

AUR packages are for x86_64 Linux. On other computers nami says so and installs nothing. Arch's 32-bit `lib32-` packages aren't built either.
