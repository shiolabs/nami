---
title: "Your own packages"
description: "Build a program the catalog doesn't have, or your own version of one it has, from a short package file, package.nami.yaml."
---

## Build a program from source

A package of your own is a package file, `package.nami.yaml`, in a folder of its own. nami builds it the way nixpkgs builds its packages, in a sandbox, and you don't need Nix.

```yaml file="packages/hello/package.nami.yaml"
name: hello
version: 2.12.1
source:
  url: https://ftp.gnu.org/gnu/hello/hello-2.12.1.tar.gz
  sha256: 8d99142afd92576f30b0cd7cb42a8dc6809998bc5d607d88761f512e26c7db20
```

```sh
nami build ./packages/hello
```

```text
built /nix/store/...-hello-2.12.1
```

hello uses `./configure && make && make install`, which the standard build already knows, so the package file needs nothing more. Building it again does nothing: the same file always gives the same result.

## Write a package file from a link

`nami package from-url` writes the package file for you, from a GitHub, GitLab or Codeberg repository (its latest release), a release's page, or any tarball or zip. It works for Rust, Go, Python and Node.js projects, and for projects built with Meson, CMake, `configure` or `make`.

```sh
nami package from-url https://github.com/sharkdp/hexyl
nami build ./hexyl
```

```text
hexyl 0.17.0: https://github.com/sharkdp/hexyl/archive/refs/tags/v0.17.0.tar.gz
a Rust project, built with Cargo; its crates come as its Cargo.lock pins them
✓ Wrote hexyl/package.nami.yaml
  Check it, then build it: nami build ./hexyl
```

The libraries a project needs are looked up in the catalog and written into the package file. The download's hash goes in `nami.lock` next to it, so there's none to write by hand. For source code you already have, `nami package new <folder>` does the same, and `nami package update ./hexyl` moves a package file to the project's newest release.

## Install your package

Install it by its folder. It's built if needed, then installed.

```sh
nami install ./packages/hello
```

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
    - ripgrep
+   - ./packages/hello
```

Any nami file can list the folder the same way. A plain `- hello` also finds `./packages/hello`, since nami looks in the nearest `packages/` folder before the catalog; `- nixpkgs:hello` is always the catalog's.

## Check a download's hash

Each download has a `sha256:`. A download that doesn't match stops the build and prints the hash it got.

```sh
sha256sum hello-2.12.1.tar.gz     # or put in any 64 hex digits and copy the real one from the error
```

A `path: ./src` source uses a folder next to the package file instead, and needs no hash.

## Add libraries and build tools

Libraries go in `deps`, and tools needed only for the build go in `build-deps`. Listing `cmake` or `meson` there makes the build use it.

```yaml file="packages/zcat-lite/package.nami.yaml"
name: zcat-lite
version: "0.1.0"           # quote a version YAML would read as a number
source:
  path: ./src
build-deps:
  - cmake
deps:
  - zlib
cmake-flags:
  - -DGREETING=nami
```

An entry can be a catalog name, one output of a package (`libgcc.lib`; `nami info` lists them), or another package's folder. Only what the result really uses is installed with it, so CMake doesn't come along.

## Change a build step

The standard build runs unpack, patch, configure, build, check, install and fixup. You replace a step only when it doesn't fit.

```yaml file="packages/greet/package.nami.yaml"
name: greet
version: "1.0"
source:
  path: ./src
patches:  # applied with patch -p1
  - ./fix-paths.patch
make-flags:
  - CC=cc
install: |                            # replaces the install step
  install -Dm755 greet $out/bin/greet
```

`configure-flags`, `meson-flags`, `build`, `check` and `build-env` work the same way; [Options](https://namios.dev/docs/reference/options) has each. `build-env` is only for the build; a program's environment when it runs goes in `env:` in a nami file.

## Package a prebuilt program

Many apps come only as a finished program that looks for its libraries in `/usr/lib`. `autoPatchelfHook` points it at the libraries in `deps` instead.

```yaml file="packages/bat-bin/package.nami.yaml"
name: bat-bin
version: 0.24.0
source:
  url: https://github.com/sharkdp/bat/releases/download/v0.24.0/bat-v0.24.0-x86_64-unknown-linux-gnu.tar.gz
  sha256: 0faf5d51b85bf81b92495dc93bf687d5c904adc9818b16f61ec2e7a4f925c77a
build-deps:
  - autoPatchelfHook
deps:  # for libgcc_s.so.1
  - libgcc.lib
install: |
  install -Dm755 bat $out/bin/bat
```

If a library is missing, the build names it (`could not satisfy dependency libfoo.so.1`). Find its package with `nami search` and add it to `deps`. The [vscode example](https://namios.dev/docs/reference/examples#packages-vscode) is a full one.

A finished program is made for one kind of processor. To package it for x86_64 and ARM computers both, give a download for each under `source:`. Each computer builds from its own, and one that isn't listed says so.

```yaml
source:
  x86_64-linux:
    url: https://github.com/sharkdp/bat/releases/download/v0.24.0/bat-v0.24.0-x86_64-unknown-linux-gnu.tar.gz
    sha256: 0faf5d51b85bf81b92495dc93bf687d5c904adc9818b16f61ec2e7a4f925c77a
  aarch64-linux:
    url: https://github.com/sharkdp/bat/releases/download/v0.24.0/bat-v0.24.0-aarch64-unknown-linux-gnu.tar.gz
    sha256: …
```

## Follow the newest release

A program its makers publish on GitHub can follow their releases, with no version or hash to change by hand. (On Linux for now: a Mac doesn't build packages from source yet.) Write `version: latest`, and in `source:` the repo and which file of each release to take. `*` stands for any text, so the pattern still matches when the version in the file name changes.

```yaml file="packages/bat-bin/package.nami.yaml"
name: bat-bin
version: latest
source:
  github: sharkdp/bat
  asset: "bat-*-x86_64-unknown-linux-gnu.tar.gz"
build-deps:
  - autoPatchelfHook
deps:
  - libgcc.lib
install: |
  install -Dm755 bat $out/bin/bat
```

The first build looks up the newest release, takes the one file the pattern matches, and pins its version, address and SHA-256 in `nami.lock` next to the package file. From then on, `nami apply` builds that release every time, on any computer with the lock, without asking GitHub.

`nami upgrade` (or `nami apply --upgrade`) looks again. When there's a newer release, it moves the pin, and the change shows like any other upgrade, in its output and in `nami history`:

```text
bat-bin: 0.24.0 → 0.25.0 (release v0.25.0 of github.com/sharkdp/bat)
```

Without a network connection, or when GitHub's limit on lookups is reached, the pin stays where it is, and nami says so. `--locked` never looks anything up.

- Drafts are never taken, and prereleases only with `prerelease: true`.
- The file must be one of the repo's own release downloads, and GitHub must give its SHA-256. The download is checked against it; one that doesn't match isn't used.
- The pattern must match exactly one file of the release. When it matches none or several, the build lists the release's files.
- For x86_64 and ARM computers both, give each kind of computer its own `github:` and `asset:` under `source:`, as with the downloads above. A computer with no pin of its own takes the release the lock already has for the others.

A community package can follow its releases too. Its question before installing says where its downloads come from, and the release it's at is pinned in your own `nami.lock`.

## Package a .deb

For an app that's only in Ubuntu's archive or on its maker's site as a `.deb`, `nami package from-deb` writes the package file for you.

```sh
nami package from-deb dctrl-tools                 # Ubuntu's package, by name
nami package from-deb ./vendor-app_2.1_amd64.deb  # a file you have
```

```yaml file="dctrl-tools/package.nami.yaml"
# dctrl-tools: Command-line tools to process Debian package information
# Ubuntu noble's package, by `nami package from-deb dctrl-tools`.
# Check it, then: nami build ./dctrl-tools
name: dctrl-tools
version: 2.24-3build3
source:
  url: https://archive.ubuntu.com/ubuntu/pool/main/d/dctrl-tools/dctrl-tools_2.24-3build3_amd64.deb
  sha256: …
deps:
  - glibc                # libc.so.6
  - tre                  # libtre.so.5
# Programs: grep-dctrl, sort-dctrl, tbl-dctrl, join-dctrl
```

It turns each library the app needs into a package in `deps`, and marks what it can't place `NOT FOUND`, so read the file before you build it. Pass `--release noble` to look in another Ubuntu release.

## Change a nixpkgs package

`extends:` rebuilds one of nixpkgs' packages with your changes. Everything it depends on still comes ready-built.

```yaml file="packages/jq-patched/package.nami.yaml"
extends: jq
name: jq-patched
patches:  # added to nixpkgs' own patches
  - ./nami-help.patch
```

Lists such as `patches` and `deps` are added to nixpkgs' own, and `source:` and the steps replace them. A new `version:` and `source:` isn't enough for Rust and Go packages, which also pin a hash of their dependencies.

## Replace a library everywhere

When a library has a security fix the catalog doesn't have yet, `replace:` puts your fixed library into every package that uses it, and builds only the library.

```yaml file="~/.config/nami/user.nami.yaml"
replace:
  libpng: ./packages/libpng-fix     # a package file that extends: it, with the patch, and no name:
packages:
  - gimp
```

```text
libpng replaced in 1 package: gimp
```

The two libraries' versions must be the same length (`1.6.43` to `1.6.44`, not `1.6.9` to `1.6.10`), and nami refuses a library that's missing anything the old one had. When the catalog has the fix, take the line out and run `nami apply --upgrade`.

## Set up the program with its package

A `package.nami.yaml` can also say how its program is set up, with the keys every nami file has, such as `services:` and `files:`.

```yaml
# packages/htop/package.nami.yaml: the catalog's htop, set up your way
files:
  /etc/htoprc: |
    hide_threads=1
```

A package file with nothing to build is the catalog's program of the folder's name, or of what `extends:` names, with its setup. `extends:` can hold the program at a version, as a nami file's `- syncthing: "2.1"` does: `extends: syncthing@2.1` is the newest 2.1.x the catalog has had, `@2.1.7` exactly that one, ready-built and pinned in `nami.lock`.

```yaml file="packages/syncthing/package.nami.yaml"
extends: syncthing@2.1
services:
  - syncthing.service
```

A package file that changes the build (patches, flags, deps) can only rebuild the catalog's current version: with an older one, nami says so and asks you to drop the version or the changes.

On namiOS, all of a package's setup applies. On another Linux with systemd, such as Ubuntu or Fedora, a package your file lists itself also starts its services and writes its files, as your file's own `services:` and `files:` do: one in your own `packages/` folder, or a community package you installed. Its `groups:` and the other keys that only namiOS sets up are left out, and `nami apply` says so. The setup of what a package lists in turn, and of nami's own packages, stays namiOS's: elsewhere you get the program alone. On a Mac, a package's services run as launchd jobs and its files go in the Mac's `/etc`, as [system.nami.yaml's do there](system-nami.md#on-a-mac). Without systemd or launchd, services are left out too, with the reason.

## Fix a build that fails

nami prints the last lines of the build's output and where the whole log is.

```text
  | main.c:12:10: fatal error: zlib.h: No such file or directory
build failed (exit status: 2); full log: /nami/cache/logs/...-zcat-lite-0.1.0.log
```

Here zlib is missing from `deps`. `nami build -K` keeps the build folder so you can look inside, and `NAMI_BUILD_DEBUG=1` logs every command. Builds have no network and see only what they depend on; inside Docker they need `--privileged`.

## Keep your packages

Put package files in your [config repo](config-repos.md) under `packages/`, in a project next to its project.nami.yaml, or in a public repository that [shares them](projects.md#share-a-tool-from-a-project). `nami upgrade` builds them again. To build once and install everywhere, see [Share builds](share-builds.md).

## Install a community package

Packages come from nixpkgs (the catalog), Flathub, Homebrew's casks on a Mac, and from people who publish their package files on GitHub: **community packages**. `nami search` lists them all, each with where it's from, and with what it does besides installing its program when it does more: `service`, `system files`, `shell init`, `builds`. Community packages are tested automatically, but nobody at nami reviews them.

```sh
nami search syncthing
```

```text
  syncthing      2.1.7  Syncthing Web UI: Opens Syncthing's Web UI in the default browser  nixpkgs
  syncthingtray  2.1.7  Syncthing Tray: Tray application for Syncthing  nixpkgs
  syncthing      2.1.7  Syncthing, run for you: your folders kep…  github · ada/nami-packages ★128 · service · system files
github: a community package, from someone's GitHub repo; tested automatically, not reviewed by nami
```

`nami search --source community` (or `nixpkgs`, `flathub`, `homebrew`) shows one source alone. Install a community package by its folder's address. A package that does more than install its program says exactly what, and asks first; a community package asks with No as the answer unless you type yes:

```sh
sudo nami install github:ada/nami-packages/packages/syncthing
```

```text
syncthing · community package from ada/nami-packages
Tested automatically, not reviewed by nami.
Effects
  program: syncthing 2.1.7 from nixpkgs (pinned by the package)
  systemd system unit syncthing.service — enabled, started at boot
  drop-in /etc/systemd/system/syncthing.service.d/nami.conf (0644 root:root)
  group syncthing created; admins added
  source github:ada/nami-packages/packages/syncthing @ 4f1c2a9, not reviewed by nami
Goes into system.nami.yaml, for everyone on this computer
Install syncthing from ada/nami-packages? [y/N]
```

```yaml file="/etc/nami/system.nami.yaml" diff
  packages:
    - firefox
+   - github:ada/nami-packages/packages/syncthing
```

The effects list every key the package sets up: programs made setuid root (`setuid:`), login (PAM) rules word for word, units it keeps off, environment variables, boot and kernel options, drivers, other packages it installs, and the file each `source:` copies from. A key nami has no line for is still named. A package from a repo takes its files' `source:` from its own folder, never from elsewhere on the computer.

nami installs the commit you were shown and pins it in `nami.lock`, as it does for a [set from a repo](config-repos.md#build-on-someone-elses-set). "Tested automatically" is said only of the commit the community list tested. `nami layers --update` moves the pin; when the new commit sets up something else, it lists what changes and asks first (outside a terminal, the pin stays). `nami package show <name or address>` and `nami info` list the same effects without installing anything; `--yes` skips the question in scripts. `nami package fork --system` asks the same question before copying a package into the computer's own folder. A plain package, one that only installs its program, installs without a question. `nami remove` lists what goes with a package: its units stopped and removed, its files and groups removed.

## Make a copy to change

`nami package fork` copies a package into your own `packages/` folder (your config repo's, or `~/.config/nami/packages`) and lists the copy in your file instead:

```sh
nami package fork github:ada/nami-packages/packages/syncthing
```

```yaml file="~/.config/nami/packages/syncthing/package.nami.yaml"
# Syncthing, run for you: your folders kept in sync between your computers.
forked-from: github:ada/nami-packages/packages/syncthing@1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d
extends: syncthing@2.1
```

A catalog package works too: `nami package fork jq` starts a package file that `extends: jq`, for setup steps of your own, a patch or a flag. Later, `nami package diff syncthing` shows what changed in the original since you copied it. (`nami recipe …`, the commands' earlier name, still works for now.)

## Publish your packages

To list your packages for everyone, put their package files in a public GitHub repo, each in a folder of its own under `packages/`:

```text
packages/
  syncthing/
    package.nami.yaml
    checks.nami.yaml   # optional: commands that show it works
```

Then add the topic `nami-packages` to the repo (on GitHub, the gear next to **About**). Once a day, nami's list finds repos with that topic and tests each package:

- it reads its package.nami.yaml as `nami check` does;
- it builds what the package builds, in nami's sandbox;
- it runs the commands in its checks.nami.yaml in nami's sandbox, as nobody and without the network, with what it built on the `PATH` and a shell's basic commands besides: bash, coreutils, grep, sed, awk, find, diff and which. A package that sets something up (services, files, shell lines) is checked on a computer it has set up instead, so its checks aren't run here.

A package that passes shows up in `nami search`, on [namios.dev/packages](https://namios.dev/packages) and in the nami app as a community package, with your repo's name, stars and licence, and what it does. One that fails is left out until a new commit fixes it. The first comment lines of package.nami.yaml are its description. A copy made with `nami package fork` says which package it came from, and the original shows how many copies it has.
