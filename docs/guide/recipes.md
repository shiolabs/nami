---
title: "Your own packages"
description: "Build a program the catalog doesn't have, or your own version of one it has, from a short package.nami.yaml recipe."
---

## Build a program from source

A recipe is a `package.nami.yaml` in a folder of its own. nami builds it the way nixpkgs builds its packages, in a sandbox, and you don't need Nix.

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

hello uses `./configure && make && make install`, which the standard build already knows, so the recipe needs nothing more. Building it again does nothing: the same recipe always gives the same result.

## Write a recipe from a link

`nami recipe from-url` writes the recipe for you, from a GitHub, GitLab or Codeberg repository (its latest release), a release's page, or any tarball or zip. It works for Rust, Go, Python and Node.js projects, and for projects built with Meson, CMake, `configure` or `make`.

```sh
nami recipe from-url https://github.com/sharkdp/hexyl
nami build ./hexyl
```

```text
hexyl 0.17.0: https://github.com/sharkdp/hexyl/archive/refs/tags/v0.17.0.tar.gz
a Rust project, built with Cargo; its crates come as its Cargo.lock pins them
✓ Wrote hexyl/package.nami.yaml
  Check it, then build it: nami build ./hexyl
```

The libraries a project needs are looked up in the catalog and written into the recipe. The download's hash goes in `nami.lock` next to it, so there's none to write by hand. For source code you already have, `nami recipe new <folder>` does the same, and `nami recipe update ./hexyl` moves a recipe to the project's newest release.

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

A `path: ./src` source uses a folder next to the recipe instead, and needs no hash.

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

An entry can be a catalog name, one output of a package (`libgcc.lib`; `nami info` lists them), or another recipe's folder. Only what the result really uses is installed with it, so CMake doesn't come along.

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

## Package a .deb

For an app that's only in Ubuntu's archive or on its maker's site as a `.deb`, `nami recipe from-deb` writes the recipe for you.

```sh
nami recipe from-deb dctrl-tools                  # Ubuntu's package, by name
nami recipe from-deb ./vendor-app_2.1_amd64.deb   # a file you have
```

```yaml file="dctrl-tools/package.nami.yaml"
# dctrl-tools: Command-line tools to process Debian package information
# Ubuntu noble's package, by `nami recipe from-deb dctrl-tools`.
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
  libpng: ./packages/libpng-fix     # an extends: recipe with the patch, and no name:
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

A recipe with nothing to build is the catalog's package of the folder's name. Its setup goes underneath the file that lists it.

On namiOS, all of a recipe's setup applies. On another Linux with systemd, such as Ubuntu or Fedora, a recipe your file lists itself also starts its services and writes its files, as your file's own `services:` and `files:` do: one in your own `packages/` folder, or a community recipe you installed. Its `groups:` and the other keys that only namiOS sets up are left out, and `nami apply` says so. The setup of what a recipe lists in turn, and of nami's own packages, stays namiOS's: elsewhere you get the program alone. Without systemd, services are left out too, with the reason.

## Fix a build that fails

nami prints the last lines of the build's output and where the whole log is.

```text
  | main.c:12:10: fatal error: zlib.h: No such file or directory
build failed (exit status: 2); full log: /nami/logs/...-zcat-lite-0.1.0.log
```

Here zlib is missing from `deps`. `nami build -K` keeps the build folder so you can look inside, and `NAMI_BUILD_DEBUG=1` logs every command. Builds have no network and see only what they depend on; inside Docker they need `--privileged`.

## Keep your recipes

Put recipes in your [config repo](config-repos.md) under `packages/`, in a project next to its project.nami.yaml, or in a public repository that [shares them](projects.md#share-a-tool-from-a-project). `nami upgrade` builds them again. To build once and install everywhere, see [Share builds](share-builds.md).

## Install someone's recipe

nami has two kinds of things to install. **Packages** come as their source has them, ready-built: nixpkgs' packages, Flathub's apps and, on a Mac, Homebrew's casks. **Recipes** are nami files that build or set something up, and may build on your computer, start services or write files. Some recipes are nami's own; **community recipes** are ones people publish on GitHub.

`nami search` lists packages first, then recipes. Community recipes are tested automatically, but nobody at nami reviews them.

```sh
nami search caddy
```

```text
Packages
  caddy  2.11.9  Fast and extensible multi-platform HTTP/1-2-3 web server with automatic HTTPS  nixpkgs

Recipes · build or set up on this computer; community ones are tested, not reviewed by nami
  caddy  2.11.9  Caddy as a web server for your own sites, with HTTPS…  github · ada/nami-recipes ★128 · service
```

Install a community recipe by its folder's address. The first time, nami shows what the recipe builds, downloads and sets up (services, files, groups), and asks before it changes your file:

```sh
nami install github:ada/nami-recipes/packages/fzf
```

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
    - firefox
+   - github:ada/nami-recipes/packages/fzf
```

nami pins the repo's commit in `nami.lock`, as it does for a [set from a repo](config-repos.md#build-on-someone-elses-set), and `nami layers --update` moves it. With `sudo`, it goes in system.nami.yaml, and the services it sets up run as root for everyone. `nami recipe show <address>` shows the same summary without installing anything, and `--yes` skips the question in scripts.

## Make a copy to change

`nami recipe fork` copies a recipe into your own `packages/` folder (your config repo's, or `~/.config/nami/packages`) and lists the copy in your file instead:

```sh
nami recipe fork github:ada/nami-recipes/packages/fzf
```

```yaml file="~/.config/nami/packages/fzf/package.nami.yaml"
# fzf, the command-line fuzzy finder, built from its source.
forked-from: github:ada/nami-recipes/packages/fzf@1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d
name: fzf
version: 0.75.0
```

A catalog package works too: `nami recipe fork jq` starts a recipe that `extends: jq`, so you can add a patch or a flag. Later, `nami recipe diff fzf` shows what changed in the original since you copied it.

## Publish your recipes

To list your recipes for everyone, put them in a public GitHub repo, each in a folder of its own under `packages/`:

```text
packages/
  fzf/
    package.nami.yaml
    checks.nami.yaml   # optional: commands that show it works
```

Then add the topic `nami-recipes` to the repo (on GitHub, the gear next to **About**). Once a day, nami's list finds repos with that topic and tests each recipe:

- it reads its package.nami.yaml as `nami check` does;
- it builds what the recipe builds, in nami's sandbox;
- it runs the commands in its checks.nami.yaml, with what it built on the `PATH`. A recipe that starts services is checked on a running computer instead, so its checks aren't run here.

A recipe that passes shows up under **Recipes** in `nami search`, on [namios.dev/packages](https://namios.dev/packages) and in the nami app, as a community recipe with your repo's name, stars and licence. One that fails is left out until a new commit fixes it. The first comment lines of package.nami.yaml are its description. A copy made with `nami recipe fork` says which recipe it came from, and the original shows how many copies it has.
